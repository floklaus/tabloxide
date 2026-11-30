//! The catalog of a MySQL server from `information_schema`. A schema is a database.

use tabloxide_core::{
    ColumnInfo, ConstraintInfo, ConstraintKind, IndexInfo, RelationDetail, RelationInfo,
    RelationKind, Row, SchemaInfo,
};

/// The databases of the server itself.
const SYSTEM_SCHEMAS: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

pub const SCHEMAS_QUERY: &str =
    "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA ORDER BY SCHEMA_NAME";

pub const RELATIONS_QUERY: &str = "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME";

pub const COLUMNS_QUERY: &str = "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, \
     COLUMN_KEY, EXTRA FROM information_schema.COLUMNS \
     WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION";

pub const INDEXES_QUERY: &str = "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME, SUB_PART, INDEX_TYPE \
     FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
     ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME, SEQ_IN_INDEX";

pub const CONSTRAINTS_QUERY: &str = "SELECT c.CONSTRAINT_NAME, c.CONSTRAINT_TYPE, k.COLUMN_NAME, \
     k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, \
     r.UPDATE_RULE, r.DELETE_RULE \
     FROM information_schema.TABLE_CONSTRAINTS c \
     JOIN information_schema.KEY_COLUMN_USAGE k \
       ON k.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = c.CONSTRAINT_NAME \
      AND k.TABLE_SCHEMA = c.TABLE_SCHEMA AND k.TABLE_NAME = c.TABLE_NAME \
     LEFT JOIN information_schema.REFERENTIAL_CONSTRAINTS r \
       ON r.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME = c.CONSTRAINT_NAME \
      AND r.TABLE_NAME = c.TABLE_NAME \
     WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ? \
     ORDER BY c.CONSTRAINT_TYPE = 'PRIMARY KEY' DESC, c.CONSTRAINT_NAME, k.ORDINAL_POSITION";

pub const CHECKS_QUERY: &str = "SELECT c.CONSTRAINT_NAME, k.CHECK_CLAUSE \
     FROM information_schema.TABLE_CONSTRAINTS c \
     JOIN information_schema.CHECK_CONSTRAINTS k \
       ON k.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = c.CONSTRAINT_NAME \
     WHERE c.TABLE_SCHEMA = ? AND c.TABLE_NAME = ? AND c.CONSTRAINT_TYPE = 'CHECK' \
     ORDER BY c.CONSTRAINT_NAME";

/// A name in backticks. A backtick in the name doubles.
#[must_use]
pub fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

fn cell(row: &Row, index: usize) -> Option<&str> {
    row.get(index).and_then(|value| value.as_deref())
}

fn text(row: &Row, index: usize) -> String {
    cell(row, index).unwrap_or_default().to_owned()
}

/// The databases. The databases of the users come first.
#[must_use]
pub fn schemas(rows: &[Row]) -> Vec<SchemaInfo> {
    let mut schemas: Vec<SchemaInfo> = rows
        .iter()
        .map(|row| {
            let name = text(row, 0);
            SchemaInfo {
                is_system: SYSTEM_SCHEMAS.contains(&name.to_ascii_lowercase().as_str()),
                name,
            }
        })
        .collect();
    schemas.sort_by_key(|schema| schema.is_system);
    schemas
}

#[must_use]
pub fn relations(rows: &[Row]) -> Vec<RelationInfo> {
    rows.iter()
        .map(|row| RelationInfo {
            name: text(row, 0),
            kind: match cell(row, 1) {
                Some("VIEW" | "SYSTEM VIEW") => RelationKind::View,
                _ => RelationKind::Table,
            },
        })
        .collect()
}

fn columns(rows: &[Row]) -> Vec<ColumnInfo> {
    rows.iter()
        .map(|row| {
            let extra = text(row, 5);
            let data_type = if extra.to_ascii_lowercase().contains("auto_increment") {
                format!("{} auto_increment", text(row, 1))
            } else {
                text(row, 1)
            };
            ColumnInfo {
                name: text(row, 0),
                data_type,
                is_nullable: cell(row, 2) == Some("YES"),
                default: cell(row, 3).map(str::to_owned),
                is_primary_key: cell(row, 4) == Some("PRI"),
            }
        })
        .collect()
}

/// Rows of one name, in the sequence of the query, grouped by the first cell.
fn groups(rows: &[Row]) -> Vec<(String, Vec<&Row>)> {
    let mut groups: Vec<(String, Vec<&Row>)> = Vec::new();
    for row in rows {
        let name = text(row, 0);
        match groups.last_mut() {
            Some((last, members)) if *last == name => members.push(row),
            _ => groups.push((name, vec![row])),
        }
    }
    groups
}

