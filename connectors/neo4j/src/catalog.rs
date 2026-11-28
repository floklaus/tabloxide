//! The catalog of a Neo4j database in the form of Tabloxide.
//!
//! A graph has no schemas and no tables. Thus the connector has two schemas: `nodes`
//! with a relation for each node label, and `relationships` with a relation for each
//! relationship type. The properties of a label or a type come from a sample.

use crate::packstream::Value;
use tabloxide_core::{
    ColumnInfo, ConstraintInfo, ConstraintKind, IndexInfo, RelationDetail, RelationInfo,
    RelationKind, SchemaInfo,
};

/// The schema with a relation for each node label.
pub const NODES: &str = "nodes";
/// The schema with a relation for each relationship type.
pub const RELATIONSHIPS: &str = "relationships";
/// The number of nodes or relationships of the sample of the properties.
pub const SAMPLE_SIZE: u32 = 100;
/// The largest number of patterns of a relationship type.
const MAX_PATTERNS: u32 = 20;

pub const LABELS_QUERY: &str = "CALL db.labels() YIELD label RETURN label ORDER BY label";
pub const TYPES_QUERY: &str = "CALL db.relationshipTypes() YIELD relationshipType \
     RETURN relationshipType ORDER BY relationshipType";

/// Writes a name in backticks, as Cypher needs it for a label or a type.
#[must_use]
pub fn quoted(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

#[must_use]
pub fn schemas() -> Vec<SchemaInfo> {
    [NODES, RELATIONSHIPS]
        .into_iter()
        .map(|name| SchemaInfo {
            name: name.to_owned(),
            is_system: false,
        })
        .collect()
}

/// The statement that lists the relations of a schema, or `None` for a schema that
/// does not exist.
#[must_use]
pub fn relations_query(schema: &str) -> Option<&'static str> {
    match schema {
        NODES => Some(LABELS_QUERY),
        RELATIONSHIPS => Some(TYPES_QUERY),
        _ => None,
    }
}

#[must_use]
pub fn relations(rows: &[Vec<Value>]) -> Vec<RelationInfo> {
    rows.iter()
        .filter_map(|row| row.first()?.as_str())
        .map(|name| RelationInfo {
            name: name.to_owned(),
            kind: RelationKind::Table,
        })
        .collect()
}

/// `true` if a name must not be in backticks. An old parser of Cypher reads a
/// Unicode escape such as `\u0060` (a backtick) also in a name in backticks. Thus a
/// name with a backslash goes into a statement as a parameter.
fn has_backslash(name: &str) -> bool {
    name.contains('\\')
}

/// The pattern of a label or a type with a variable `x`, and the condition that the
/// pattern needs. The condition has the parameter `$name`.
fn pattern(schema: &str, relation: &str) -> String {
    let is_relationship = schema == RELATIONSHIPS;
    match (is_relationship, has_backslash(relation)) {
        (true, false) => format!("()-[x:{}]->()", quoted(relation)),
        (false, false) => format!("(x:{})", quoted(relation)),
        (true, true) => "()-[x]->() WHERE type(x) = $name".to_owned(),
        (false, true) => "(x) WHERE $name IN labels(x)".to_owned(),
    }
}

/// The parameters of the statements of one label or type.
#[must_use]
pub fn name_parameter(relation: &str) -> Value {
    crate::packstream::map([("name", Value::from(relation))])
}

/// Writes a text as a string of Cypher.
fn string_literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The statement that reads the property names and their types from a sample.
/// `valueType()` needs Neo4j 5.13 or newer.
#[must_use]
pub fn properties_query(schema: &str, relation: &str) -> String {
    format!(
        "MATCH {} WITH x LIMIT {SAMPLE_SIZE} UNWIND keys(x) AS key \
         RETURN key, collect(DISTINCT valueType(x[key])) AS types ORDER BY key",
        pattern(schema, relation)
    )
}

