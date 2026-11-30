//! The columns and the values of a MySQL result. The text protocol sends each value
//! as text. Only binary values need a different form.

use mysql_async::consts::{ColumnFlags, ColumnType};
use mysql_async::{Column as MysqlColumn, Value};
use tabloxide_core::{Column, ColumnKind, Row};

/// The character set number of binary data.
const BINARY_CHARSET: u16 = 63;

/// How the connector writes the values of one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Text,
    /// Bytes without a character set, as `0x` and hexadecimal digits.
    Hex,
    /// A `BIT` value, as `b'101'`.
    Bits,
}

/// One column of a result, with the form of its values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultColumn {
    pub column: Column,
    pub form: Form,
}

fn is_string_type(kind: ColumnType) -> bool {
    use ColumnType::*;
    matches!(
        kind,
        MYSQL_TYPE_STRING
            | MYSQL_TYPE_VAR_STRING
            | MYSQL_TYPE_VARCHAR
            | MYSQL_TYPE_TINY_BLOB
            | MYSQL_TYPE_MEDIUM_BLOB
            | MYSQL_TYPE_LONG_BLOB
            | MYSQL_TYPE_BLOB
    )
}

/// The type name of a result column, as `information_schema` names it.
fn type_name(kind: ColumnType, flags: ColumnFlags, is_binary: bool, length: u32) -> String {
    use ColumnType::*;
    let base = match kind {
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => "decimal",
        MYSQL_TYPE_TINY if length == 1 => "tinyint(1)",
        MYSQL_TYPE_TINY => "tinyint",
        MYSQL_TYPE_SHORT => "smallint",
        MYSQL_TYPE_INT24 => "mediumint",
        MYSQL_TYPE_LONG => "int",
        MYSQL_TYPE_LONGLONG => "bigint",
        MYSQL_TYPE_FLOAT => "float",
        MYSQL_TYPE_DOUBLE => "double",
        MYSQL_TYPE_NULL => "null",
        MYSQL_TYPE_TIMESTAMP | MYSQL_TYPE_TIMESTAMP2 => "timestamp",
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => "date",
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => "time",
        MYSQL_TYPE_DATETIME | MYSQL_TYPE_DATETIME2 => "datetime",
        MYSQL_TYPE_YEAR => "year",
        MYSQL_TYPE_BIT => "bit",
        MYSQL_TYPE_JSON => "json",
        MYSQL_TYPE_ENUM => "enum",
        MYSQL_TYPE_SET => "set",
        MYSQL_TYPE_GEOMETRY => "geometry",
        MYSQL_TYPE_VECTOR => "vector",
        MYSQL_TYPE_STRING if flags.contains(ColumnFlags::ENUM_FLAG) => "enum",
        MYSQL_TYPE_STRING if flags.contains(ColumnFlags::SET_FLAG) => "set",
        MYSQL_TYPE_STRING if is_binary => "binary",
        MYSQL_TYPE_STRING => "char",
        MYSQL_TYPE_VAR_STRING | MYSQL_TYPE_VARCHAR if is_binary => "varbinary",
        MYSQL_TYPE_VAR_STRING | MYSQL_TYPE_VARCHAR => "varchar",
        MYSQL_TYPE_TINY_BLOB | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB | MYSQL_TYPE_BLOB
            if is_binary =>
        {
            "blob"
        }
        MYSQL_TYPE_TINY_BLOB | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB | MYSQL_TYPE_BLOB => {
            "text"
        }
        _ => "unknown",
    };
    let is_number = kind_of(kind, flags, length) == ColumnKind::Number;
    if is_number && flags.contains(ColumnFlags::UNSIGNED_FLAG) {
        format!("{base} unsigned")
    } else {
        base.to_owned()
    }
}

fn kind_of(kind: ColumnType, flags: ColumnFlags, length: u32) -> ColumnKind {
    use ColumnType::*;
    match kind {
        MYSQL_TYPE_TINY if length == 1 && !flags.contains(ColumnFlags::UNSIGNED_FLAG) => {
            ColumnKind::Boolean
        }
        MYSQL_TYPE_DECIMAL
        | MYSQL_TYPE_NEWDECIMAL
        | MYSQL_TYPE_TINY
        | MYSQL_TYPE_SHORT
        | MYSQL_TYPE_INT24
        | MYSQL_TYPE_LONG
        | MYSQL_TYPE_LONGLONG
        | MYSQL_TYPE_FLOAT
        | MYSQL_TYPE_DOUBLE
        | MYSQL_TYPE_YEAR => ColumnKind::Number,
        MYSQL_TYPE_TIMESTAMP
        | MYSQL_TYPE_TIMESTAMP2
        | MYSQL_TYPE_DATE
        | MYSQL_TYPE_NEWDATE
        | MYSQL_TYPE_TIME
        | MYSQL_TYPE_TIME2
        | MYSQL_TYPE_DATETIME
        | MYSQL_TYPE_DATETIME2 => ColumnKind::Temporal,
        MYSQL_TYPE_JSON => ColumnKind::Json,
        kind if is_string_type(kind) => ColumnKind::Text,
        MYSQL_TYPE_ENUM | MYSQL_TYPE_SET => ColumnKind::Text,
        _ => ColumnKind::Other,
    }
}

