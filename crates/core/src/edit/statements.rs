//! The SQL text of the changes, and the target of a result. No database is necessary.

use super::{EditCheck, EditDialect, EditTarget, RowChange};
use crate::{QueryError, QueryErrorKind, RelationDetail};

/// Puts a name in double quotes, as PostgreSQL and DuckDB read it.
pub(crate) fn quote_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl EditDialect {
    /// Writes a value as a string literal. The database converts it to the type of
    /// the column.
    ///
    /// PostgreSQL reads a backslash in a plain literal as an escape character when
    /// `standard_conforming_strings` is off. An escape string (`E'…'`) always reads
    /// it as an escape character, thus each backslash is doubled. DuckDB has no
    /// escape characters in a literal.
    pub(crate) fn literal(self, value: Option<&str>) -> String {
        let Some(text) = value else {
            return "NULL".to_owned();
        };
        match self {
            Self::Postgres => format!("E'{}'", text.replace('\\', "\\\\").replace('\'', "''")),
            Self::Duckdb => format!("'{}'", text.replace('\'', "''")),
        }
    }

    /// `true` if the grid text of a column of this type does not give the same value
    /// back. DuckDB shows a BLOB as hexadecimal text, and a MAP or a UNION in a
    /// form that it does not read back.
    fn is_text_lossy(self, data_type: &str) -> bool {
        let upper = data_type.trim().to_ascii_uppercase();
        match self {
            Self::Postgres => false,
            Self::Duckdb => ["BLOB", "BYTEA", "BINARY", "VARBINARY", "MAP", "UNION"]
                .iter()
                .any(|name| upper.starts_with(name)),
        }
    }
}

/// Finds the table column of a result column: the same name, else the only name
/// that is the same without the case of the letters.
fn table_column<'a>(detail: &'a RelationDetail, name: &str) -> Option<&'a crate::ColumnInfo> {
    if let Some(column) = detail.columns.iter().find(|column| column.name == name) {
        return Some(column);
    }
    let mut matches = detail
        .columns
        .iter()
        .filter(|column| column.name.eq_ignore_ascii_case(name));
    match (matches.next(), matches.next()) {
        (Some(column), None) => Some(column),
        _ => None,
    }
}