/// The same statement without the types, for a server without `valueType()`.
#[must_use]
pub fn property_names_query(schema: &str, relation: &str) -> String {
    format!(
        "MATCH {} WITH x LIMIT {SAMPLE_SIZE} UNWIND keys(x) AS key \
         RETURN DISTINCT key ORDER BY key",
        pattern(schema, relation)
    )
}

/// The statement that reads the labels at the ends of a relationship type.
#[must_use]
pub fn patterns_query(relation: &str) -> String {
    let pattern = if has_backslash(relation) {
        "(a)-[x]->(b) WHERE type(x) = $name".to_owned()
    } else {
        format!("(a)-[x:{}]->(b)", quoted(relation))
    };
    format!(
        "MATCH {pattern} WITH a, b LIMIT {SAMPLE_SIZE} \
         RETURN DISTINCT labels(a) AS start, labels(b) AS end LIMIT {MAX_PATTERNS}"
    )
}

/// The statement that reads the indexes of a label or a type. It has the
/// parameters `$entity` and `$name`.
pub const INDEXES_QUERY: &str = "SHOW INDEXES YIELD name, type, entityType, labelsOrTypes, \
     properties, owningConstraint WHERE entityType = $entity AND $name IN labelsOrTypes \
     RETURN name, type, properties, owningConstraint ORDER BY name";

/// The statement that reads the constraints of a label or a type. It has the
/// parameters `$entity` and `$name`.
pub const CONSTRAINTS_QUERY: &str = "SHOW CONSTRAINTS YIELD name, type, entityType, \
     labelsOrTypes, properties, createStatement WHERE entityType = $entity AND $name IN \
     labelsOrTypes RETURN name, type, properties, createStatement ORDER BY name";

/// The value of `$entity` for a schema.
#[must_use]
pub fn entity(schema: &str) -> &'static str {
    if schema == RELATIONSHIPS {
        "RELATIONSHIP"
    } else {
        "NODE"
    }
}

