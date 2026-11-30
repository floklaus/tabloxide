//! Changes of documents in the grid. Section 13 of `docs/Connector Design.md`.
//!
//! The key of a row is `_id`. The grid shows `_id` as text, and the text of a
//! number and of a string can be the same. Thus the commit looks for the document
//! with each possible value of the text, and it continues only with exactly one
//! document. A changed field keeps the BSON type that it has in the document.

use crate::rows::{MORE_FIELDS, cell};
use crate::value::to_bson;
use mongodb::bson::{Bson, DateTime, Decimal128, Document, doc, oid::ObjectId};
use std::str::FromStr;
use tabloxide_core::mongo::{Statement, Value, parse_statement};
use tabloxide_core::{EditCheck, EditTarget, QueryError, QueryErrorKind, Row, RowChange};

pub const ID: &str = "_id";

/// The calls after `find` that keep each row a document of the collection.
const ROW_CALLS: [&str; 3] = ["sort", "skip", "limit"];

fn read_only(reason: &str) -> EditCheck {
    EditCheck::ReadOnly {
        reason: reason.to_owned(),
    }
}

/// `true` if the projection removes `_id`, for example `{ _id: 0 }`.
fn hides_id(projection: Option<&Value>) -> bool {
    match projection.and_then(|value| value.field(ID)) {
        Some(Value::Number(text)) => text == "0",
        Some(Value::Bool(value)) => !value,
        _ => false,
    }
}

/// Tells if the grid can change the documents of the result of `statement`.
/// `current` is the database of the session. `is_atomic` is `true` if the server
/// has transactions.
#[must_use]
pub fn check(statement: &str, columns: &[String], current: &str, is_atomic: bool) -> EditCheck {
    let Ok(Statement::Collection {
        database,
        collection,
        method,
        chain,
    }) = parse_statement(statement)
    else {
        return read_only("Only the result of find() can change.");
    };
    if method.name != "find" {
        return read_only("Only the result of find() can change.");
    }
    if chain
        .iter()
        .any(|call| !ROW_CALLS.contains(&call.name.as_str()))
    {
        return read_only("The statement can have only sort(), skip(), and limit() after find().");
    }
    if hides_id(method.args.get(1)) {
        return read_only("The result needs the field _id to find each document.");
    }
    let Some(key) = columns.iter().position(|name| name == ID) else {
        return read_only("The result needs the field _id to find each document.");
    };
    let position = |index: usize| u32::try_from(index).unwrap_or(u32::MAX);
    let read_only_columns = columns
        .iter()
        .enumerate()
        .filter(|(_, name)| *name == ID || *name == MORE_FIELDS)
        .map(|(index, _)| position(index))
        .collect();
    EditCheck::Editable {
        target: EditTarget {
            schema: database.unwrap_or_else(|| current.to_owned()),
            table: collection,
            columns: columns.to_vec(),
            key: vec![position(key)],
            read_only: read_only_columns,
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic,
            detail: String::new(),
        },
    }
}

/// Reads `text` as the MongoDB shell reads a value, for example `42`, `"a"`,
/// `ObjectId("…")`, or `{ a: 1 }`. `None` if the text is not one value.
#[must_use]
pub fn shell_value(text: &str) -> Option<Bson> {
    // The parser reads statements. The text goes into a find() that never runs.
    let Ok(Statement::Collection { method, chain, .. }) =
        parse_statement(&format!("db.value.find({text})"))
    else {
        return None;
    };
    match (method.args.as_slice(), chain.is_empty()) {
        ([value], true) => to_bson(value).ok(),
        _ => None,
    }
}

/// The value of a field that the document does not have: as the shell reads the
/// text, else the text as a string.
fn inferred(text: &str) -> Bson {
    shell_value(text).unwrap_or_else(|| Bson::String(text.to_owned()))
}

/// The values that the text of an `_id` can be. The commit accepts only exactly one
/// document with one of them.
#[must_use]
pub fn key_candidates(text: &str) -> Vec<Bson> {
    let mut candidates = vec![Bson::String(text.to_owned())];
    if let Some(value) = shell_value(text) {
        candidates.push(value);
    }
    if let Ok(date) = DateTime::parse_rfc3339_str(text) {
        candidates.push(Bson::DateTime(date));
    }
    if let Ok(id) = ObjectId::parse_str(text) {
        candidates.push(Bson::ObjectId(id));
    }
    candidates.dedup();
    candidates
}