fn position(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Makes the target of a result whose rows come from the table `schema.table`.
#[must_use]
pub fn target_for(
    dialect: EditDialect,
    schema: &str,
    table: &str,
    detail: &RelationDetail,
    result_columns: &[String],
) -> EditCheck {
    let mut columns: Vec<String> = Vec::with_capacity(result_columns.len());
    let mut read_only = Vec::new();
    for (index, name) in result_columns.iter().enumerate() {
        let Some(column) = table_column(detail, name) else {
            return EditCheck::read_only(format!(
                "The column {name} is not a column of the table {table}."
            ));
        };
        if columns.contains(&column.name) {
            return EditCheck::read_only(format!("The result has the column {name} two times."));
        }
        if dialect.is_text_lossy(&column.data_type) {
            read_only.push(position(index));
        }
        columns.push(column.name.clone());
    }
    let key_names: Vec<&str> = detail
        .columns
        .iter()
        .filter(|column| column.is_primary_key)
        .map(|column| column.name.as_str())
        .collect();
    if key_names.is_empty() {
        return EditCheck::read_only(format!(
            "The table {table} has no primary key. Tabloxide cannot find the row of a change."
        ));
    }
    let mut key = Vec::with_capacity(key_names.len());
    for name in key_names {
        let Some(index) = columns.iter().position(|column| column == name) else {
            return EditCheck::read_only(format!(
                "The result does not have the primary key column {name}."
            ));
        };
        if read_only.contains(&position(index)) {
            return EditCheck::read_only(format!(
                "The grid cannot write the type of the primary key column {name}."
            ));
        }
        key.push(position(index));
    }
    EditCheck::Editable {
        target: EditTarget {
            schema: schema.to_owned(),
            table: table.to_owned(),
            columns,
            key,
            read_only,
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: true,
            detail: String::new(),
        },
    }
}

fn invalid(message: &str) -> QueryError {
    QueryError::new(QueryErrorKind::Other, message)
}

fn column_name(target: &EditTarget, position: u32) -> Result<&str, QueryError> {
    usize::try_from(position)
        .ok()
        .and_then(|index| target.columns.get(index))
        .map(String::as_str)
        .ok_or_else(|| invalid("A change names a column that is not in the result."))
}

fn key_condition(
    dialect: EditDialect,
    target: &EditTarget,
    key: &[String],
) -> Result<String, QueryError> {
    if target.key.is_empty() || key.len() != target.key.len() {
        return Err(invalid(
            "A change does not have the values of the primary key.",
        ));
    }
    let parts = target
        .key
        .iter()
        .zip(key)
        .map(|(&position, value)| {
            Ok(format!(
                "{} = {}",
                quote_name(column_name(target, position)?),
                dialect.literal(Some(value))
            ))
        })
        .collect::<Result<Vec<_>, QueryError>>()?;
    Ok(parts.join(" AND "))
}

/// The quoted column name and the literal of each cell.
fn cell_parts(
    dialect: EditDialect,
    target: &EditTarget,
    cells: &[super::CellChange],
) -> Result<Vec<(String, String)>, QueryError> {
    let mut parts: Vec<(String, String)> = Vec::with_capacity(cells.len());
    for cell in cells {
        if target.read_only.contains(&cell.column) {
            return Err(invalid("A change names a column that cannot change."));
        }
        let name = quote_name(column_name(target, cell.column)?);
        if parts.iter().any(|(known, _)| *known == name) {
            return Err(invalid("A change names a column two times."));
        }
        parts.push((name, dialect.literal(cell.value.as_deref())));
    }
    Ok(parts)
}

/// The result columns, for `RETURNING`. The grid gets the row as the database stored it.
fn returning(target: &EditTarget) -> String {
    let names: Vec<String> = target.columns.iter().map(|name| quote_name(name)).collect();
    names.join(", ")
}

fn update_statement(
    dialect: EditDialect,
    target: &EditTarget,
    table: &str,
    key: &[String],
    cells: &[super::CellChange],
) -> Result<String, QueryError> {
    if cells.is_empty() {
        return Err(invalid("An update has no cell."));
    }
    let set: Vec<String> = cell_parts(dialect, target, cells)?
        .into_iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    Ok(format!(
        "UPDATE {table} SET {} WHERE {} RETURNING {}",
        set.join(", "),
        key_condition(dialect, target, key)?,
        returning(target)
    ))
}

/// A new row. Without cells, each column gets its default value.
fn insert_statement(
    dialect: EditDialect,
    target: &EditTarget,
    table: &str,
    cells: &[super::CellChange],
) -> Result<String, QueryError> {
    let parts = cell_parts(dialect, target, cells)?;
    if parts.is_empty() {
        return Ok(format!(
            "INSERT INTO {table} DEFAULT VALUES RETURNING {}",
            returning(target)
        ));
    }
    let (names, values): (Vec<String>, Vec<String>) = parts.into_iter().unzip();
    Ok(format!(
        "INSERT INTO {table} ({}) VALUES ({}) RETURNING {}",
        names.join(", "),
        values.join(", "),
        returning(target)
    ))
}

/// Writes the statement of each change.
///
/// # Errors
///
/// Returns an error if a change does not fit the target, for example if it names
/// a column that is not in the result.
pub fn edit_statements(
    dialect: EditDialect,
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<Vec<String>, QueryError> {
    let table = format!(
        "{}.{}",
        quote_name(&target.schema),
        quote_name(&target.table)
    );
    changes
        .iter()
        .map(|change| match change {
            RowChange::Update { key, cells } => {
                update_statement(dialect, target, &table, key, cells)
            }
            RowChange::Delete { key } => Ok(format!(
                "DELETE FROM {table} WHERE {}",
                key_condition(dialect, target, key)?
            )),
            RowChange::Insert { cells } => insert_statement(dialect, target, &table, cells),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColumnInfo;
    use crate::edit::CellChange;

    fn column(name: &str, data_type: &str, is_primary_key: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            data_type: data_type.to_owned(),
            is_nullable: !is_primary_key,
            default: None,
            is_primary_key,
        }
    }

    fn detail(columns: Vec<ColumnInfo>) -> RelationDetail {
        RelationDetail {
            columns,
            ..RelationDetail::default()
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    pub(crate) fn target(_dialect: EditDialect) -> EditTarget {
        EditTarget {
            schema: "public".to_owned(),
            table: "users".to_owned(),
            columns: names(&["id", "name", "note"]),
            key: vec![0],
            read_only: Vec::new(),
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: true,
            detail: String::new(),
        }
    }

    fn reason(check: &EditCheck) -> &str {
        match check {
            EditCheck::ReadOnly { reason } => reason,
            EditCheck::Editable { .. } => "editable",
        }
    }

    fn check(columns: Vec<ColumnInfo>, result: &[&str]) -> EditCheck {
        target_for(
            EditDialect::Postgres,
            "public",
            "users",
            &detail(columns),
            &names(result),
        )
    }

    #[test]
    fn the_target_maps_the_result_columns_and_finds_the_key() {
        let table = vec![
            column("id", "integer", true),
            column("Name", "text", false),
            column("note", "text", false),
        ];

        let result = check(table, &["name", "id"]);

        assert_eq!(
            result,
            EditCheck::Editable {
                target: EditTarget {
                    schema: "public".to_owned(),
                    table: "users".to_owned(),
                    columns: names(&["Name", "id"]),
                    key: vec![1],
                    read_only: Vec::new(),
                    can_update: true,
                    can_delete: true,
                    can_insert: true,
                    is_atomic: true,
                    detail: String::new(),
                }
            }
        );
    }

    #[test]
    fn a_table_without_a_primary_key_is_read_only() {
        let result = check(vec![column("id", "integer", false)], &["id"]);

        assert!(reason(&result).contains("no primary key"), "{result:?}");
    }

    #[test]
    fn a_result_without_the_key_column_is_read_only() {
        let table = vec![
            column("a", "integer", true),
            column("b", "integer", true),
            column("c", "text", false),
        ];

        let result = check(table, &["a", "c"]);

        assert_eq!(
            reason(&result),
            "The result does not have the primary key column b."
        );
    }

    #[test]
    fn an_unknown_or_a_doubled_column_is_read_only() {
        let unknown = check(vec![column("id", "integer", true)], &["id", "total"]);
        let doubled = check(vec![column("id", "integer", true)], &["id", "id"]);

        assert!(reason(&unknown).contains("total"), "{unknown:?}");
        assert!(reason(&doubled).contains("two times"), "{doubled:?}");
    }

    #[test]
    fn a_duckdb_blob_column_cannot_change_and_cannot_be_the_key() {
        let table = detail(vec![
            column("id", "INTEGER", true),
            column("data", "BLOB", false),
        ]);
        let blob_key = detail(vec![column("id", "BLOB", true)]);

        let result = target_for(
            EditDialect::Duckdb,
            "main",
            "t",
            &table,
            &names(&["id", "data"]),
        );
        let key_result = target_for(EditDialect::Duckdb, "main", "t", &blob_key, &names(&["id"]));

        let EditCheck::Editable { target } = result else {
            panic!("{result:?}");
        };
        assert_eq!(target.read_only, [1]);
        let change = RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![CellChange {
                column: 1,
                value: None,
            }],
        };
        assert!(edit_statements(EditDialect::Duckdb, &target, &[change]).is_err());
        assert!(
            reason(&key_result).contains("cannot write"),
            "{key_result:?}"
        );
    }

    #[test]
    fn the_statements_quote_the_names_and_the_values() {
        let changes = vec![
            RowChange::Update {
                key: vec!["7".to_owned()],
                cells: vec![
                    CellChange {
                        column: 1,
                        value: Some("O'Brien".to_owned()),
                    },
                    CellChange {
                        column: 2,
                        value: None,
                    },
                ],
            },
            RowChange::Delete {
                key: vec!["8".to_owned()],
            },
        ];
        let odd = EditTarget {
            table: "my \"users\"".to_owned(),
            ..target(EditDialect::Duckdb)
        };

        let statements = edit_statements(EditDialect::Duckdb, &odd, &changes).unwrap();

        assert_eq!(
            statements,
            [
                "UPDATE \"public\".\"my \"\"users\"\"\" SET \"name\" = 'O''Brien', \"note\" = NULL WHERE \"id\" = '7' RETURNING \"id\", \"name\", \"note\"",
                "DELETE FROM \"public\".\"my \"\"users\"\"\" WHERE \"id\" = '8'",
            ]
        );
    }

    #[test]
    fn a_postgresql_literal_doubles_each_backslash_in_an_escape_string() {
        let value = "x\\'; DELETE FROM t; --";

        let literal = EditDialect::Postgres.literal(Some(value));

        assert_eq!(literal, "E'x\\\\''; DELETE FROM t; --'");
        assert_eq!(EditDialect::Duckdb.literal(Some("C:\\new")), "'C:\\new'");
    }

    #[test]
    fn a_new_row_names_only_its_cells_and_returns_the_row() {
        let with_cells = RowChange::Insert {
            cells: vec![
                CellChange {
                    column: 1,
                    value: Some("Ann".to_owned()),
                },
                CellChange {
                    column: 2,
                    value: None,
                },
            ],
        };
        let defaults = RowChange::Insert { cells: vec![] };

        let statements = edit_statements(
            EditDialect::Postgres,
            &target(EditDialect::Postgres),
            &[with_cells, defaults],
        )
        .unwrap();

        assert_eq!(
            statements,
            [
                "INSERT INTO \"public\".\"users\" (\"name\", \"note\") VALUES (E'Ann', NULL) RETURNING \"id\", \"name\", \"note\"",
                "INSERT INTO \"public\".\"users\" DEFAULT VALUES RETURNING \"id\", \"name\", \"note\"",
            ]
        );
    }

    #[test]
    fn a_new_row_cannot_set_a_column_two_times_or_a_read_only_column() {
        let doubled = RowChange::Insert {
            cells: vec![
                CellChange {
                    column: 1,
                    value: None,
                },
                CellChange {
                    column: 1,
                    value: None,
                },
            ],
        };
        let lossy = EditTarget {
            read_only: vec![2],
            ..target(EditDialect::Duckdb)
        };
        let blob = RowChange::Insert {
            cells: vec![CellChange {
                column: 2,
                value: None,
            }],
        };

        assert!(
            edit_statements(
                EditDialect::Postgres,
                &target(EditDialect::Postgres),
                &[doubled]
            )
            .is_err()
        );
        assert!(edit_statements(EditDialect::Duckdb, &lossy, &[blob]).is_err());
    }

    #[test]
    fn a_change_that_does_not_fit_the_target_is_refused() {
        let wrong_key = RowChange::Delete { key: vec![] };
        let wrong_column = RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![CellChange {
                column: 9,
                value: None,
            }],
        };
        let no_cell = RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![],
        };

        for change in [wrong_key, wrong_column, no_cell] {
            assert!(
                edit_statements(
                    EditDialect::Postgres,
                    &target(EditDialect::Postgres),
                    &[change]
                )
                .is_err()
            );
        }
    }
}