fn texts(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The type of a property, from the types of `valueType()`. A property that has
/// more than one type in the sample gets each type, for example `INTEGER | FLOAT`.
fn property_type(types: &[String]) -> String {
    let names: Vec<String> = types
        .iter()
        .map(|name| name.replace(" NOT NULL", ""))
        .collect();
    if names.is_empty() {
        "ANY".to_owned()
    } else {
        names.join(" | ")
    }
}

/// The rows of the catalog statements of one label or type.
#[derive(Debug, Default)]
pub struct DetailRows {
    /// The rows of [`properties_query`]: a name and a list of types. The rows of
    /// [`property_names_query`] have only the name.
    pub properties: Vec<Vec<Value>>,
    pub indexes: Vec<Vec<Value>>,
    pub constraints: Vec<Vec<Value>>,
    /// The rows of [`patterns_query`].
    pub patterns: Vec<Vec<Value>>,
}

fn constraint_kind(kind: &str) -> ConstraintKind {
    if kind.contains("KEY") {
        ConstraintKind::PrimaryKey
    } else if kind.contains("UNIQUENESS") {
        ConstraintKind::Unique
    } else {
        ConstraintKind::Check
    }
}

/// Writes the labels of a node in a pattern, for example `(:Person:Actor)`.
fn node_pattern(labels: &[String]) -> String {
    let labels: String = labels
        .iter()
        .map(|label| format!(":{}", quoted_if_needed(label)))
        .collect();
    format!("({labels})")
}

/// A name in backticks only if it needs them.
pub(crate) fn quoted_if_needed(name: &str) -> String {
    let is_plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if is_plain {
        name.to_owned()
    } else {
        quoted(name)
    }
}

/// The structure of a label or a type. The properties come from a sample, thus the
/// detail has `columns_from_sample`.
#[must_use]
pub fn detail(schema: &str, relation: &str, rows: &DetailRows) -> RelationDetail {
    let constraints: Vec<(String, ConstraintKind, Vec<String>, String)> = rows
        .constraints
        .iter()
        .map(|row| {
            let text = |index: usize| {
                row.get(index)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            (
                text(0),
                constraint_kind(&text(1)),
                texts(row.get(2)),
                text(3),
            )
        })
        .collect();
    let has = |property: &str, kinds: &[ConstraintKind]| {
        constraints.iter().any(|(_, kind, properties, _)| {
            kinds.contains(kind) && properties.iter().any(|name| name == property)
        })
    };
    let columns = rows
        .properties
        .iter()
        .filter_map(|row| {
            let name = row.first()?.as_str()?;
            let is_key = has(name, &[ConstraintKind::PrimaryKey]);
            Some(ColumnInfo {
                name: name.to_owned(),
                data_type: property_type(&texts(row.get(1))),
                // A node of a label can lack a property, unless a constraint needs it.
                is_nullable: !(is_key || has(name, &[ConstraintKind::Check])),
                default: None,
                is_primary_key: is_key,
            })
        })
        .collect();
    let target = if schema == RELATIONSHIPS {
        format!("()-[:{}]-()", quoted_if_needed(relation))
    } else {
        format!(":{}", quoted_if_needed(relation))
    };
    let indexes = rows
        .indexes
        .iter()
        .filter_map(|row| {
            let name = row.first()?.as_str()?;
            let kind = row.get(1).and_then(Value::as_str).unwrap_or("INDEX");
            let properties = texts(row.get(2)).join(", ");
            let owned = !matches!(row.get(3), None | Some(Value::Null));
            Some(IndexInfo {
                name: name.to_owned(),
                definition: format!("{kind} INDEX ON {target}({properties})"),
                is_unique: owned,
                is_primary: false,
            })
        })
        .collect();
    let mut constraints: Vec<ConstraintInfo> = constraints
        .into_iter()
        .map(|(name, kind, _, definition)| ConstraintInfo {
            name,
            kind,
            definition,
        })
        .collect();
    for row in &rows.patterns {
        let (start, end) = (texts(row.first()), texts(row.get(1)));
        constraints.push(ConstraintInfo {
            name: "pattern".to_owned(),
            kind: ConstraintKind::Other,
            definition: format!(
                "{}-[:{}]->{}",
                node_pattern(&start),
                quoted_if_needed(relation),
                node_pattern(&end)
            ),
        });
    }
    RelationDetail {
        columns,
        indexes,
        constraints,
        columns_from_sample: true,
    }
}

/// The statement that reads the first rows of a label or a type.
#[must_use]
pub fn sample_statement(schema: &str, relation: &str, limit: u32) -> String {
    if has_backslash(relation) {
        let name = string_literal(relation);
        return if schema == RELATIONSHIPS {
            format!("MATCH (a)-[r]->(b) WHERE type(r) = {name} RETURN a, r, b LIMIT {limit}")
        } else {
            format!("MATCH (n) WHERE {name} IN labels(n) RETURN n LIMIT {limit}")
        };
    }
    if schema == RELATIONSHIPS {
        format!(
            "MATCH (a)-[r:{}]->(b) RETURN a, r, b LIMIT {limit}",
            quoted(relation)
        )
    } else {
        format!("MATCH (n:{}) RETURN n LIMIT {limit}", quoted(relation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Value {
        Value::List(items.iter().map(|item| Value::from(*item)).collect())
    }

    #[test]
    fn the_two_schemas_are_the_labels_and_the_types() {
        let names: Vec<String> = schemas().into_iter().map(|schema| schema.name).collect();

        assert_eq!(names, ["nodes", "relationships"]);
        assert_eq!(relations_query("nodes"), Some(LABELS_QUERY));
        assert_eq!(relations_query("relationships"), Some(TYPES_QUERY));
        assert_eq!(relations_query("public"), None);
    }

    #[test]
    fn a_name_with_a_backtick_cannot_end_the_quotes() {
        assert_eq!(quoted("a`b"), "`a``b`");
        assert!(
            properties_query("nodes", "x`) DETACH DELETE x //")
                .contains("(x:`x``) DETACH DELETE x //`)")
        );
        assert_eq!(
            sample_statement("relationships", "ACTED_IN", 100),
            "MATCH (a)-[r:`ACTED_IN`]->(b) RETURN a, r, b LIMIT 100"
        );
        assert_eq!(
            sample_statement("nodes", "Person", 5),
            "MATCH (n:`Person`) RETURN n LIMIT 5"
        );
    }

    #[test]
    fn a_name_with_a_backslash_is_a_parameter_and_never_in_backticks() {
        let name = "x\\u0060) DETACH DELETE x //";

        let properties = properties_query("nodes", name);
        let patterns = patterns_query(name);
        let sample = sample_statement("nodes", name, 5);

        assert!(
            properties.contains("WHERE $name IN labels(x)"),
            "{properties}"
        );
        assert!(!properties.contains("DETACH"));
        assert!(patterns.contains("WHERE type(x) = $name"));
        assert!(!patterns.contains("DETACH"));
        assert_eq!(
            sample,
            "MATCH (n) WHERE 'x\\\\u0060) DETACH DELETE x //' IN labels(n) RETURN n LIMIT 5"
        );
        assert_eq!(string_literal("it's"), "'it\\'s'");
    }

    #[test]
    fn the_detail_has_the_properties_the_indexes_and_the_constraints() {
        let rows = DetailRows {
            properties: vec![
                vec![
                    Value::from("born"),
                    list(&["INTEGER NOT NULL", "FLOAT NOT NULL"]),
                ],
                vec![Value::from("name"), list(&["STRING NOT NULL"])],
                vec![
                    Value::from("tags"),
                    list(&["LIST<STRING NOT NULL> NOT NULL"]),
                ],
            ],
            indexes: vec![vec![
                Value::from("person_name"),
                Value::from("RANGE"),
                list(&["name"]),
                Value::Null,
            ]],
            constraints: vec![vec![
                Value::from("person_key"),
                Value::from("NODE_KEY"),
                list(&["name"]),
                Value::from(
                    "CREATE CONSTRAINT person_key FOR (n:Person) REQUIRE n.name IS NODE KEY",
                ),
            ]],
            patterns: Vec::new(),
        };

        let detail = detail("nodes", "Person", &rows);

        let columns: Vec<(&str, &str, bool, bool)> = detail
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
            columns,
            [
                ("born", "INTEGER | FLOAT", false, true),
                ("name", "STRING", true, false),
                ("tags", "LIST<STRING>", false, true),
            ]
        );
        assert_eq!(detail.indexes[0].definition, "RANGE INDEX ON :Person(name)");
        assert_eq!(detail.constraints[0].kind, ConstraintKind::PrimaryKey);
        assert!(detail.columns_from_sample);
    }

    #[test]
    fn a_relationship_type_has_its_patterns() {
        let rows = DetailRows {
            patterns: vec![
                vec![list(&["Person"]), list(&["Movie"])],
                vec![list(&["Person", "Director"]), list(&["My Movie"])],
            ],
            ..DetailRows::default()
        };

        let detail = detail("relationships", "ACTED_IN", &rows);

        let patterns: Vec<&str> = detail
            .constraints
            .iter()
            .map(|item| item.definition.as_str())
            .collect();
        assert_eq!(
            patterns,
            [
                "(:Person)-[:ACTED_IN]->(:Movie)",
                "(:Person:Director)-[:ACTED_IN]->(:`My Movie`)"
            ]
        );
        assert!(
            detail
                .constraints
                .iter()
                .all(|item| item.kind == ConstraintKind::Other)
        );
    }

    #[test]
    fn a_property_without_types_is_any() {
        let rows = DetailRows {
            properties: vec![vec![Value::from("name")]],
            ..DetailRows::default()
        };

        assert_eq!(detail("nodes", "Person", &rows).columns[0].data_type, "ANY");
    }
}