/// The column of a result, with the form of its values.
#[must_use]
pub fn result_column(column: &MysqlColumn) -> ResultColumn {
    let kind = column.column_type();
    let flags = column.flags();
    let length = column.column_length();
    let is_binary = column.character_set() == BINARY_CHARSET
        && (is_string_type(kind) || kind == ColumnType::MYSQL_TYPE_GEOMETRY);
    let form = match kind {
        ColumnType::MYSQL_TYPE_BIT => Form::Bits,
        _ if is_binary => Form::Hex,
        _ => Form::Text,
    };
    let column_kind = if is_binary {
        ColumnKind::Other
    } else {
        kind_of(kind, flags, length)
    };
    ResultColumn {
        column: Column {
            name: column.name_str().into_owned(),
            type_name: Some(type_name(kind, flags, is_binary, length)),
            kind: column_kind,
        },
        form,
    }
}

/// Writes bytes as `0x` and hexadecimal digits.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(2 + bytes.len() * 2);
    text.push_str("0x");
    for byte in bytes {
        text.push_str(&format!("{byte:02X}"));
    }
    text
}

/// Writes the bytes of a `BIT` value as `b'101'`, without the zeros at the start.
fn bits(bytes: &[u8]) -> String {
    let all: String = bytes.iter().map(|byte| format!("{byte:08b}")).collect();
    let digits = all.trim_start_matches('0');
    format!("b'{}'", if digits.is_empty() { "0" } else { digits })
}

/// The text of one value. `None` is NULL.
#[must_use]
pub fn cell_text(value: Value, form: Form) -> Option<String> {
    match value {
        Value::NULL => None,
        Value::Bytes(bytes) => Some(match form {
            Form::Text => String::from_utf8(bytes)
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
            Form::Hex => hex(&bytes),
            Form::Bits => bits(&bytes),
        }),
        // The binary protocol of the catalog and of the commit.
        other => Some(binary_text(&other)),
    }
}

/// The text of a value of the binary protocol, which the catalog queries and the
/// commit use.
fn binary_text(value: &Value) -> String {
    match value {
        Value::NULL => String::new(),
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Value::Int(number) => number.to_string(),
        Value::UInt(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Double(number) => number.to_string(),
        Value::Date(year, month, day, hour, minute, second, micros) => {
            let mut text = format!("{year:04}-{month:02}-{day:02}");
            if (*hour, *minute, *second, *micros) != (0, 0, 0, 0) {
                text.push_str(&format!(" {hour:02}:{minute:02}:{second:02}"));
                if *micros > 0 {
                    text.push_str(&format!(".{micros:06}"));
                }
            }
            text
        }
        Value::Time(negative, days, hours, minutes, seconds, micros) => {
            let total_hours = u64::from(*days) * 24 + u64::from(*hours);
            let sign = if *negative { "-" } else { "" };
            let mut text = format!("{sign}{total_hours:02}:{minutes:02}:{seconds:02}");
            if *micros > 0 {
                text.push_str(&format!(".{micros:06}"));
            }
            text
        }
    }
}

/// The row of the text protocol in the forms of its columns.
#[must_use]
pub fn row_text(row: mysql_async::Row, columns: &[ResultColumn]) -> Row {
    row.unwrap()
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let form = columns.get(index).map_or(Form::Text, |column| column.form);
            cell_text(value, form)
        })
        .collect()
}

/// The row of the binary protocol as text, for the catalog queries.
#[must_use]
pub fn plain_row(row: mysql_async::Row) -> Row {
    row.unwrap()
        .into_iter()
        .map(|value| match value {
            Value::NULL => None,
            other => Some(binary_text(&other)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_values_are_hexadecimal_and_bits_are_binary() {
        assert_eq!(
            cell_text(Value::Bytes(vec![0xDE, 0xAD, 0x00]), Form::Hex).as_deref(),
            Some("0xDEAD00")
        );
        assert_eq!(
            cell_text(Value::Bytes(vec![5]), Form::Bits).as_deref(),
            Some("b'101'")
        );
        assert_eq!(
            cell_text(Value::Bytes(vec![0, 0]), Form::Bits).as_deref(),
            Some("b'0'")
        );
        assert_eq!(cell_text(Value::NULL, Form::Text), None);
        assert_eq!(
            cell_text(Value::Bytes("héllo".as_bytes().to_vec()), Form::Text).as_deref(),
            Some("héllo")
        );
    }

    #[test]
    fn binary_protocol_values_are_text() {
        assert_eq!(binary_text(&Value::Int(-4)), "-4");
        assert_eq!(
            binary_text(&Value::Date(2024, 1, 2, 3, 4, 5, 0)),
            "2024-01-02 03:04:05"
        );
        assert_eq!(
            binary_text(&Value::Date(2024, 1, 2, 0, 0, 0, 0)),
            "2024-01-02"
        );
        assert_eq!(
            binary_text(&Value::Time(true, 1, 2, 3, 4, 500)),
            "-26:03:04.000500"
        );
    }

    #[test]
    fn type_names_and_kinds_follow_the_column_type() {
        use ColumnType::*;
        let none = ColumnFlags::empty();
        assert_eq!(
            type_name(MYSQL_TYPE_LONG, ColumnFlags::UNSIGNED_FLAG, false, 10),
            "int unsigned"
        );
        assert_eq!(type_name(MYSQL_TYPE_VAR_STRING, none, true, 4), "varbinary");
        assert_eq!(type_name(MYSQL_TYPE_BLOB, none, false, 100), "text");
        assert_eq!(
            type_name(MYSQL_TYPE_STRING, ColumnFlags::ENUM_FLAG, false, 4),
            "enum"
        );
        assert_eq!(kind_of(MYSQL_TYPE_TINY, none, 1), ColumnKind::Boolean);
        assert_eq!(kind_of(MYSQL_TYPE_TINY, none, 4), ColumnKind::Number);
        assert_eq!(kind_of(MYSQL_TYPE_DATETIME, none, 19), ColumnKind::Temporal);
        assert_eq!(kind_of(MYSQL_TYPE_JSON, none, 0), ColumnKind::Json);
    }
}
