//! The Cypher statements of the changes of nodes in the grid. Section 13.4 of
//! `docs/Connector Design.md`.
//!
//! A changed property keeps the type of its current value. A temporal value goes to
//! the server as text in its Cypher function, for example `date('2026-11-29')`. A
//! property without a value gets the type that JSON gives the text, else the text
//! is a string.

use crate::catalog::quoted;
use crate::edit_check::{ID, NODE, PROPERTY};
use crate::packstream::Value;
use crate::value::{Kind, cell, float_text, to_json};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use tabloxide_core::{CellChange, EditTarget, QueryError, QueryErrorKind, Row, RowChange};

/// The structure tag of a node.
const NODE_TAG: u8 = 0x4E;

/// A node as the server gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: String,
    pub labels: Vec<String>,
    pub properties: BTreeMap<String, Value>,
}

impl Node {
    /// Reads a node value. `None` if the value is not a node.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let Value::Struct {
            tag: NODE_TAG,
            fields,
        } = value
        else {
            return None;
        };
        Some(Self {
            id: match fields.get(3).and_then(Value::as_str) {
                Some(id) => id.to_owned(),
                None => fields.first()?.as_int()?.to_string(),
            },
            labels: fields
                .get(1)
                .and_then(Value::as_list)
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            properties: fields.get(2)?.as_map()?.clone(),
        })
    }
}

/// An error of a change for the user.
pub fn change_error(message: impl Into<String>) -> QueryError {
    QueryError::new(QueryErrorKind::Database, message)
}

/// The cause when the key finds no node.
#[must_use]
pub fn missing_node() -> QueryError {
    change_error("The node is not in the database now. A different session can have deleted it.")
}

/// The new value of a property: a parameter, in a Cypher function or alone.
#[derive(Debug, Clone, PartialEq)]
struct NewValue {
    value: Value,
    function: Option<&'static str>,
}

impl NewValue {
    fn plain(value: Value) -> Self {
        Self {
            value,
            function: None,
        }
    }
}

/// One part of a statement: text, or a value that is a parameter.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Parameter(Value),
}

/// One statement of a change, with its parameters in their positions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Planned {
    parts: Vec<Part>,
}

impl Planned {
    fn text(&mut self, text: &str) -> &mut Self {
        self.parts.push(Part::Text(text.to_owned()));
        self
    }

    fn parameter(&mut self, value: Value) -> &mut Self {
        self.parts.push(Part::Parameter(value));
        self
    }

    fn new_value(&mut self, value: &NewValue) -> &mut Self {
        match value.function {
            Some(function) => self
                .text(&format!("{function}("))
                .parameter(value.value.clone())
                .text(")"),
            None => self.parameter(value.value.clone()),
        }
    }

    /// The statement with `$p0`, `$p1`, …, and the map of the parameters.
    #[must_use]
    pub fn cypher(&self) -> (String, Value) {
        let mut text = String::new();
        let mut parameters = BTreeMap::new();
        for part in &self.parts {
            match part {
                Part::Text(part) => text.push_str(part),
                Part::Parameter(value) => {
                    let name = format!("p{}", parameters.len());
                    text.push('$');
                    text.push_str(&name);
                    parameters.insert(name, value.clone());
                }
            }
        }
        (text, Value::Map(parameters))
    }

    /// The statement with each parameter as a literal, for the user.
    #[must_use]
    pub fn display(&self) -> String {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Text(text) => text.clone(),
                Part::Parameter(value) => literal(value),
            })
            .collect()
    }
}

/// A value as a Cypher literal.
fn literal(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Boolean(flag) => flag.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => float_text(*number),
        Value::String(text) => string_literal(text),
        Value::List(items) => format!(
            "[{}]",
            items.iter().map(literal).collect::<Vec<_>>().join(", ")
        ),
        Value::Map(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!("{}: {}", quoted(key), literal(item)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => cell(other).unwrap_or_default(),
    }
}

fn string_literal(text: &str) -> String {
    let mut out = String::from("'");
    for char in text.chars() {
        match char {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            char if char.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(char))),
            char => out.push(char),
        }
    }
    out.push('\'');
    out
}

