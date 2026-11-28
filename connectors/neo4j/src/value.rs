//! Converts the values of a Neo4j result into the columns and the text rows of
//! Tabloxide.
//!
//! A node, a relationship, and a path become JSON in a fixed form. The graph view of
//! Tabloxide reads this form:
//!
//! - node: `{"id": "4:…:0", "labels": ["Person"], "properties": {…}}`
//! - relationship: `{"id": "5:…:0", "type": "ACTED_IN", "start": "4:…:0",
//!   "end": "4:…:1", "properties": {…}}`
//! - path: `{"nodes": [node, …], "relationships": [relationship, …]}`

use crate::packstream::Value;
use serde_json::{Map, Value as Json, json};
use tabloxide_core::{Column, ColumnKind, Row};

const NODE: u8 = 0x4E;
const RELATIONSHIP: u8 = 0x52;
const UNBOUND_RELATIONSHIP: u8 = 0x72;
const PATH: u8 = 0x50;
const DATE: u8 = 0x44;
const TIME: u8 = 0x54;
const LOCAL_TIME: u8 = 0x74;
const DATE_TIME: u8 = 0x49;
const DATE_TIME_ZONE_ID: u8 = 0x69;
const LOCAL_DATE_TIME: u8 = 0x64;
const DURATION: u8 = 0x45;
const POINT_2D: u8 = 0x58;
const POINT_3D: u8 = 0x59;

const SECONDS_PER_DAY: i64 = 86_400;
const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// The type of one value, with the names of Cypher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Null,
    Boolean,
    Integer,
    Float,
    String,
    Bytes,
    List,
    Map,
    Node,
    Relationship,
    Path,
    Date,
    ZonedTime,
    LocalTime,
    ZonedDateTime,
    LocalDateTime,
    Duration,
    Point,
    /// A structure that the connector does not know.
    Other,
}

impl Kind {
    #[must_use]
    pub fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Boolean(_) => Self::Boolean,
            Value::Integer(_) => Self::Integer,
            Value::Float(_) => Self::Float,
            Value::String(_) => Self::String,
            Value::Bytes(_) => Self::Bytes,
            Value::List(_) => Self::List,
            Value::Map(_) => Self::Map,
            Value::Struct { tag, .. } => match *tag {
                NODE => Self::Node,
                RELATIONSHIP | UNBOUND_RELATIONSHIP => Self::Relationship,
                PATH => Self::Path,
                DATE => Self::Date,
                TIME => Self::ZonedTime,
                LOCAL_TIME => Self::LocalTime,
                DATE_TIME | DATE_TIME_ZONE_ID => Self::ZonedDateTime,
                LOCAL_DATE_TIME => Self::LocalDateTime,
                DURATION => Self::Duration,
                POINT_2D | POINT_3D => Self::Point,
                _ => Self::Other,
            },
        }
    }

    /// The type name of Cypher, for example `ZONED DATETIME`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Null => "NULL",
            Self::Boolean => "BOOLEAN",
            Self::Integer => "INTEGER",
            Self::Float => "FLOAT",
            Self::String => "STRING",
            Self::Bytes => "BYTES",
            Self::List => "LIST",
            Self::Map => "MAP",
            Self::Node => "NODE",
            Self::Relationship => "RELATIONSHIP",
            Self::Path => "PATH",
            Self::Date => "DATE",
            Self::ZonedTime => "ZONED TIME",
            Self::LocalTime => "LOCAL TIME",
            Self::ZonedDateTime => "ZONED DATETIME",
            Self::LocalDateTime => "LOCAL DATETIME",
            Self::Duration => "DURATION",
            Self::Point => "POINT",
            Self::Other => "ANY",
        }
    }

    fn column_kind(self) -> ColumnKind {
        match self {
            Self::Integer | Self::Float => ColumnKind::Number,
            Self::Boolean => ColumnKind::Boolean,
            Self::Date
            | Self::ZonedTime
            | Self::LocalTime
            | Self::ZonedDateTime
            | Self::LocalDateTime => ColumnKind::Temporal,
            Self::List | Self::Map | Self::Node | Self::Relationship | Self::Path => {
                ColumnKind::Json
            }
            Self::String => ColumnKind::Text,
            Self::Null | Self::Bytes | Self::Duration | Self::Point | Self::Other => {
                ColumnKind::Other
            }
        }
    }
}

