//! The catalog of the current database of a SQL Server connection, from the `sys`
//! views.

use tabloxide_core::{
    ColumnInfo, ConstraintInfo, ConstraintKind, IndexInfo, RelationDetail, RelationInfo,
    RelationKind, Row, SchemaInfo,
};

/// The schemas of the server and of the fixed database roles are system schemas.
pub const SCHEMAS_QUERY: &str = "SELECT s.name, \
     CAST(CASE WHEN s.name IN ('sys', 'INFORMATION_SCHEMA', 'guest') \
       OR s.principal_id BETWEEN 16384 AND 16399 THEN 1 ELSE 0 END AS int) \
     FROM sys.schemas s ORDER BY s.name";

pub const RELATIONS_QUERY: &str = "SELECT o.name, RTRIM(o.type) FROM sys.objects o \
     JOIN sys.schemas s ON s.schema_id = o.schema_id \
     WHERE s.name = @P1 AND o.type IN ('U', 'V') ORDER BY o.name";

/// The name of the column, its type with the length, if it is nullable, its default,
/// if it is in the primary key, and if it is an identity, a computed column, or a
/// type of the user (for example `geography`).
pub const COLUMNS_QUERY: &str = "SELECT c.name, \
     t.name + CASE \
       WHEN t.name IN ('varchar', 'char', 'varbinary', 'binary') THEN \
         '(' + CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length AS varchar(10)) END + ')' \
       WHEN t.name IN ('nvarchar', 'nchar') THEN \
         '(' + CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length / 2 AS varchar(10)) END + ')' \
       WHEN t.name IN ('decimal', 'numeric') THEN \
         '(' + CAST(c.precision AS varchar(10)) + ',' + CAST(c.scale AS varchar(10)) + ')' \
       WHEN t.name IN ('datetime2', 'time', 'datetimeoffset') THEN \
         '(' + CAST(c.scale AS varchar(10)) + ')' \
       ELSE '' END, \
     CAST(c.is_nullable AS int), dc.definition, \
     CAST(CASE WHEN EXISTS (SELECT 1 FROM sys.index_columns ic \
       JOIN sys.indexes i ON i.object_id = ic.object_id AND i.index_id = ic.index_id \
       WHERE i.is_primary_key = 1 AND ic.object_id = c.object_id AND ic.column_id = c.column_id) \
       THEN 1 ELSE 0 END AS int), \
     CAST(c.is_identity AS int), CAST(c.is_computed AS int), \
     CAST(t.is_assembly_type AS int) \
     FROM sys.columns c JOIN sys.types t ON t.user_type_id = c.user_type_id \
     LEFT JOIN sys.default_constraints dc ON dc.object_id = c.default_object_id \
     WHERE c.object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)) \
     ORDER BY c.column_id";

pub const INDEXES_QUERY: &str = "SELECT i.name, CAST(i.is_unique AS int), \
     CAST(i.is_primary_key AS int), i.type_desc, c.name, \
     CAST(ic.is_descending_key AS int), CAST(ic.is_included_column AS int) \
     FROM sys.indexes i \
     JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
     JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
     WHERE i.object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)) AND i.name IS NOT NULL \
     ORDER BY i.is_primary_key DESC, i.name, ic.is_included_column, ic.key_ordinal";

pub const KEYS_QUERY: &str = "SELECT k.name, k.type, c.name FROM sys.key_constraints k \
     JOIN sys.index_columns ic ON ic.object_id = k.parent_object_id AND ic.index_id = k.unique_index_id \
     JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
     WHERE k.parent_object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)) \
       AND ic.is_included_column = 0 \
     ORDER BY k.type, k.name, ic.key_ordinal";

pub const FOREIGN_KEYS_QUERY: &str = "SELECT f.name, pc.name, SCHEMA_NAME(rt.schema_id), rt.name, \
     rc.name, f.delete_referential_action_desc, f.update_referential_action_desc \
     FROM sys.foreign_keys f \
     JOIN sys.foreign_key_columns fc ON fc.constraint_object_id = f.object_id \
     JOIN sys.columns pc ON pc.object_id = fc.parent_object_id AND pc.column_id = fc.parent_column_id \
     JOIN sys.tables rt ON rt.object_id = f.referenced_object_id \
     JOIN sys.columns rc ON rc.object_id = fc.referenced_object_id AND rc.column_id = fc.referenced_column_id \
     WHERE f.parent_object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)) \
     ORDER BY f.name, fc.constraint_column_id";