fn not_a(kind: &str, text: &str) -> String {
    format!("`{text}` is not {kind}.")
}

fn number(text: &str) -> Result<Bson, String> {
    if let Ok(value) = text.parse::<i32>() {
        return Ok(Bson::Int32(value));
    }
    if let Ok(value) = text.parse::<i64>() {
        return Ok(Bson::Int64(value));
    }
    text.parse::<f64>()
        .map(Bson::Double)
        .map_err(|_| not_a("a number", text))
}

/// Converts the grid text of a field into BSON of the type of `current`, the value
/// that the document has now. `None` is NULL.
///
/// # Errors
///
/// Returns the cause if the text does not fit the type, or if the grid cannot
/// write the type.
pub fn convert(current: Option<&Bson>, text: Option<&str>) -> Result<Bson, String> {
    let Some(text) = text else {
        return Ok(Bson::Null);
    };
    match current {
        None | Some(Bson::Null | Bson::Undefined) => Ok(inferred(text)),
        Some(Bson::String(_)) => Ok(Bson::String(text.to_owned())),
        Some(Bson::Int32(_) | Bson::Int64(_)) => number(text),
        Some(Bson::Double(_)) => text
            .parse::<f64>()
            .map(Bson::Double)
            .map_err(|_| not_a("a number", text)),
        Some(Bson::Decimal128(_)) => Decimal128::from_str(text)
            .map(Bson::Decimal128)
            .map_err(|_| not_a("a decimal number", text)),
        Some(Bson::Boolean(_)) => match text {
            "true" => Ok(Bson::Boolean(true)),
            "false" => Ok(Bson::Boolean(false)),
            _ => Err(not_a("true or false", text)),
        },
        Some(Bson::DateTime(_)) => DateTime::parse_rfc3339_str(text)
            .map(Bson::DateTime)
            .map_err(|_| not_a("a date, for example 2026-11-29T10:00:00Z", text)),
        Some(Bson::ObjectId(_)) => match shell_value(text) {
            Some(value @ Bson::ObjectId(_)) => Ok(value),
            _ => ObjectId::parse_str(text)
                .map(Bson::ObjectId)
                .map_err(|_| not_a("an ObjectId", text)),
        },
        Some(Bson::Binary(_)) => match shell_value(text) {
            Some(value @ Bson::Binary(_)) => Ok(value),
            _ => Err(not_a("a UUID(\"…\") value", text)),
        },
        // The grid shows documents and arrays as relaxed Extended JSON.
        Some(Bson::Document(_) | Bson::Array(_)) => serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .and_then(|json| Bson::try_from(json).ok())
            .ok_or_else(|| not_a("JSON", text)),
        Some(other) => Err(format!(
            "The field has the BSON type {:?}. The grid cannot change it.",
            other.element_type()
        )),
    }
}

/// The text of a value in a statement for the user.
fn literal(text: Option<&str>) -> String {
    match text {
        None => "null".to_owned(),
        Some(text) if shell_value(text).is_some() => text.to_owned(),
        Some(text) => serde_json::to_string(text).unwrap_or_default(),
    }
}

fn field_list(target: &EditTarget, cells: &[tabloxide_core::CellChange]) -> String {
    let fields: Vec<String> = cells
        .iter()
        .map(|cell| {
            let name = target
                .columns
                .get(usize::try_from(cell.column).unwrap_or(usize::MAX))
                .map(String::as_str)
                .unwrap_or_default();
            format!(
                "{}: {}",
                serde_json::to_string(name).unwrap_or_default(),
                literal(cell.value.as_deref())
            )
        })
        .collect();
    format!("{{ {} }}", fields.join(", "))
}

/// The statements of the changes in the syntax of the MongoDB shell, for the user.
/// The commit converts each value to the type of its field.
#[must_use]
pub fn statements(target: &EditTarget, changes: &[RowChange]) -> Vec<String> {
    let collection = format!(
        "db.getSiblingDB({}).getCollection({})",
        serde_json::to_string(&target.schema).unwrap_or_default(),
        serde_json::to_string(&target.table).unwrap_or_default()
    );
    let id = |key: &[String]| literal(key.first().map(String::as_str));
    changes
        .iter()
        .map(|change| match change {
            RowChange::Update { key, cells } => format!(
                "{collection}.updateOne({{ _id: {} }}, {{ $set: {} }})",
                id(key),
                field_list(target, cells)
            ),
            RowChange::Delete { key } => {
                format!("{collection}.deleteOne({{ _id: {} }})", id(key))
            }
            RowChange::Insert { cells } => {
                format!("{collection}.insertOne({})", field_list(target, cells))
            }
        })
        .collect()
}