/// The columns of a result. A column of Cypher has no fixed type. Thus the type
/// comes from the values of the first rows. A column with more than one type is
/// `ANY`, and a column with integers and floats is `FLOAT`.
#[must_use]
pub fn columns(fields: &[String], first_rows: &[Vec<Value>]) -> Vec<Column> {
    fields
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut kinds = first_rows
                .iter()
                .filter_map(|row| row.get(index))
                .map(Kind::of)
                .filter(|kind| *kind != Kind::Null);
            let kind = match kinds.next() {
                None => Kind::Null,
                Some(first) => kinds
                    .try_fold(first, |found, kind| match (found, kind) {
                        _ if found == kind => Some(found),
                        (Kind::Integer | Kind::Float, Kind::Integer | Kind::Float) => {
                            Some(Kind::Float)
                        }
                        _ => None,
                    })
                    .unwrap_or(Kind::Other),
            };
            Column {
                name: name.clone(),
                type_name: Some(kind.name().to_owned()),
                kind: kind.column_kind(),
            }
        })
        .collect()
}

/// Converts a record to a row of text. NULL is `None`.
#[must_use]
pub fn row(values: &[Value]) -> Row {
    values.iter().map(cell).collect()
}

/// The text of one value in a cell. NULL is `None`.
#[must_use]
pub fn cell(value: &Value) -> Option<String> {
    Some(match value {
        Value::Null => return None,
        Value::Boolean(flag) => flag.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => float_text(*number),
        Value::String(text) => text.clone(),
        Value::Bytes(bytes) => bytes_text(bytes),
        Value::List(_) | Value::Map(_) => to_json(value).to_string(),
        Value::Struct { tag, .. } => match *tag {
            NODE | RELATIONSHIP | UNBOUND_RELATIONSHIP | PATH => to_json(value).to_string(),
            _ => scalar_text(value),
        },
    })
}

/// Writes a float as Cypher does: `1.0`, not `1`.
#[must_use]
pub fn float_text(number: f64) -> String {
    if number.is_nan() {
        "NaN".to_owned()
    } else if number.is_infinite() {
        if number > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_owned()
    } else if number.fract() == 0.0 && number.abs() < 1e16 {
        format!("{number:.1}")
    } else if number.abs() >= 1e16 {
        format!("{number:e}")
    } else {
        number.to_string()
    }
}