/// Converts JSON to a value. A number without a fraction that fits is an integer.
fn from_json(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Boolean(*flag),
        Json::Number(number) => number.as_i64().map_or_else(
            || Value::Float(number.as_f64().unwrap_or(f64::NAN)),
            Value::Integer,
        ),
        Json::String(text) => Value::String(text.clone()),
        Json::Array(items) => Value::List(items.iter().map(from_json).collect()),
        Json::Object(map) => Value::Map(
            map.iter()
                .map(|(key, item)| (key.clone(), from_json(item)))
                .collect(),
        ),
    }
}

/// The value of a property without a value: as JSON reads the text, else the text
/// as a string.
fn inferred(text: &str) -> Value {
    serde_json::from_str::<Json>(text)
        .map_or_else(|_| Value::String(text.to_owned()), |json| from_json(&json))
}

/// The Cypher function that makes a value of a temporal kind from its text.
fn temporal_function(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Date => "date",
        Kind::ZonedDateTime => "datetime",
        Kind::LocalDateTime => "localdatetime",
        Kind::ZonedTime => "time",
        Kind::LocalTime => "localtime",
        Kind::Duration => "duration",
        _ => return None,
    })
}

fn not_a(kind: &str, text: &str) -> String {
    format!("`{text}` is not {kind}.")
}

fn cannot_change(kind: Kind) -> String {
    format!(
        "The property has the type {}. The grid cannot change it.",
        kind.name()
    )
}

/// The new value of a property from the text of a cell, with the type of the
/// current value. `None` text is NULL, which removes the property.
fn convert(current: Option<&Value>, text: Option<&str>) -> Result<NewValue, String> {
    let Some(text) = text else {
        return Ok(NewValue::plain(Value::Null));
    };
    let kind = current.map_or(Kind::Null, Kind::of);
    if let Some(function) = temporal_function(kind) {
        return Ok(NewValue {
            value: Value::String(text.to_owned()),
            function: Some(function),
        });
    }
    let value = match kind {
        Kind::Null => inferred(text),
        Kind::String => Value::String(text.to_owned()),
        Kind::Integer => {
            Value::Integer(text.trim().parse().map_err(|_| not_a("an integer", text))?)
        }
        Kind::Float => Value::Float(text.trim().parse().map_err(|_| not_a("a number", text))?),
        Kind::Boolean => match text.trim() {
            "true" => Value::Boolean(true),
            "false" => Value::Boolean(false),
            _ => return Err(not_a("true or false", text)),
        },
        Kind::List | Kind::Map => {
            from_json(&serde_json::from_str::<Json>(text).map_err(|_| not_a("JSON", text))?)
        }
        other => return Err(cannot_change(other)),
    };
    Ok(NewValue::plain(value))
}

/// The new value of a property from the JSON of a node, with the type of the
/// current value.
fn convert_json(current: Option<&Value>, json: &Json) -> Result<NewValue, String> {
    let kind = current.map_or(Kind::Null, Kind::of);
    match (temporal_function(kind), json) {
        (Some(function), Json::String(text)) => Ok(NewValue {
            value: Value::String(text.clone()),
            function: Some(function),
        }),
        _ if matches!(kind, Kind::Point | Kind::Bytes | Kind::Other) => Err(cannot_change(kind)),
        _ => Ok(NewValue::plain(from_json(json))),
    }
}

/// The changes of one node: properties to set and to remove, labels to add and to
/// remove.
#[derive(Debug, Default, PartialEq)]
struct NodeChanges {
    set: BTreeMap<String, NewValue>,
    remove: BTreeSet<String>,
    add_labels: Vec<String>,
    remove_labels: Vec<String>,
}

fn json_object<'a>(
    json: &'a Json,
    what: &str,
) -> Result<&'a serde_json::Map<String, Json>, String> {
    json.as_object()
        .ok_or_else(|| format!("{what} must be a JSON object."))
}