/// The row of a document in the columns of the target. The column `(more fields)`
/// has the fields that are not columns.
#[must_use]
pub fn row(columns: &[String], document: &Document) -> Row {
    columns
        .iter()
        .map(|name| {
            if name == MORE_FIELDS {
                let extra: Document = document
                    .iter()
                    .filter(|(key, _)| !columns.contains(key))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                (!extra.is_empty())
                    .then(|| Bson::Document(extra).into_relaxed_extjson().to_string())
            } else {
                document.get(name).and_then(cell)
            }
        })
        .collect()
}

/// An error of a change for the user.
pub fn change_error(message: impl Into<String>) -> QueryError {
    QueryError::new(QueryErrorKind::Database, message)
}

/// The cause when the key does not find exactly one document.
#[must_use]
pub fn count_error(count: usize) -> QueryError {
    if count == 0 {
        change_error(
            "The document is not in the collection now. A different session can have deleted it.",
        )
    } else {
        change_error(
            "More than one document has this _id text, for example a number and a string. The grid cannot select one.",
        )
    }
}

/// The filter that finds the document of a key text with each of its possible values.
#[must_use]
pub fn key_filter(key: &[String]) -> Document {
    let text = key.first().map(String::as_str).unwrap_or_default();
    doc! { ID: { "$in": key_candidates(text) } }
}

/// The `$set` document of an update, with the types of the current document.
///
/// # Errors
///
/// Returns the cause if a cell names a column that cannot change or a value does
/// not fit its field.
pub fn set_document(
    target: &EditTarget,
    current: &Document,
    cells: &[tabloxide_core::CellChange],
) -> Result<Document, QueryError> {
    let mut set = Document::new();
    for cell in cells {
        let name = column(target, cell.column)?;
        let value = convert(current.get(name), cell.value.as_deref())
            .map_err(|message| change_error(format!("{name}: {message}")))?;
        set.insert(name.to_owned(), value);
    }
    Ok(set)
}

/// The new document of an insert. A field without a value in the document has the
/// type that the shell reads from the text.
///
/// # Errors
///
/// Returns the cause if a cell names a column that cannot change.
pub fn new_document(
    target: &EditTarget,
    cells: &[tabloxide_core::CellChange],
) -> Result<Document, QueryError> {
    let mut document = Document::new();
    for cell in cells {
        let name = column(target, cell.column)?;
        document.insert(
            name.to_owned(),
            cell.value.as_deref().map_or(Bson::Null, inferred),
        );
    }
    Ok(document)
}

