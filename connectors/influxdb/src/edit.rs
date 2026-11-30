//! New rows of a measurement in the grid. Section 13.5 of `docs/Connector Design.md`.
//!
//! InfluxDB 3 has no UPDATE and no DELETE of single points. Thus the grid can only add
//! rows. The commit writes all new rows in one line protocol request with
//! `accept_partial=false`: the server writes all lines or no line.

use crate::catalog::USER_SCHEMA;
use serde_json::Value as Json;
use tabloxide_core::sql::table_source;
use tabloxide_core::{
    CellChange, EditCheck, EditTarget, QueryError, QueryErrorKind, Row, RowChange,
};

/// The role and the type of a column, as the target keeps them in `detail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Time,
    Tag,
    Integer,
    Unsigned,
    Float,
    Text,
    Boolean,
    /// A column that the grid cannot write.
    Other,
}

impl Role {
    /// The role of a column from its Arrow type. A tag is a dictionary of strings.
    #[must_use]
    pub fn of(name: &str, data_type: &str) -> Self {
        match data_type {
            _ if name == "time" && data_type.starts_with("Timestamp") => Self::Time,
            "Dictionary(Int32, Utf8)" => Self::Tag,
            "Int64" => Self::Integer,
            "UInt64" => Self::Unsigned,
            "Float64" => Self::Float,
            "Utf8" => Self::Text,
            "Boolean" => Self::Boolean,
            _ => Self::Other,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Tag => "tag",
            Self::Integer => "integer",
            Self::Unsigned => "unsigned",
            Self::Float => "float",
            Self::Text => "string",
            Self::Boolean => "boolean",
            Self::Other => "other",
        }
    }

    fn from_code(code: &str) -> Self {
        [
            Self::Time,
            Self::Tag,
            Self::Integer,
            Self::Unsigned,
            Self::Float,
            Self::Text,
            Self::Boolean,
        ]
        .into_iter()
        .find(|role| role.code() == code)
        .unwrap_or(Self::Other)
    }

    fn is_field(self) -> bool {
        matches!(
            self,
            Self::Integer | Self::Unsigned | Self::Float | Self::Text | Self::Boolean
        )
    }
}

fn read_only(reason: &str) -> EditCheck {
    EditCheck::ReadOnly {
        reason: reason.to_owned(),
    }
}

/// The measurement of the result of `statement`: `SELECT … FROM <table>` in the
/// schema of the user. Returns its name or the cause for the user.
///
/// # Errors
///
/// Returns the cause if the statement does not read one table of the user.
pub fn measurement(statement: &str) -> Result<String, String> {
    let source = table_source(statement).map_err(|issue| issue.message().to_owned())?;
    if source
        .schema
        .as_ref()
        .is_some_and(|schema| schema.folded() != USER_SCHEMA)
    {
        return Err("Only the rows of a measurement can be added.".to_owned());
    }
    Ok(source.table.folded())
}

/// Tells if the grid can add rows to the result. `names` are the column names of
/// the result. `table_columns` are the names and the Arrow types of the columns of
/// the measurement.
#[must_use]
pub fn check(table: &str, names: &[String], table_columns: &[(String, String)]) -> EditCheck {
    if table_columns.is_empty() {
        return read_only("The table is not a measurement of the database.");
    }
    let mut roles = Vec::with_capacity(names.len());
    for name in names {
        let Some((_, data_type)) = table_columns.iter().find(|(column, _)| column == name) else {
            return read_only("Each column of the result must be a column of the measurement.");
        };
        roles.push(Role::of(name, data_type));
    }
    if !roles.iter().any(|role| role.is_field()) {
        return read_only("The result needs a field column to add rows.");
    }
    if names.iter().any(|name| name.contains('\n')) || table.contains('\n') {
        return read_only("The grid cannot write a name with a line break.");
    }
    let read_only_columns = roles
        .iter()
        .enumerate()
        .filter(|(_, role)| **role == Role::Other)
        .filter_map(|(index, _)| u32::try_from(index).ok())
        .collect();
    let codes: Vec<&str> = roles.iter().map(|role| role.code()).collect();
    EditCheck::Editable {
        target: EditTarget {
            schema: USER_SCHEMA.to_owned(),
            table: table.to_owned(),
            columns: names.to_vec(),
            key: Vec::new(),
            read_only: read_only_columns,
            can_update: false,
            can_delete: false,
            can_insert: true,
            is_atomic: true,
            detail: serde_json::to_string(&codes).unwrap_or_default(),
        },
    }
}

