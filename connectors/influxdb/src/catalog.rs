//! The catalog of an InfluxDB 3 database: its schemas, its tables, and their columns.
//!
//! A database has the schema `iox` with the tables of the user. A table is a
//! measurement. Each table has the column `time`, tag columns, and field columns.

use tabloxide_core::{ColumnInfo, RelationDetail, RelationInfo, RelationKind, Row, SchemaInfo};

/// The schema that has the tables of the user.
pub const USER_SCHEMA: &str = "iox";

/// The types of the table `system.influxdb_schema` for the columns of the key.
const TAG: &str = "tag";
const TIME: &str = "time";

/// Writes a text as a SQL string literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Writes a name as a SQL identifier in quotes.
#[must_use]
pub fn identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub const SCHEMAS_QUERY: &str =
    "SELECT DISTINCT table_schema FROM information_schema.tables ORDER BY table_schema";

#[must_use]
pub fn relations_query(schema: &str) -> String {
    format!(
        "SELECT table_name, table_type FROM information_schema.tables \
         WHERE table_schema = {} ORDER BY table_name",
        literal(schema)
    )
}

#[must_use]
pub fn columns_query(schema: &str, relation: &str) -> String {
    format!(
        "SELECT column_name, data_type, is_nullable FROM information_schema.columns \
         WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
        literal(schema),
        literal(relation)
    )
}

/// Reads which columns of a table are tags, fields, and the time.
#[must_use]
pub fn roles_query(relation: &str) -> String {
    format!(
        "SELECT key, data_type FROM system.influxdb_schema WHERE measurement = {}",
        literal(relation)
    )
}

fn cell(row: &Row, index: usize) -> &str {
    row.get(index).and_then(Option::as_deref).unwrap_or("")
}

/// The schemas, with the schema of the user first.
#[must_use]
pub fn schemas(rows: &[Row]) -> Vec<SchemaInfo> {
    let mut schemas: Vec<SchemaInfo> = rows
        .iter()
        .map(|row| cell(row, 0))
        .filter(|name| !name.is_empty())
        .map(|name| SchemaInfo {
            name: name.to_owned(),
            is_system: name != USER_SCHEMA,
        })
        .collect();
    schemas.sort_by_key(|schema| schema.is_system);
    schemas
}

#[must_use]
pub fn relations(rows: &[Row]) -> Vec<RelationInfo> {
    rows.iter()
        .map(|row| RelationInfo {
            name: cell(row, 0).to_owned(),
            kind: if cell(row, 1).eq_ignore_ascii_case("VIEW") {
                RelationKind::View
            } else {
                RelationKind::Table
            },
        })
        .collect()
}

/// The columns of a table. `roles` are the rows of [`roles_query`]. They are empty for
/// a table that is not a measurement, and for a server without that system table.
///
/// The type of a measurement column has its role after the type of the engine, for
/// example `Dictionary(Int32, Utf8), tag`. The key of a row is its tags and its time.
#[must_use]
pub fn detail(columns: &[Row], roles: &[Row]) -> RelationDetail {
    let role_of = |name: &str| {
        roles
            .iter()
            .find(|row| cell(row, 0) == name)
            .map(|row| cell(row, 1))
    };
    let columns = columns
        .iter()
        .map(|row| {
            let name = cell(row, 0);
            let role = role_of(name).map(|kind| match kind {
                TAG => TAG,
                TIME => TIME,
                _ => "field",
            });
            ColumnInfo {
                name: name.to_owned(),
                data_type: match role {
                    Some(role) => format!("{}, {role}", cell(row, 1)),
                    None => cell(row, 1).to_owned(),
                },
                is_nullable: !cell(row, 2).eq_ignore_ascii_case("NO"),
                default: None,
                is_primary_key: matches!(role, Some(TAG | TIME)),
            }
        })
        .collect();
    RelationDetail {
        columns,
        ..RelationDetail::default()
    }
}

/// The statement that reads the first rows of a table. For a measurement, these are
/// the newest rows.
#[must_use]
pub fn sample_statement(schema: &str, relation: &str, limit: u32) -> String {
    if schema == USER_SCHEMA {
        format!(
            "SELECT * FROM {} ORDER BY time DESC LIMIT {limit}",
            identifier(relation)
        )
    } else {
        format!(
            "SELECT * FROM {}.{} LIMIT {limit}",
            identifier(schema),
            identifier(relation)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Row {
        cells.iter().map(|cell| Some((*cell).to_owned())).collect()
    }

    #[test]
    fn the_user_schema_is_first_and_the_others_are_system_schemas() {
        let rows = [
            row(&["information_schema"]),
            row(&["iox"]),
            row(&["system"]),
        ];

        let schemas = schemas(&rows);

        let names: Vec<(&str, bool)> = schemas
            .iter()
            .map(|schema| (schema.name.as_str(), schema.is_system))
            .collect();
        assert_eq!(
            names,
            [
                ("iox", false),
                ("information_schema", true),
                ("system", true)
            ]
        );
    }

    #[test]
    fn a_relation_is_a_table_or_a_view() {
        let rows = [row(&["home", "BASE TABLE"]), row(&["tables", "VIEW"])];

        let relations = relations(&rows);

        assert_eq!(relations[0].kind, RelationKind::Table);
        assert_eq!(relations[1].name, "tables");
        assert_eq!(relations[1].kind, RelationKind::View);
    }

    #[test]
    fn the_tags_and_the_time_are_the_key_of_a_measurement() {
        let columns = [
            row(&["co", "Int64", "YES"]),
            row(&["room", "Dictionary(Int32, Utf8)", "YES"]),
            row(&["time", "Timestamp(ns)", "NO"]),
        ];
        let roles = [
            row(&["co", "integer"]),
            row(&["room", "tag"]),
            row(&["time", "time"]),
        ];

        let detail = detail(&columns, &roles);

        let summary: Vec<(&str, &str, bool, bool)> = detail
            .columns
            .iter()
            .map(|column| {
                (
                    column.name.as_str(),
                    column.data_type.as_str(),
                    column.is_primary_key,
                    column.is_nullable,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("co", "Int64, field", false, true),
                ("room", "Dictionary(Int32, Utf8), tag", true, true),
                ("time", "Timestamp(ns), time", true, false),
            ]
        );
        assert!(detail.indexes.is_empty());
        assert!(!detail.columns_from_sample);
    }

    #[test]
    fn a_table_without_roles_has_the_types_of_the_engine() {
        let columns = [row(&["id", "Utf8", "NO"])];

        let detail = detail(&columns, &[]);

        assert_eq!(detail.columns[0].data_type, "Utf8");
        assert!(!detail.columns[0].is_primary_key);
    }

    #[test]
    fn the_queries_escape_the_names() {
        assert!(relations_query("it's").contains("table_schema = 'it''s'"));
        assert!(columns_query("iox", "a'b").contains("table_name = 'a''b'"));
        assert!(roles_query("x' OR '1'='1").contains("measurement = 'x'' OR ''1''=''1'"));
    }

    #[test]
    fn the_sample_of_a_measurement_has_the_newest_rows() {
        assert_eq!(
            sample_statement("iox", "home", 100),
            "SELECT * FROM \"home\" ORDER BY time DESC LIMIT 100"
        );
        assert_eq!(
            sample_statement("system", "queries", 50),
            "SELECT * FROM \"system\".\"queries\" LIMIT 50"
        );
        assert_eq!(
            sample_statement("iox", "a\"b", 1),
            "SELECT * FROM \"a\"\"b\" ORDER BY time DESC LIMIT 1"
        );
    }
}