fn json_labels(json: &Json) -> Result<Vec<String>, String> {
    json.as_array()
        .and_then(|items| {
            items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| "The labels must be a JSON list of strings.".to_owned())
}

/// Reads the changed JSON of a node: `{"id": …, "labels": […], "properties": {…}}`.
/// A property that is not in it any more is removed.
fn node_text_changes(current: &Node, text: &str, changes: &mut NodeChanges) -> Result<(), String> {
    let json: Json = serde_json::from_str(text).map_err(|_| not_a("JSON", text))?;
    let object = json_object(&json, "The node")?;
    if let Some(id) = object.get("id")
        && id.as_str() != Some(current.id.as_str())
    {
        return Err("The id of a node cannot change.".to_owned());
    }
    if let Some(labels) = object.get("labels") {
        let labels = json_labels(labels)?;
        changes.add_labels = labels
            .iter()
            .filter(|label| !current.labels.contains(label))
            .cloned()
            .collect();
        changes.remove_labels = current
            .labels
            .iter()
            .filter(|label| !labels.contains(label))
            .cloned()
            .collect();
    }
    let Some(properties) = object.get("properties") else {
        return Ok(());
    };
    let properties = json_object(properties, "The properties")?;
    for (name, json) in properties {
        let value = current.properties.get(name);
        if json.is_null() {
            if value.is_some() {
                changes.remove.insert(name.clone());
            }
            continue;
        }
        if value.is_some_and(|value| to_json(value) == *json) {
            continue;
        }
        let new_value =
            convert_json(value, json).map_err(|message| format!("{name}: {message}"))?;
        changes.set.insert(name.clone(), new_value);
    }
    for name in current.properties.keys() {
        if !properties.contains_key(name) {
            changes.remove.insert(name.clone());
        }
    }
    Ok(())
}

/// The column of a cell. A cell of a column that cannot change is an error.
fn column(target: &EditTarget, position: u32) -> Result<&str, QueryError> {
    if target.read_only.contains(&position) {
        return Err(change_error("A change names a column that cannot change."));
    }
    usize::try_from(position)
        .ok()
        .and_then(|index| target.columns.get(index))
        .map(String::as_str)
        .ok_or_else(|| change_error("A change names a column that is not in the result."))
}

/// The changes of the cells of one node. The cells of the properties come after the
/// cell of the node, thus a property cell wins.
fn update_changes(
    target: &EditTarget,
    current: &Node,
    cells: &[CellChange],
) -> Result<NodeChanges, QueryError> {
    let mut changes = NodeChanges::default();
    for cell in cells {
        if column(target, cell.column)? == NODE {
            let text = cell.value.as_deref().ok_or_else(|| {
                change_error("A node cannot be NULL. Delete the row to delete the node.")
            })?;
            node_text_changes(current, text, &mut changes).map_err(change_error)?;
        }
    }
    for cell in cells {
        let Some(name) = column(target, cell.column)?.strip_prefix(PROPERTY) else {
            continue;
        };
        let value = convert(current.properties.get(name), cell.value.as_deref())
            .map_err(|message| change_error(format!("{name}: {message}")))?;
        changes.remove.remove(name);
        changes.set.insert(name.to_owned(), value);
    }
    Ok(changes)
}

/// The labels and the properties of a new node. A node cell can be the JSON of a
/// node or a JSON object of properties.
fn insert_changes(target: &EditTarget, cells: &[CellChange]) -> Result<NodeChanges, QueryError> {
    let mut changes = NodeChanges {
        add_labels: serde_json::from_str(&target.detail).unwrap_or_default(),
        ..NodeChanges::default()
    };
    for cell in cells {
        let column = column(target, cell.column)?;
        let Some(text) = cell.value.as_deref() else {
            continue;
        };
        if let Some(name) = column.strip_prefix(PROPERTY) {
            changes
                .set
                .insert(name.to_owned(), NewValue::plain(inferred(text)));
        } else if column == NODE {
            let json: Json =
                serde_json::from_str(text).map_err(|_| change_error(not_a("JSON", text)))?;
            let object = json_object(&json, "The node").map_err(change_error)?;
            let is_node_form = !object.is_empty()
                && object
                    .keys()
                    .all(|key| matches!(key.as_str(), "id" | "labels" | "properties"));
            let properties = if is_node_form {
                if let Some(labels) = object.get("labels") {
                    for label in json_labels(labels).map_err(change_error)? {
                        if !changes.add_labels.contains(&label) {
                            changes.add_labels.push(label);
                        }
                    }
                }
                match object.get("properties") {
                    Some(properties) => {
                        json_object(properties, "The properties").map_err(change_error)?
                    }
                    None => &serde_json::Map::new(),
                }
            } else {
                object
            };
            for (name, json) in properties {
                if !json.is_null() {
                    changes
                        .set
                        .insert(name.clone(), NewValue::plain(from_json(json)));
                }
            }
        }
    }
    Ok(changes)
}

/// Adds ` SET …` and ` REMOVE …` for the changes.
fn write_changes(planned: &mut Planned, changes: &NodeChanges) {
    let mut first = true;
    let mut separator = |planned: &mut Planned, clause: &str| {
        planned.text(if first { clause } else { ", " });
        first = false;
    };
    for (name, value) in &changes.set {
        separator(planned, " SET ");
        planned
            .text(&format!("v.{} = ", quoted(name)))
            .new_value(value);
    }
    for label in &changes.add_labels {
        separator(planned, " SET ");
        planned.text(&format!("v:{}", quoted(label)));
    }
    let mut first = true;
    let removed = changes
        .remove
        .iter()
        .map(|name| format!("v.{}", quoted(name)))
        .chain(
            changes
                .remove_labels
                .iter()
                .map(|label| format!("v:{}", quoted(label))),
        );
    for item in removed {
        planned
            .text(if first { " REMOVE " } else { ", " })
            .text(&item);
        first = false;
    }
}

/// The element id of the node of a key: the cell of `elementId(v)`, or the id in the
/// JSON of the node.
///
/// # Errors
///
/// Returns an error if the key has no element id.
pub fn key_id(target: &EditTarget, key: &[String]) -> Result<String, QueryError> {
    let missing = || change_error("The key of the row has no element id.");
    let position = target.key.first().ok_or_else(missing)?;
    let column = usize::try_from(*position)
        .ok()
        .and_then(|index| target.columns.get(index))
        .ok_or_else(missing)?;
    let text = key.first().ok_or_else(missing)?;
    if column == ID {
        return Ok(text.clone());
    }
    serde_json::from_str::<Json>(text)
        .ok()
        .and_then(|json| json.get("id")?.as_str().map(str::to_owned))
        .ok_or_else(missing)
}

/// The statement that reads the node of an element id.
#[must_use]
pub fn read_statement(id: &str) -> Planned {
    let mut planned = Planned::default();
    planned
        .text("MATCH (v) WHERE elementId(v) = ")
        .parameter(Value::from(id))
        .text(" RETURN v");
    planned
}

/// The statement that counts the relationships of the node of an element id. The
/// server checks them only at the commit. This check gives the failed row.
#[must_use]
pub fn links_statement(id: &str) -> Planned {
    let mut planned = Planned::default();
    planned
        .text("MATCH (v) WHERE elementId(v) = ")
        .parameter(Value::from(id))
        .text(" RETURN size([(v)--() | 1])");
    planned
}

/// The cause when a deleted node has relationships.
#[must_use]
pub fn has_links(count: i64) -> QueryError {
    QueryError {
        hint: Some(
            "Delete its relationships first, or use DETACH DELETE in a statement.".to_owned(),
        ),
        ..change_error(format!(
            "The node has {count} relationship{}. A node with relationships cannot be deleted.",
            if count == 1 { "" } else { "s" }
        ))
    }
}

/// The statement of one change. An update needs the current node. Without it, the
/// statement for the user has the types that JSON gives the texts.
///
/// # Errors
///
/// Returns the cause if a value does not fit its property or a change names a
/// column that cannot change.
pub fn plan(
    target: &EditTarget,
    change: &RowChange,
    current: Option<&Node>,
) -> Result<Planned, QueryError> {
    let mut planned = Planned::default();
    match change {
        RowChange::Update { key, cells } => {
            let id = key_id(target, key)?;
            let empty = Node {
                id: id.clone(),
                labels: Vec::new(),
                properties: BTreeMap::new(),
            };
            let changes = update_changes(target, current.unwrap_or(&empty), cells)?;
            planned
                .text("MATCH (v) WHERE elementId(v) = ")
                .parameter(Value::from(id.as_str()));
            write_changes(&mut planned, &changes);
            planned.text(" RETURN v");
        }
        RowChange::Delete { key } => {
            let id = key_id(target, key)?;
            planned
                .text("MATCH (v) WHERE elementId(v) = ")
                .parameter(Value::from(id.as_str()))
                .text(" DELETE v");
        }
        RowChange::Insert { cells } => {
            let mut changes = insert_changes(target, cells)?;
            let labels: String = changes
                .add_labels
                .iter()
                .map(|label| format!(":{}", quoted(label)))
                .collect();
            changes.add_labels.clear();
            planned.text(&format!("CREATE (v{labels})"));
            write_changes(&mut planned, &changes);
            planned.text(" RETURN v");
        }
    }
    Ok(planned)
}

/// The row of a node in the columns of the target.
#[must_use]
pub fn row(target: &EditTarget, node: &Value) -> Row {
    let parsed = Node::from_value(node);
    target
        .columns
        .iter()
        .map(|column| {
            if column == NODE {
                cell(node)
            } else if column == ID {
                parsed.as_ref().map(|node| node.id.clone())
            } else {
                let name = column.strip_prefix(PROPERTY)?;
                parsed
                    .as_ref()
                    .and_then(|node| node.properties.get(name))
                    .and_then(cell)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packstream::map;

    fn target(columns: &[&str]) -> EditTarget {
        EditTarget {
            schema: "nodes".to_owned(),
            table: "Person".to_owned(),
            columns: columns.iter().map(|column| (*column).to_owned()).collect(),
            key: vec![0],
            read_only: columns
                .iter()
                .position(|column| *column == ID)
                .map(|index| vec![index as u32])
                .unwrap_or_default(),
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: true,
            detail: r#"["Person"]"#.to_owned(),
        }
    }

    fn node_value() -> Value {
        Value::Struct {
            tag: NODE_TAG,
            fields: vec![
                Value::Integer(7),
                Value::List(vec![Value::from("Person")]),
                map([
                    ("name", Value::from("Ada")),
                    ("born", Value::Integer(1815)),
                    (
                        "since",
                        Value::Struct {
                            tag: 0x44,
                            fields: vec![Value::Integer(0)],
                        },
                    ),
                ]),
                Value::from("4:db:7"),
            ],
        }
    }

    fn node() -> Node {
        Node::from_value(&node_value()).unwrap()
    }

    fn cell_change(column: u32, value: Option<&str>) -> CellChange {
        CellChange {
            column,
            value: value.map(str::to_owned),
        }
    }

    fn update(key: &str, cells: Vec<CellChange>) -> RowChange {
        RowChange::Update {
            key: vec![key.to_owned()],
            cells,
        }
    }

    #[test]
    fn a_node_value_gives_its_id_labels_and_properties() {
        let node = node();

        assert_eq!(node.id, "4:db:7");
        assert_eq!(node.labels, ["Person"]);
        assert_eq!(node.properties["born"], Value::Integer(1815));
        assert!(Node::from_value(&Value::Integer(1)).is_none());
    }

    #[test]
    fn a_property_cell_keeps_the_type_of_its_value() {
        let target = target(&["id", "property:born", "property:since", "property:name"]);
        let change = update(
            "4:db:7",
            vec![
                cell_change(1, Some("1816")),
                cell_change(2, Some("2026-11-29")),
                cell_change(3, Some("42")),
            ],
        );

        let planned = plan(&target, &change, Some(&node())).unwrap();
        let (text, parameters) = planned.cypher();

        assert_eq!(
            text,
            "MATCH (v) WHERE elementId(v) = $p0 SET v.`born` = $p1, v.`name` = $p2, \
             v.`since` = date($p3) RETURN v"
        );
        assert_eq!(parameters.get("p1"), Some(&Value::Integer(1816)));
        assert_eq!(parameters.get("p2"), Some(&Value::from("42")));
        assert_eq!(
            planned.display(),
            "MATCH (v) WHERE elementId(v) = '4:db:7' SET v.`born` = 1816, v.`name` = '42', \
             v.`since` = date('2026-11-29') RETURN v"
        );
    }

    #[test]
    fn a_wrong_text_for_the_type_is_an_error() {
        let target = target(&["id", "property:born"]);
        let change = update("4:db:7", vec![cell_change(1, Some("soon"))]);

        let error = plan(&target, &change, Some(&node())).unwrap_err();

        assert_eq!(error.message, "born: `soon` is not an integer.");
    }

    #[test]
    fn a_new_property_has_the_type_that_json_gives_it() {
        assert_eq!(inferred("12"), Value::Integer(12));
        assert_eq!(inferred("1.5"), Value::Float(1.5));
        assert_eq!(inferred("true"), Value::Boolean(true));
        assert_eq!(inferred("\"12\""), Value::from("12"));
        assert_eq!(
            inferred("[1, \"a\"]"),
            Value::List(vec![Value::Integer(1), Value::from("a")])
        );
        assert_eq!(inferred("Ada"), Value::from("Ada"));
    }

    #[test]
    fn the_json_of_a_node_sets_and_removes_properties_and_labels() {
        let target = target(&["node"]);
        let text = r#"{"id":"4:db:7","labels":["Person","Author"],
            "properties":{"name":"Ada King","born":1815,"since":"2026-01-01","title":"Countess"}}"#;
        let key = r#"{"id":"4:db:7"}"#;
        let change = update(key, vec![cell_change(0, Some(text))]);

        let planned = plan(&target, &change, Some(&node())).unwrap();

        assert_eq!(
            planned.display(),
            "MATCH (v) WHERE elementId(v) = '4:db:7' SET v.`name` = 'Ada King', \
             v.`since` = date('2026-01-01'), v.`title` = 'Countess', v:`Author` RETURN v"
        );
        let removed = r#"{"labels":[],"properties":{"name":"Ada"}}"#;
        let change = update(key, vec![cell_change(0, Some(removed))]);
        assert_eq!(
            plan(&target, &change, Some(&node())).unwrap().display(),
            "MATCH (v) WHERE elementId(v) = '4:db:7' REMOVE v.`born`, v.`since`, v:`Person` RETURN v"
        );
    }

    #[test]
    fn the_id_of_a_node_cannot_change() {
        let target = target(&["node"]);
        let change = update(
            r#"{"id":"4:db:7"}"#,
            vec![cell_change(0, Some(r#"{"id":"4:db:8"}"#))],
        );

        assert!(plan(&target, &change, Some(&node())).is_err());
        let null = update(r#"{"id":"4:db:7"}"#, vec![cell_change(0, None)]);
        assert!(plan(&target, &null, Some(&node())).is_err());
    }

    #[test]
    fn an_insert_creates_the_node_with_the_labels_of_the_pattern() {
        let target = target(&["node", "property:age"]);
        let change = RowChange::Insert {
            cells: vec![
                cell_change(0, Some(r#"{"name":"Grace","note":"it's"}"#)),
                cell_change(1, Some("85")),
            ],
        };

        assert_eq!(
            plan(&target, &change, None).unwrap().display(),
            "CREATE (v:`Person`) SET v.`age` = 85, v.`name` = 'Grace', v.`note` = 'it\\'s' RETURN v"
        );
        let node_form = RowChange::Insert {
            cells: vec![cell_change(
                0,
                Some(r#"{"labels":["Admin"],"properties":{"name":"Lin"}}"#),
            )],
        };
        assert_eq!(
            plan(&target, &node_form, None).unwrap().display(),
            "CREATE (v:`Person`:`Admin`) SET v.`name` = 'Lin' RETURN v"
        );
        let empty = RowChange::Insert { cells: Vec::new() };
        assert_eq!(
            plan(&target, &empty, None).unwrap().display(),
            "CREATE (v:`Person`) RETURN v"
        );
    }

    #[test]
    fn a_delete_finds_the_node_by_its_element_id() {
        let target = target(&["id", "property:name"]);
        let change = RowChange::Delete {
            key: vec!["4:db:7".to_owned()],
        };

        assert_eq!(
            plan(&target, &change, None).unwrap().display(),
            "MATCH (v) WHERE elementId(v) = '4:db:7' DELETE v"
        );
        assert!(
            plan(
                &target,
                &update("4:db:7", vec![cell_change(0, Some("x"))]),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn names_and_strings_are_escaped() {
        assert_eq!(quoted("a`b"), "`a``b`");
        assert_eq!(string_literal("a\\b'c\nd"), "'a\\\\b\\'c\\nd'");
    }

    #[test]
    fn the_row_has_the_cells_of_the_columns() {
        let target = target(&["id", "property:born", "property:none", "node"]);
        let row = row(&target, &node_value());

        assert_eq!(row[0].as_deref(), Some("4:db:7"));
        assert_eq!(row[1].as_deref(), Some("1815"));
        assert_eq!(row[2], None);
        assert!(row[3].as_deref().unwrap().contains("\"Ada\""));
    }
}