/// An error of a change for the user.
pub fn change_error(message: impl Into<String>) -> QueryError {
    QueryError::new(QueryErrorKind::Database, message)
}

/// Escapes a measurement name: a comma and a space.
fn escape_measurement(name: &str) -> String {
    name.replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace(' ', "\\ ")
}

/// Escapes a tag key, a tag value, or a field key: a comma, an equals sign, and a
/// space.
fn escape_key(text: &str) -> String {
    escape_measurement(text).replace('=', "\\=")
}

/// Writes a string field value in quotes.
fn string_value(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn not_a(kind: &str, text: &str) -> String {
    format!("`{text}` is not {kind}.")
}

/// The line protocol text of a field value of the role.
fn field_value(role: Role, text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    Ok(match role {
        Role::Integer => format!(
            "{}i",
            trimmed
                .parse::<i64>()
                .map_err(|_| not_a("an integer", text))?
        ),
        Role::Unsigned => format!(
            "{}u",
            trimmed
                .parse::<u64>()
                .map_err(|_| not_a("an unsigned integer", text))?
        ),
        Role::Float => {
            let number = trimmed
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or_else(|| not_a("a finite number", text))?;
            format!("{number:?}")
        }
        Role::Boolean => match trimmed {
            "true" => "true".to_owned(),
            "false" => "false".to_owned(),
            _ => return Err(not_a("true or false", text)),
        },
        Role::Text => string_value(text),
        Role::Time | Role::Tag | Role::Other => {
            return Err("This column is not a field.".to_owned());
        }
    })
}

/// The time of a cell in nanoseconds since 1970, from RFC 3339 or the text of the grid.
fn time_value(text: &str) -> Result<i64, String> {
    arrow_cast::parse::string_to_timestamp_nanos(text.trim())
        .map_err(|_| not_a("a time, for example 2026-11-29T10:00:00Z", text))
}

/// One new row: its line without the time, and its time if the row has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLine {
    pub text: String,
    pub time: Option<i64>,
    /// The tags of the line, for the read of the stored row.
    pub tags: Vec<(String, String)>,
}

impl NewLine {
    /// The line with the time. A row without a time gets `default_time`.
    #[must_use]
    pub fn with_time(&self, default_time: i64) -> String {
        format!("{} {}", self.text, self.time.unwrap_or(default_time))
    }
}

fn roles(target: &EditTarget) -> Vec<Role> {
    serde_json::from_str::<Vec<String>>(&target.detail)
        .unwrap_or_default()
        .iter()
        .map(|code| Role::from_code(code))
        .collect()
}

/// The line of one new row.
fn new_line(target: &EditTarget, cells: &[CellChange]) -> Result<NewLine, QueryError> {
    let roles = roles(target);
    let mut tags = Vec::new();
    let mut fields = Vec::new();
    let mut time = None;
    for cell in cells {
        let index = usize::try_from(cell.column).unwrap_or(usize::MAX);
        let (Some(name), Some(role)) = (target.columns.get(index), roles.get(index)) else {
            return Err(change_error(
                "A change names a column that is not in the result.",
            ));
        };
        let Some(text) = cell.value.as_deref() else {
            continue;
        };
        if text.contains('\n') || text.contains('\r') {
            return Err(change_error(format!(
                "{name}: A value cannot have a line break."
            )));
        }
        let failed = |message: String| change_error(format!("{name}: {message}"));
        match role {
            Role::Time => time = Some(time_value(text).map_err(failed)?),
            // A tag without a value is not in the line.
            Role::Tag if text.is_empty() => {}
            Role::Tag => tags.push((name.clone(), text.to_owned())),
            Role::Other => return Err(change_error("A change names a column that cannot change.")),
            field => fields.push(format!(
                "{}={}",
                escape_key(name),
                field_value(*field, text).map_err(failed)?
            )),
        }
    }
    if fields.is_empty() {
        return Err(change_error(
            "A new row needs a value in at least one field.",
        ));
    }
    let mut text = escape_measurement(&target.table);
    for (name, value) in &tags {
        text.push_str(&format!(",{}={}", escape_key(name), escape_key(value)));
    }
    text.push(' ');
    text.push_str(&fields.join(","));
    Ok(NewLine { text, time, tags })
}