pub const CHECKS_QUERY: &str = "SELECT name, definition FROM sys.check_constraints \
     WHERE parent_object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)) ORDER BY name";

/// A name in brackets. A closing bracket in the name doubles.
#[must_use]
pub fn quote(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn cell(row: &Row, index: usize) -> Option<&str> {
    row.get(index).and_then(|value| value.as_deref())
}

fn text(row: &Row, index: usize) -> String {
    cell(row, index).unwrap_or_default().to_owned()
}

fn flag(row: &Row, index: usize) -> bool {
    cell(row, index) == Some("1")
}

/// The schemas. The schemas of the users come first.
#[must_use]
pub fn schemas(rows: &[Row]) -> Vec<SchemaInfo> {
    let mut schemas: Vec<SchemaInfo> = rows
        .iter()
        .map(|row| SchemaInfo {
            name: text(row, 0),
            is_system: flag(row, 1),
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
            kind: if cell(row, 1) == Some("V") {
                RelationKind::View
            } else {
                RelationKind::Table
            },
        })
        .collect()
}

fn columns(rows: &[Row]) -> Vec<ColumnInfo> {
    rows.iter()
        .map(|row| {
            let mut data_type = text(row, 1);
            if flag(row, 5) {
                data_type.push_str(" identity");
            }
            if flag(row, 6) {
                data_type.push_str(" computed");
            }
            ColumnInfo {
                name: text(row, 0),
                data_type,
                is_nullable: flag(row, 2),
                default: cell(row, 3).map(str::to_owned),
                is_primary_key: flag(row, 4),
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

fn indexes(schema: &str, table: &str, rows: &[Row]) -> Vec<IndexInfo> {
    groups(rows)
        .into_iter()
        .map(|(name, members)| {
            let first = members[0];
            let is_primary = flag(first, 2);
            let is_unique = flag(first, 1);
            let kind = text(first, 3);
            let key_columns = members
                .iter()
                .filter(|row| !flag(row, 6))
                .map(|row| {
                    let column = quote(&text(row, 4));
                    if flag(row, 5) {
                        format!("{column} DESC")
                    } else {
                        column
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let included = members
                .iter()
                .filter(|row| flag(row, 6))
                .map(|row| quote(&text(row, 4)))
                .collect::<Vec<_>>();
            let definition = if is_primary {
                format!("PRIMARY KEY {kind} ({key_columns})")
            } else {
                let unique = if is_unique { "UNIQUE " } else { "" };
                let mut definition = format!(
                    "CREATE {unique}{kind} INDEX {} ON {}.{} ({key_columns})",
                    quote(&name),
                    quote(schema),
                    quote(table)
                );
                if !included.is_empty() {
                    definition.push_str(&format!(" INCLUDE ({})", included.join(", ")));
                }
                definition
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

fn constraints(keys: &[Row], foreign: &[Row], checks: &[Row]) -> Vec<ConstraintInfo> {
    let mut found: Vec<ConstraintInfo> = groups(keys)
        .into_iter()
        .map(|(name, members)| {
            let columns = members
                .iter()
                .map(|row| quote(&text(row, 2)))
                .collect::<Vec<_>>()
                .join(", ");
            let (kind, definition) = if cell(members[0], 1) == Some("PK") {
                (
                    ConstraintKind::PrimaryKey,
                    format!("PRIMARY KEY ({columns})"),
                )
            } else {
                (ConstraintKind::Unique, format!("UNIQUE ({columns})"))
            };
            ConstraintInfo {
                name,
                kind,
                definition,
            }
        })
        .collect();
    found.extend(groups(foreign).into_iter().map(|(name, members)| {
        let first = members[0];
        let list = |index: usize| {
            members
                .iter()
                .map(|row| quote(&text(row, index)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let rule = |index: usize, word: &str| match cell(first, index) {
            Some("NO_ACTION") | None => String::new(),
            Some(action) => format!(" ON {word} {}", action.replace('_', " ")),
        };
        ConstraintInfo {
            definition: format!(
                "FOREIGN KEY ({}) REFERENCES {}.{} ({}){}{}",
                list(1),
                quote(&text(first, 2)),
                quote(&text(first, 3)),
                list(4),
                rule(5, "DELETE"),
                rule(6, "UPDATE")
            ),
            name,
            kind: ConstraintKind::ForeignKey,
        }
    }));
    found.extend(checks.iter().map(|row| ConstraintInfo {
        name: text(row, 0),
        kind: ConstraintKind::Check,
        definition: format!("CHECK {}", text(row, 1)),
    }));
    found
}

/// The structure of one table or view.
#[must_use]
pub fn detail(
    schema: &str,
    table: &str,
    column_rows: &[Row],
    index_rows: &[Row],
    key_rows: &[Row],
    foreign_rows: &[Row],
    check_rows: &[Row],
) -> RelationDetail {
    RelationDetail {
        columns: columns(column_rows),
        indexes: indexes(schema, table, index_rows),
        constraints: constraints(key_rows, foreign_rows, check_rows),
        columns_from_sample: false,
    }
}

#[must_use]
pub fn sample_statement(schema: &str, relation: &str, limit: u32) -> String {
    format!(
        "SELECT TOP ({limit}) * FROM {}.{}",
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
    fn the_detail_has_keys_indexes_and_constraints() {
        let columns = [
            row(&[
                Some("id"),
                Some("int"),
                Some("0"),
                None,
                Some("1"),
                Some("1"),
                Some("0"),
                Some("0"),
            ]),
            row(&[
                Some("name"),
                Some("nvarchar(20)"),
                Some("1"),
                Some("(N'x')"),
                Some("0"),
                Some("0"),
                Some("0"),
                Some("0"),
            ]),
        ];
        let indexes = [
            row(&[
                Some("PK_item"),
                Some("1"),
                Some("1"),
                Some("CLUSTERED"),
                Some("id"),
                Some("0"),
                Some("0"),
            ]),
            row(&[
                Some("by_name"),
                Some("0"),
                Some("0"),
                Some("NONCLUSTERED"),
                Some("name"),
                Some("1"),
                Some("0"),
            ]),
            row(&[
                Some("by_name"),
                Some("0"),
                Some("0"),
                Some("NONCLUSTERED"),
                Some("id"),
                Some("0"),
                Some("1"),
            ]),
        ];
        let keys = [row(&[Some("PK_item"), Some("PK"), Some("id")])];
        let foreign = [row(&[
            Some("fk_owner"),
            Some("name"),
            Some("dbo"),
            Some("owner"),
            Some("name"),
            Some("CASCADE"),
            Some("NO_ACTION"),
        ])];
        let checks = [row(&[Some("positive"), Some("([id]>(0))")])];

        let detail = detail("dbo", "item", &columns, &indexes, &keys, &foreign, &checks);

        assert_eq!(detail.columns[0].data_type, "int identity");
        assert!(detail.columns[0].is_primary_key);
        assert_eq!(detail.columns[1].default.as_deref(), Some("(N'x')"));
        assert_eq!(detail.indexes[0].definition, "PRIMARY KEY CLUSTERED ([id])");
        assert_eq!(
            detail.indexes[1].definition,
            "CREATE NONCLUSTERED INDEX [by_name] ON [dbo].[item] ([name] DESC) INCLUDE ([id])"
        );
        assert_eq!(
            detail.constraints[1].definition,
            "FOREIGN KEY ([name]) REFERENCES [dbo].[owner] ([name]) ON DELETE CASCADE"
        );
        assert_eq!(detail.constraints[2].definition, "CHECK ([id]>(0))");
    }

    #[test]
    fn names_are_in_brackets() {
        assert_eq!(
            sample_statement("a]b", "t", 5),
            "SELECT TOP (5) * FROM [a]]b].[t]"
        );
        let rows = [
            row(&[Some("sys"), Some("1")]),
            row(&[Some("dbo"), Some("0")]),
        ];
        assert_eq!(schemas(&rows)[0].name, "dbo");
    }
}