fn column_list(rows: &[&Row], index: usize) -> String {
    rows.iter()
        .map(|row| match cell(row, index) {
            Some(name) => quote(name),
            None => "(expression)".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn indexes(table: &str, rows: &[Row]) -> Vec<IndexInfo> {
    groups(rows)
        .into_iter()
        .map(|(name, members)| {
            let is_primary = name == "PRIMARY";
            let is_unique = cell(members[0], 1) == Some("0");
            let parts = members
                .iter()
                .map(|row| {
                    let column = cell(row, 2).map_or_else(|| "(expression)".to_owned(), quote);
                    match cell(row, 3) {
                        Some(length) => format!("{column}({length})"),
                        None => column,
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let method = text(members[0], 4);
            let definition = if is_primary {
                format!("PRIMARY KEY ({parts})")
            } else {
                let unique = if is_unique { "UNIQUE " } else { "" };
                let using = if method.is_empty() || method == "FULLTEXT" || method == "SPATIAL" {
                    String::new()
                } else {
                    format!(" USING {method}")
                };
                let kind = match method.as_str() {
                    "FULLTEXT" => "FULLTEXT ",
                    "SPATIAL" => "SPATIAL ",
                    _ => unique,
                };
                format!(
                    "CREATE {kind}INDEX {} ON {} ({parts}){using}",
                    quote(&name),
                    quote(table)
                )
            };
            IndexInfo {
                name,
                definition,
                is_unique: is_unique || is_primary,
                is_primary,
            }
        })
        .collect()
}

fn constraints(rows: &[Row], checks: &[Row]) -> Vec<ConstraintInfo> {
    let mut found: Vec<ConstraintInfo> = groups(rows)
        .into_iter()
        .map(|(name, members)| {
            let first = members[0];
            let columns = column_list(&members, 2);
            let (kind, definition) = match cell(first, 1) {
                Some("PRIMARY KEY") => (
                    ConstraintKind::PrimaryKey,
                    format!("PRIMARY KEY ({columns})"),
                ),
                Some("UNIQUE") => (ConstraintKind::Unique, format!("UNIQUE ({columns})")),
                Some("FOREIGN KEY") => {
                    let target = match cell(first, 3) {
                        Some(schema) => format!("{}.{}", quote(schema), quote(&text(first, 4))),
                        None => quote(&text(first, 4)),
                    };
                    let mut definition = format!(
                        "FOREIGN KEY ({columns}) REFERENCES {target} ({})",
                        column_list(&members, 5)
                    );
                    if let Some(rule) = cell(first, 7) {
                        definition.push_str(&format!(" ON DELETE {rule}"));
                    }
                    if let Some(rule) = cell(first, 6) {
                        definition.push_str(&format!(" ON UPDATE {rule}"));
                    }
                    (ConstraintKind::ForeignKey, definition)
                }
                other => (
                    ConstraintKind::Other,
                    format!("{} ({columns})", other.unwrap_or_default()),
                ),
            };
            ConstraintInfo {
                name,
                kind,
                definition,
            }
        })
        .collect();
    found.extend(checks.iter().map(|row| ConstraintInfo {
        name: text(row, 0),
        kind: ConstraintKind::Check,
        definition: format!("CHECK ({})", text(row, 1)),
    }));
    found
}

/// The structure of one table or view.
#[must_use]
pub fn detail(
    table: &str,
    column_rows: &[Row],
    index_rows: &[Row],
    constraint_rows: &[Row],
    check_rows: &[Row],
) -> RelationDetail {
    RelationDetail {
        columns: columns(column_rows),
        indexes: indexes(table, index_rows),
        constraints: constraints(constraint_rows, check_rows),
        columns_from_sample: false,
    }
}

#[must_use]
pub fn sample_statement(schema: &str, relation: &str, limit: u32) -> String {
    format!(
        "SELECT * FROM {}.{} LIMIT {limit}",
        quote(schema),
        quote(relation)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[Option<&str>]) -> Row {
        cells.iter().map(|cell| cell.map(str::to_owned)).collect()
    }

    #[test]
    fn system_databases_come_last() {
        let rows = [
            row(&[Some("mysql")]),
            row(&[Some("shop")]),
            row(&[Some("sys")]),
        ];
        let names: Vec<(String, bool)> = schemas(&rows)
            .into_iter()
            .map(|schema| (schema.name, schema.is_system))
            .collect();
        assert_eq!(
            names,
            [
                ("shop".to_owned(), false),
                ("mysql".to_owned(), true),
                ("sys".to_owned(), true)
            ]
        );
    }

    #[test]
    fn the_detail_has_keys_indexes_and_constraints() {
        let columns = [
            row(&[
                Some("id"),
                Some("int unsigned"),
                Some("NO"),
                None,
                Some("PRI"),
                Some("auto_increment"),
            ]),
            row(&[
                Some("name"),
                Some("varchar(20)"),
                Some("YES"),
                Some("x"),
                Some(""),
                Some(""),
            ]),
        ];
        let indexes = [
            row(&[Some("PRIMARY"), Some("0"), Some("id"), None, Some("BTREE")]),
            row(&[
                Some("by_name"),
                Some("1"),
                Some("name"),
                Some("5"),
                Some("BTREE"),
            ]),
        ];
        let constraints = [
            row(&[
                Some("PRIMARY"),
                Some("PRIMARY KEY"),
                Some("id"),
                None,
                None,
                None,
                None,
                None,
            ]),
            row(&[
                Some("fk_owner"),
                Some("FOREIGN KEY"),
                Some("name"),
                Some("shop"),
                Some("owner"),
                Some("name"),
                Some("RESTRICT"),
                Some("CASCADE"),
            ]),
        ];
        let checks = [row(&[Some("positive"), Some("(`id` > 0)")])];

        let detail = detail("item", &columns, &indexes, &constraints, &checks);

        assert_eq!(detail.columns[0].data_type, "int unsigned auto_increment");
        assert!(detail.columns[0].is_primary_key);
        assert_eq!(detail.columns[1].default.as_deref(), Some("x"));
        assert_eq!(detail.indexes[0].definition, "PRIMARY KEY (`id`)");
        assert_eq!(
            detail.indexes[1].definition,
            "CREATE INDEX `by_name` ON `item` (`name`(5)) USING BTREE"
        );
        assert_eq!(
            detail.constraints[1].definition,
            "FOREIGN KEY (`name`) REFERENCES `shop`.`owner` (`name`) ON DELETE CASCADE ON UPDATE RESTRICT"
        );
        assert_eq!(detail.constraints[2].definition, "CHECK ((`id` > 0))");
    }

    #[test]
    fn names_are_in_backticks() {
        assert_eq!(
            sample_statement("a`b", "t", 5),
            "SELECT * FROM `a``b`.`t` LIMIT 5"
        );
    }
}