fn column(target: &EditTarget, position: u32) -> Result<&str, QueryError> {
    if target.read_only.contains(&position) {
        return Err(change_error("A change names a field that cannot change."));
    }
    usize::try_from(position)
        .ok()
        .and_then(|index| target.columns.get(index))
        .map(String::as_str)
        .ok_or_else(|| change_error("A change names a field that is not in the result."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tabloxide_core::CellChange;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    fn reason(check: &EditCheck) -> &str {
        match check {
            EditCheck::ReadOnly { reason } => reason,
            EditCheck::Editable { .. } => "editable",
        }
    }

    #[test]
    fn a_find_with_id_is_editable_and_id_is_read_only() {
        let check = check(
            "db.orders.find({ status: 'open' }).sort({ total: -1 }).limit(10)",
            &names(&["_id", "status", "total"]),
            "shop",
            false,
        );

        let EditCheck::Editable { target } = check else {
            panic!("{check:?}");
        };
        assert_eq!(
            (target.schema.as_str(), target.table.as_str()),
            ("shop", "orders")
        );
        assert_eq!(target.key, [0]);
        assert_eq!(target.read_only, [0]);
        assert!(!target.is_atomic);
    }

    #[test]
    fn other_statements_and_results_without_id_are_read_only() {
        let columns = names(&["_id", "n"]);
        assert!(
            reason(&check("db.orders.aggregate([])", &columns, "shop", true)).contains("find()")
        );
        assert!(
            reason(&check("db.orders.find().count()", &columns, "shop", true)).contains("sort()")
        );
        assert!(
            reason(&check(
                "db.orders.find({}, { _id: 0 })",
                &columns,
                "shop",
                true
            ))
            .contains("_id")
        );
        assert!(reason(&check("db.orders.find()", &names(&["n"]), "shop", true)).contains("_id"));
    }

    #[test]
    fn the_key_text_finds_a_number_a_string_and_an_object_id() {
        let id = ObjectId::new();

        assert_eq!(
            key_candidates("7"),
            [Bson::String("7".to_owned()), Bson::Int32(7)]
        );
        assert!(
            key_candidates(&format!("ObjectId(\"{}\")", id.to_hex())).contains(&Bson::ObjectId(id))
        );
        assert_eq!(key_candidates("abc"), [Bson::String("abc".to_owned())]);
    }

    #[test]
    fn a_new_value_keeps_the_type_of_its_field() {
        let date = DateTime::parse_rfc3339_str("2026-11-29T10:00:00Z").unwrap();

        assert_eq!(
            convert(Some(&Bson::String("a".into())), Some("42")),
            Ok(Bson::String("42".into()))
        );
        assert_eq!(
            convert(Some(&Bson::Int32(1)), Some("42")),
            Ok(Bson::Int32(42))
        );
        assert_eq!(
            convert(Some(&Bson::Double(1.0)), Some("2")),
            Ok(Bson::Double(2.0))
        );
        assert_eq!(
            convert(Some(&Bson::Boolean(false)), Some("true")),
            Ok(Bson::Boolean(true))
        );
        assert_eq!(
            convert(Some(&Bson::DateTime(date)), Some("2026-11-29T10:00:00Z")),
            Ok(Bson::DateTime(date))
        );
        assert_eq!(
            convert(
                Some(&Bson::Document(doc! {})),
                Some("{\"a\": {\"$oid\": \"65f0a1b2c3d4e5f601234567\"}}")
            ),
            Ok(Bson::Document(
                doc! { "a": ObjectId::parse_str("65f0a1b2c3d4e5f601234567").unwrap() }
            ))
        );
        assert!(convert(Some(&Bson::Int32(1)), Some("many")).is_err());
        assert_eq!(convert(Some(&Bson::Int32(1)), None), Ok(Bson::Null));
    }

    #[test]
    fn a_new_field_has_the_type_that_the_shell_reads() {
        assert_eq!(convert(None, Some("42")), Ok(Bson::Int32(42)));
        assert_eq!(
            convert(None, Some("plain text")),
            Ok(Bson::String("plain text".into()))
        );
        assert_eq!(
            convert(None, Some("{ a: [1, 2] }")),
            Ok(Bson::Document(doc! { "a": [1, 2] }))
        );
    }

    #[test]
    fn a_value_cannot_add_a_second_statement() {
        assert_eq!(shell_value("1); db.orders.drop("), None);
    }

    #[test]
    fn the_statements_use_the_syntax_of_the_shell() {
        let target = EditTarget {
            schema: "shop".to_owned(),
            table: "orders".to_owned(),
            columns: names(&["_id", "customer", "total"]),
            key: vec![0],
            read_only: vec![0],
            can_update: true,
            can_delete: true,
            can_insert: true,
            is_atomic: false,
            detail: String::new(),
        };
        let changes = [
            RowChange::Update {
                key: vec!["7".to_owned()],
                cells: vec![CellChange {
                    column: 1,
                    value: Some("Ann".to_owned()),
                }],
            },
            RowChange::Delete {
                key: vec!["ObjectId(\"65f0a1b2c3d4e5f601234567\")".to_owned()],
            },
            RowChange::Insert {
                cells: vec![CellChange {
                    column: 2,
                    value: Some("9.5".to_owned()),
                }],
            },
        ];

        let text = statements(&target, &changes);

        let prefix = "db.getSiblingDB(\"shop\").getCollection(\"orders\")";
        assert_eq!(
            text,
            [
                format!(
                    "{prefix}.updateOne({{ _id: 7 }}, {{ $set: {{ \"customer\": \"Ann\" }} }})"
                ),
                format!("{prefix}.deleteOne({{ _id: ObjectId(\"65f0a1b2c3d4e5f601234567\") }})"),
                format!("{prefix}.insertOne({{ \"total\": 9.5 }})"),
            ]
        );
    }

    #[test]
    fn the_row_has_the_extra_fields_in_the_last_column() {
        let columns = names(&["_id", "a", MORE_FIELDS]);

        let row = row(&columns, &doc! { "_id": 1, "a": "x", "b": true });

        assert_eq!(
            row,
            vec![
                Some("1".to_owned()),
                Some("x".to_owned()),
                Some("{\"b\":true}".to_owned())
            ]
        );
    }
}