fn bytes_text(bytes: &[u8]) -> String {
    let mut text = String::from("0x");
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

fn int(fields: &[Value], index: usize) -> i64 {
    fields.get(index).and_then(Value::as_int).unwrap_or(0)
}

fn number(fields: &[Value], index: usize) -> f64 {
    fields
        .get(index)
        .and_then(Value::as_number)
        .unwrap_or(f64::NAN)
}

/// The year, the month, and the day of a number of days after 1970-01-01. This is
/// the algorithm "civil from days" of Howard Hinnant.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = if month_part < 10 {
        month_part + 3
    } else {
        month_part - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn date_text(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The time of day, with a fraction of a second only if it is not zero.
fn time_text(nanos_of_day: i64) -> String {
    let seconds = nanos_of_day.div_euclid(NANOS_PER_SECOND);
    let nanos = nanos_of_day.rem_euclid(NANOS_PER_SECOND);
    let text = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if nanos == 0 {
        return text;
    }
    let fraction = format!("{nanos:09}");
    format!("{text}.{}", fraction.trim_end_matches('0'))
}

fn offset_text(offset_seconds: i64) -> String {
    if offset_seconds == 0 {
        return "Z".to_owned();
    }
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let minutes = offset_seconds.unsigned_abs() / 60;
    format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The date and the time of a number of seconds after 1970-01-01T00:00:00.
fn date_time_text(seconds: i64, nanos: i64) -> String {
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let second_of_day = seconds.rem_euclid(SECONDS_PER_DAY);
    format!(
        "{}T{}",
        date_text(days),
        time_text((second_of_day * NANOS_PER_SECOND).saturating_add(nanos))
    )
}

fn duration_text(months: i64, days: i64, seconds: i64, nanos: i64) -> String {
    let mut text = String::from("P");
    let (years, months) = (months / 12, months % 12);
    for (amount, unit) in [(years, 'Y'), (months, 'M'), (days, 'D')] {
        if amount != 0 {
            text.push_str(&format!("{amount}{unit}"));
        }
    }
    let total_nanos = i128::from(seconds) * i128::from(NANOS_PER_SECOND) + i128::from(nanos);
    if total_nanos != 0 {
        text.push('T');
        let sign = if total_nanos < 0 { "-" } else { "" };
        let total = total_nanos.abs();
        let whole = total / i128::from(NANOS_PER_SECOND);
        let fraction = total % i128::from(NANOS_PER_SECOND);
        let (hours, minutes, rest) = (whole / 3600, whole / 60 % 60, whole % 60);
        if hours != 0 {
            text.push_str(&format!("{sign}{hours}H"));
        }
        if minutes != 0 {
            text.push_str(&format!("{sign}{minutes}M"));
        }
        if rest != 0 || fraction != 0 {
            let fraction = if fraction == 0 {
                String::new()
            } else {
                format!(".{}", format!("{fraction:09}").trim_end_matches('0'))
            };
            text.push_str(&format!("{sign}{rest}{fraction}S"));
        }
    }
    if text == "P" { "PT0S".to_owned() } else { text }
}

/// The text of a temporal value, a duration, a point, or an unknown structure.
fn scalar_text(value: &Value) -> String {
    let Value::Struct { tag, fields } = value else {
        return cell(value).unwrap_or_default();
    };
    match *tag {
        DATE => date_text(int(fields, 0)),
        TIME => format!(
            "{}{}",
            time_text(int(fields, 0)),
            offset_text(int(fields, 1))
        ),
        LOCAL_TIME => time_text(int(fields, 0)),
        DATE_TIME => {
            let offset = int(fields, 2);
            format!(
                "{}{}",
                date_time_text(int(fields, 0).saturating_add(offset), int(fields, 1)),
                offset_text(offset)
            )
        }
        // The connector has no time zone database. Thus it writes the time in UTC
        // with the name of the zone.
        DATE_TIME_ZONE_ID => format!(
            "{}Z[{}]",
            date_time_text(int(fields, 0), int(fields, 1)),
            fields.get(2).and_then(Value::as_str).unwrap_or("?")
        ),
        LOCAL_DATE_TIME => date_time_text(int(fields, 0), int(fields, 1)),
        DURATION => duration_text(
            int(fields, 0),
            int(fields, 1),
            int(fields, 2),
            int(fields, 3),
        ),
        POINT_2D => format!(
            "point({{srid: {}, x: {}, y: {}}})",
            int(fields, 0),
            float_text(number(fields, 1)),
            float_text(number(fields, 2))
        ),
        POINT_3D => format!(
            "point({{srid: {}, x: {}, y: {}, z: {}}})",
            int(fields, 0),
            float_text(number(fields, 1)),
            float_text(number(fields, 2)),
            float_text(number(fields, 3))
        ),
        other => format!("structure 0x{other:02X}"),
    }
}

/// The element id of a node or a relationship: the text id of Neo4j 5, or else the
/// number id as text.
fn element_id(fields: &[Value], text_index: usize, number_index: usize) -> String {
    fields
        .get(text_index)
        .and_then(Value::as_str)
        .map_or_else(|| int(fields, number_index).to_string(), str::to_owned)
}

fn properties(value: Option<&Value>) -> Json {
    let map = value
        .and_then(Value::as_map)
        .map(|map| {
            map.iter()
                .map(|(key, item)| (key.clone(), to_json(item)))
                .collect::<Map<String, Json>>()
        })
        .unwrap_or_default();
    Json::Object(map)
}

fn node_json(fields: &[Value]) -> Json {
    let labels: Vec<Json> = fields
        .get(1)
        .and_then(Value::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(|label| Json::String(label.to_owned()))
        .collect();
    json!({
        "id": element_id(fields, 3, 0),
        "labels": labels,
        "properties": properties(fields.get(2)),
    })
}

fn relationship_json(fields: &[Value]) -> Json {
    json!({
        "id": element_id(fields, 5, 0),
        "type": fields.get(3).and_then(Value::as_str).unwrap_or_default(),
        "start": element_id(fields, 6, 1),
        "end": element_id(fields, 7, 2),
        "properties": properties(fields.get(4)),
    })
}

/// A path has its nodes, its relationships without ends, and a list of indexes. The
/// indexes are pairs: a relationship (negative if the path goes against its
/// direction, and 1-based) and the next node.
fn path_json(fields: &[Value]) -> Json {
    let structs = |index: usize| -> Vec<&[Value]> {
        fields
            .get(index)
            .and_then(Value::as_list)
            .unwrap_or_default()
            .iter()
            .filter_map(|item| match item {
                Value::Struct { fields, .. } => Some(fields.as_slice()),
                _ => None,
            })
            .collect()
    };
    let nodes = structs(0);
    let unbound = structs(1);
    let indexes: Vec<i64> = fields
        .get(2)
        .and_then(Value::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_int)
        .collect();
    let node_id = |index: usize| nodes.get(index).map(|node| element_id(node, 3, 0));
    let mut relationships = Vec::new();
    let mut previous = 0_usize;
    for pair in indexes.chunks(2) {
        let [relationship, next] = pair else { break };
        let Ok(next) = usize::try_from(*next) else {
            break;
        };
        let position = usize::try_from(relationship.unsigned_abs()).unwrap_or(0);
        let Some(fields) = position.checked_sub(1).and_then(|index| unbound.get(index)) else {
            break;
        };
        let (start, end) = if *relationship > 0 {
            (previous, next)
        } else {
            (next, previous)
        };
        relationships.push(json!({
            "id": element_id(fields, 3, 0),
            "type": fields.get(1).and_then(Value::as_str).unwrap_or_default(),
            "start": node_id(start),
            "end": node_id(end),
            "properties": properties(fields.get(2)),
        }));
        previous = next;
    }
    json!({
        "nodes": nodes.iter().map(|node| node_json(node)).collect::<Vec<_>>(),
        "relationships": relationships,
    })
}

/// Converts a value to JSON. A temporal value, a duration, and a point become text.
#[must_use]
pub fn to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Boolean(flag) => Json::Bool(*flag),
        Value::Integer(number) => Json::from(*number),
        Value::Float(number) => serde_json::Number::from_f64(*number)
            .map_or_else(|| Json::String(float_text(*number)), Json::Number),
        Value::String(text) => Json::String(text.clone()),
        Value::Bytes(bytes) => Json::String(bytes_text(bytes)),
        Value::List(items) => Json::Array(items.iter().map(to_json).collect()),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), to_json(item)))
                .collect(),
        ),
        Value::Struct { tag, fields } => match *tag {
            NODE => node_json(fields),
            RELATIONSHIP => relationship_json(fields),
            UNBOUND_RELATIONSHIP => json!({
                "id": element_id(fields, 3, 0),
                "type": fields.get(1).and_then(Value::as_str).unwrap_or_default(),
                "properties": properties(fields.get(2)),
            }),
            PATH => path_json(fields),
            _ => Json::String(scalar_text(value)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packstream::map;

    fn structure(tag: u8, fields: Vec<Value>) -> Value {
        Value::Struct { tag, fields }
    }

    fn ann() -> Value {
        structure(
            NODE,
            vec![
                Value::Integer(0),
                Value::List(vec![Value::from("Person")]),
                map([("name", Value::from("Ann")), ("born", Value::Integer(1964))]),
                Value::from("4:db:0"),
            ],
        )
    }

    fn matrix() -> Value {
        structure(
            NODE,
            vec![
                Value::Integer(1),
                Value::List(vec![Value::from("Movie")]),
                map([("title", Value::from("The Matrix"))]),
                Value::from("4:db:1"),
            ],
        )
    }

    fn json_of(value: &Value) -> Json {
        serde_json::from_str(&cell(value).unwrap()).unwrap()
    }

    #[test]
    fn a_node_is_json_with_its_id_labels_and_properties() {
        assert_eq!(
            json_of(&ann()),
            json!({"id": "4:db:0", "labels": ["Person"], "properties": {"born": 1964, "name": "Ann"}})
        );
    }

    #[test]
    fn a_relationship_has_its_type_and_its_ends() {
        let acted_in = structure(
            RELATIONSHIP,
            vec![
                Value::Integer(0),
                Value::Integer(0),
                Value::Integer(1),
                Value::from("ACTED_IN"),
                map([("roles", Value::List(vec![Value::from("Neo")]))]),
                Value::from("5:db:0"),
                Value::from("4:db:0"),
                Value::from("4:db:1"),
            ],
        );

        assert_eq!(
            json_of(&acted_in),
            json!({"id": "5:db:0", "type": "ACTED_IN", "start": "4:db:0", "end": "4:db:1", "properties": {"roles": ["Neo"]}})
        );
    }

    #[test]
    fn a_path_gives_each_relationship_its_ends_in_the_direction_of_the_relationship() {
        let unbound = |id: &str| {
            structure(
                UNBOUND_RELATIONSHIP,
                vec![
                    Value::Integer(0),
                    Value::from("ACTED_IN"),
                    map([]),
                    Value::from(id),
                ],
            )
        };
        // (Ann)-[:ACTED_IN]->(Matrix)<-[:ACTED_IN]-(Ann again, as node 0)
        let path = structure(
            PATH,
            vec![
                Value::List(vec![ann(), matrix()]),
                Value::List(vec![unbound("5:db:0"), unbound("5:db:1")]),
                Value::List(vec![1, 1, -2, 0].into_iter().map(Value::Integer).collect()),
            ],
        );

        let json = json_of(&path);

        assert_eq!(json["nodes"].as_array().unwrap().len(), 2);
        let relationships = json["relationships"].as_array().unwrap();
        assert_eq!(relationships[0]["start"], "4:db:0");
        assert_eq!(relationships[0]["end"], "4:db:1");
        assert_eq!(relationships[1]["id"], "5:db:1");
        assert_eq!(
            relationships[1]["start"], "4:db:0",
            "the path goes against it"
        );
        assert_eq!(relationships[1]["end"], "4:db:1");
    }

    #[test]
    fn a_path_with_wrong_indexes_stops_without_a_panic() {
        let path = structure(
            PATH,
            vec![
                Value::List(vec![ann()]),
                Value::List(vec![]),
                Value::List(vec![Value::Integer(5), Value::Integer(9)]),
            ],
        );

        assert_eq!(json_of(&path)["relationships"], json!([]));
    }

    #[test]
    fn temporal_values_have_the_text_of_cypher() {
        let cases = [
            (structure(DATE, vec![Value::Integer(19_724)]), "2024-01-02"),
            (structure(DATE, vec![Value::Integer(-1)]), "1969-12-31"),
            (
                structure(
                    DATE_TIME,
                    vec![
                        Value::Integer(1_704_161_045),
                        Value::Integer(123_000_000),
                        Value::Integer(3600),
                    ],
                ),
                "2024-01-02T03:04:05.123+01:00",
            ),
            (
                structure(
                    DATE_TIME,
                    vec![Value::Integer(0), Value::Integer(0), Value::Integer(0)],
                ),
                "1970-01-01T00:00:00Z",
            ),
            (
                structure(
                    DATE_TIME_ZONE_ID,
                    vec![
                        Value::Integer(1_704_157_445),
                        Value::Integer(0),
                        Value::from("Europe/Berlin"),
                    ],
                ),
                "2024-01-02T01:04:05Z[Europe/Berlin]",
            ),
            (
                structure(
                    LOCAL_DATE_TIME,
                    vec![Value::Integer(1_704_164_645), Value::Integer(5)],
                ),
                "2024-01-02T03:04:05.000000005",
            ),
            (
                structure(LOCAL_TIME, vec![Value::Integer(3_723_000_000_000)]),
                "01:02:03",
            ),
            (
                structure(
                    TIME,
                    vec![Value::Integer(3_723_500_000_000), Value::Integer(-19_800)],
                ),
                "01:02:03.5-05:30",
            ),
        ];
        for (value, text) in cases {
            assert_eq!(cell(&value).as_deref(), Some(text), "{value:?}");
        }
    }

    #[test]
    fn durations_and_points_have_the_text_of_cypher() {
        let duration = |months, days, seconds, nanos| {
            structure(
                DURATION,
                vec![
                    Value::Integer(months),
                    Value::Integer(days),
                    Value::Integer(seconds),
                    Value::Integer(nanos),
                ],
            )
        };

        assert_eq!(
            cell(&duration(14, 2, 10_800, 0)).as_deref(),
            Some("P1Y2M2DT3H")
        );
        assert_eq!(
            cell(&duration(0, 0, 90, 500_000_000)).as_deref(),
            Some("PT1M30.5S")
        );
        assert_eq!(cell(&duration(0, 0, 0, 0)).as_deref(), Some("PT0S"));
        assert_eq!(cell(&duration(0, 0, -3600, 0)).as_deref(), Some("PT-1H"));
        assert_eq!(
            cell(&structure(
                POINT_2D,
                vec![Value::Integer(7203), Value::Float(1.5), Value::Float(2.0)]
            ))
            .as_deref(),
            Some("point({srid: 7203, x: 1.5, y: 2.0})")
        );
    }

    #[test]
    fn scalars_have_the_text_of_cypher_and_null_is_none() {
        assert_eq!(cell(&Value::Null), None);
        assert_eq!(cell(&Value::Float(1.0)).as_deref(), Some("1.0"));
        assert_eq!(cell(&Value::Float(0.1)).as_deref(), Some("0.1"));
        assert_eq!(cell(&Value::Float(f64::NAN)).as_deref(), Some("NaN"));
        assert_eq!(cell(&Value::Float(1e20)).as_deref(), Some("1e20"));
        assert_eq!(cell(&Value::Bytes(vec![1, 255])).as_deref(), Some("0x01ff"));
        assert_eq!(cell(&Value::from("")).as_deref(), Some(""));
        assert_eq!(
            cell(&Value::List(vec![
                Value::Integer(1),
                Value::Null,
                Value::from("a")
            ]))
            .as_deref(),
            Some("[1,null,\"a\"]")
        );
    }

    #[test]
    fn the_type_of_a_column_comes_from_the_first_rows() {
        let fields: Vec<String> = ["n", "x", "mixed", "empty", "name"]
            .map(str::to_owned)
            .to_vec();
        let rows = vec![
            vec![
                ann(),
                Value::Integer(1),
                Value::Integer(1),
                Value::Null,
                Value::from("a"),
            ],
            vec![
                Value::Null,
                Value::Float(1.5),
                Value::from("b"),
                Value::Null,
                Value::from("b"),
            ],
        ];

        let columns = columns(&fields, &rows);

        let summary: Vec<(&str, ColumnKind)> = columns
            .iter()
            .map(|column| (column.type_name.as_deref().unwrap(), column.kind))
            .collect();
        assert_eq!(
            summary,
            [
                ("NODE", ColumnKind::Json),
                ("FLOAT", ColumnKind::Number),
                ("ANY", ColumnKind::Other),
                ("NULL", ColumnKind::Other),
                ("STRING", ColumnKind::Text),
            ]
        );
    }

    #[test]
    fn values_at_the_ends_of_the_integers_give_text_and_no_panic() {
        for value in [
            structure(DATE, vec![Value::Integer(i64::MAX)]),
            structure(DATE, vec![Value::Integer(i64::MIN)]),
            structure(
                DATE_TIME,
                vec![
                    Value::Integer(i64::MAX),
                    Value::Integer(0),
                    Value::Integer(i64::MIN),
                ],
            ),
            structure(
                TIME,
                vec![Value::Integer(i64::MIN), Value::Integer(i64::MIN)],
            ),
            structure(
                LOCAL_DATE_TIME,
                vec![Value::Integer(i64::MIN), Value::Integer(i64::MAX)],
            ),
            structure(
                DURATION,
                vec![
                    Value::Integer(i64::MIN),
                    Value::Integer(i64::MIN),
                    Value::Integer(i64::MIN),
                    Value::Integer(i64::MIN),
                ],
            ),
        ] {
            assert!(cell(&value).is_some());
        }
    }

    #[test]
    fn civil_dates_are_correct_across_leap_years_and_centuries() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(-25_567), (1900, 1, 1));
        assert_eq!(civil_from_days(2_932_896), (9999, 12, 31));
    }
}