/// The lines of the changes. Each change must be a new row.
///
/// # Errors
///
/// Returns the position of the change and the cause if a change is not a new row or
/// a value does not fit its column.
pub fn new_lines(
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<Vec<NewLine>, (usize, QueryError)> {
    changes
        .iter()
        .enumerate()
        .map(|(index, change)| match change {
            RowChange::Insert { cells } => new_line(target, cells).map_err(|error| (index, error)),
            _ => Err((
                index,
                change_error(
                    "InfluxDB 3 cannot change or delete rows. The grid can only add rows.",
                ),
            )),
        })
        .collect()
}

/// The statement that reads a new row back from the measurement.
#[must_use]
pub fn read_back_query(target: &EditTarget, line: &NewLine, time: i64) -> String {
    let identifier = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    let literal = |text: &str| format!("'{}'", text.replace('\'', "''"));
    let roles = roles(target);
    let columns: Vec<String> = target.columns.iter().map(|name| identifier(name)).collect();
    let mut conditions = vec![format!("time = to_timestamp_nanos({time})")];
    for (name, role) in target.columns.iter().zip(&roles) {
        if *role != Role::Tag {
            continue;
        }
        conditions.push(match line.tags.iter().find(|(tag, _)| tag == name) {
            Some((_, value)) => format!("{} = {}", identifier(name), literal(value)),
            None => format!("{} IS NULL", identifier(name)),
        });
    }
    format!(
        "SELECT {} FROM {} WHERE {} LIMIT 2",
        columns.join(", "),
        identifier(&target.table),
        conditions.join(" AND ")
    )
}

/// The position of the line that the server refused, from the JSON of its answer.
/// The first line is 0.
#[must_use]
pub fn refused_line(body: &str) -> Option<usize> {
    let json: Json = serde_json::from_str(body).ok()?;
    let data = json.get("data")?;
    let first = data.as_array().map_or(Some(data), |items| items.first())?;
    let number = first.get("line_number")?.as_u64()?;
    usize::try_from(number).ok()?.checked_sub(1)
}

/// The message of a refused write, from the JSON of the answer, else the text.
#[must_use]
pub fn refusal_message(body: &str) -> String {
    let Ok(json) = serde_json::from_str::<Json>(body) else {
        return body.trim().to_owned();
    };
    let detail = json
        .get("data")
        .and_then(|data| data.as_array().map_or(Some(data), |items| items.first()))
        .and_then(|first| first.get("error_message"))
        .and_then(Json::as_str);
    let error = json.get("error").and_then(Json::as_str);
    match (error, detail) {
        (_, Some(detail)) => detail.to_owned(),
        (Some(error), None) => error.to_owned(),
        (None, None) => body.trim().to_owned(),
    }
}

/// The row of a new line when the read back gives no row: the texts of the cells.
#[must_use]
pub fn row_of_cells(target: &EditTarget, cells: &[CellChange]) -> Row {
    (0..target.columns.len())
        .map(|index| {
            cells
                .iter()
                .find(|cell| usize::try_from(cell.column).ok() == Some(index))
                .and_then(|cell| cell.value.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Vec<(String, String)> {
        [
            ("co", "Int64"),
            ("count", "UInt64"),
            ("note", "Utf8"),
            ("ok", "Boolean"),
            ("room", "Dictionary(Int32, Utf8)"),
            ("temp", "Float64"),
            ("time", "Timestamp(ns)"),
            ("raw", "Binary"),
        ]
        .iter()
        .map(|(name, kind)| ((*name).to_owned(), (*kind).to_owned()))
        .collect()
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn target(columns: &[&str]) -> EditTarget {
        match check("home", &names(columns), &table()) {
            EditCheck::Editable { target } => target,
            EditCheck::ReadOnly { reason } => panic!("{reason}"),
        }
    }

    fn cell(column: u32, value: &str) -> CellChange {
        CellChange {
            column,
            value: Some(value.to_owned()),
        }
    }

    #[test]
    fn a_measurement_allows_only_new_rows() {
        let target = target(&["time", "room", "temp", "raw"]);

        assert!(target.can_insert && !target.can_update && !target.can_delete);
        assert!(target.is_atomic);
        assert!(target.key.is_empty());
        assert_eq!(target.read_only, [3]);
        assert_eq!(target.detail, r#"["time","tag","float","other"]"#);
    }

    #[test]
    fn other_results_are_read_only() {
        let reason = |names: &[&str], columns: &[(String, String)]| match check(
            "home",
            &self::names(names),
            columns,
        ) {
            EditCheck::ReadOnly { reason } => reason,
            EditCheck::Editable { .. } => panic!("editable"),
        };

        assert!(reason(&["temp"], &[]).contains("not a measurement"));
        assert!(reason(&["temp", "avg"], &table()).contains("column of the measurement"));
        assert!(reason(&["time", "room"], &table()).contains("field column"));
        assert_eq!(measurement("SELECT * FROM home LIMIT 5").unwrap(), "home");
        assert_eq!(measurement("SELECT * FROM iox.\"Home\"").unwrap(), "Home");
        assert!(measurement("SELECT * FROM system.queries").is_err());
        assert!(measurement("SELECT room, avg(temp) FROM home GROUP BY room").is_err());
    }

    #[test]
    fn a_new_row_is_one_line_with_the_types_of_the_fields() {
        let target = target(&["time", "room", "temp", "co", "count", "ok", "note"]);
        let changes = vec![
            RowChange::Insert {
                cells: vec![
                    cell(1, "Living Room"),
                    cell(2, "21"),
                    cell(3, "4"),
                    cell(4, "7"),
                    cell(5, "true"),
                    cell(6, "say \"hi\""),
                ],
            },
            RowChange::Insert {
                cells: vec![cell(0, "2026-11-29T10:00:00Z"), cell(2, "20.5")],
            },
        ];

        let lines = new_lines(&target, &changes).unwrap();

        assert_eq!(
            lines[0].text,
            "home,room=Living\\ Room temp=21.0,co=4i,count=7u,ok=true,note=\"say \\\"hi\\\"\""
        );
        assert_eq!(lines[0].time, None);
        assert_eq!(lines[0].with_time(5), format!("{} 5", lines[0].text));
        assert_eq!(lines[1].text, "home temp=20.5");
        assert_eq!(lines[1].time, Some(1_795_946_400_000_000_000));
    }

    #[test]
    fn a_wrong_value_names_its_change_and_its_column() {
        let target = target(&["room", "temp", "co"]);
        let changes = vec![
            RowChange::Insert {
                cells: vec![cell(1, "1")],
            },
            RowChange::Insert {
                cells: vec![cell(2, "4.5")],
            },
        ];

        let (index, error) = new_lines(&target, &changes).unwrap_err();

        assert_eq!(index, 1);
        assert_eq!(error.message, "co: `4.5` is not an integer.");
        let no_field = vec![RowChange::Insert {
            cells: vec![cell(0, "Kitchen")],
        }];
        assert!(
            new_lines(&target, &no_field)
                .unwrap_err()
                .1
                .message
                .contains("field")
        );
        let update = vec![RowChange::Delete { key: Vec::new() }];
        assert!(new_lines(&target, &update).is_err());
    }

    #[test]
    fn names_and_values_are_escaped() {
        assert_eq!(escape_measurement("a b,c"), "a\\ b\\,c");
        assert_eq!(escape_key("k=v x"), "k\\=v\\ x");
        assert_eq!(string_value("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    #[test]
    fn the_read_back_finds_the_series_and_the_time() {
        let target = target(&["time", "room", "temp"]);
        let line = NewLine {
            text: String::new(),
            time: None,
            tags: Vec::new(),
        };

        assert_eq!(
            read_back_query(&target, &line, 9),
            "SELECT \"time\", \"room\", \"temp\" FROM \"home\" \
             WHERE time = to_timestamp_nanos(9) AND \"room\" IS NULL LIMIT 2"
        );
    }

    #[test]
    fn the_answer_of_a_refused_write_gives_the_line_and_the_message() {
        let body = r#"{"error":"parsing failed","data":[{"original_line":"x","line_number":2,"error_message":"invalid column type for column 'co'"}]}"#;

        assert_eq!(refused_line(body), Some(1));
        assert_eq!(refusal_message(body), "invalid column type for column 'co'");
        assert_eq!(refused_line("not json"), None);
        assert_eq!(refusal_message(" text "), "text");
        assert_eq!(refusal_message(r#"{"error":"bad"}"#), "bad");
    }
}
