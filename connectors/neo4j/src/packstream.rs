//! PackStream, the binary value format of the Bolt protocol.
//!
//! The format has null, booleans, integers, floats, bytes, strings, lists, maps, and
//! structures. A structure has a tag and fields, for example a node.

use std::collections::BTreeMap;

/// One PackStream value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Integer(i64),
    Float(f64),
    Bytes(Vec<u8>),
    String(String),
    List(Vec<Value>),
    /// The keys are in sequence, so that the text of a map is always the same.
    Map(BTreeMap<String, Value>),
    Struct {
        tag: u8,
        fields: Vec<Value>,
    },
}

impl Value {
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Integer(number) => Some(*number),
            _ => None,
        }
    }

    /// The value as a number. An integer becomes a float.
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            #[allow(clippy::cast_precision_loss)]
            Self::Integer(number) => Some(*number as f64),
            Self::Float(number) => Some(*number),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_map(&self) -> Option<&BTreeMap<String, Value>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    /// The value of `key` in a map.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_map()?.get(key)
    }
}

/// Makes a map from pairs. For the requests of the connector.
#[must_use]
pub fn map<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::String(text.to_owned())
    }
}

impl From<i64> for Value {
    fn from(number: i64) -> Self {
        Self::Integer(number)
    }
}

// ---------- Encode ----------

/// Writes the marker and the size of a string, a list, a map, or bytes. `tiny` is
/// the marker of a size below 16 in the marker byte itself. Bytes have no such form.
/// The three `markers` are for an 8-bit, a 16-bit, and a 32-bit size.
fn size_marker(out: &mut Vec<u8>, size: usize, tiny: Option<u8>, markers: [u8; 3]) {
    match (tiny, u8::try_from(size)) {
        (Some(tiny), Ok(small)) if small < 16 => out.push(tiny | small),
        (_, Ok(small)) => out.extend_from_slice(&[markers[0], small]),
        _ => match u16::try_from(size) {
            Ok(medium) => {
                out.push(markers[1]);
                out.extend_from_slice(&medium.to_be_bytes());
            }
            Err(_) => {
                out.push(markers[2]);
                let large = u32::try_from(size).unwrap_or(u32::MAX);
                out.extend_from_slice(&large.to_be_bytes());
            }
        },
    }
}

fn encode_integer(out: &mut Vec<u8>, number: i64) {
    if (-16..128).contains(&number) {
        // A tiny integer is the byte itself.
        out.push(number.to_be_bytes()[7]);
    } else if let Ok(small) = i8::try_from(number) {
        out.push(0xC8);
        out.extend_from_slice(&small.to_be_bytes());
    } else if let Ok(small) = i16::try_from(number) {
        out.push(0xC9);
        out.extend_from_slice(&small.to_be_bytes());
    } else if let Ok(small) = i32::try_from(number) {
        out.push(0xCA);
        out.extend_from_slice(&small.to_be_bytes());
    } else {
        out.push(0xCB);
        out.extend_from_slice(&number.to_be_bytes());
    }
}

/// Writes `value` in PackStream to `out`.
pub fn encode(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.push(0xC0),
        Value::Boolean(false) => out.push(0xC2),
        Value::Boolean(true) => out.push(0xC3),
        Value::Integer(number) => encode_integer(out, *number),
        Value::Float(number) => {
            out.push(0xC1);
            out.extend_from_slice(&number.to_be_bytes());
        }
        Value::Bytes(bytes) => {
            size_marker(out, bytes.len(), None, [0xCC, 0xCD, 0xCE]);
            out.extend_from_slice(bytes);
        }
        Value::String(text) => {
            size_marker(out, text.len(), Some(0x80), [0xD0, 0xD1, 0xD2]);
            out.extend_from_slice(text.as_bytes());
        }
        Value::List(items) => {
            size_marker(out, items.len(), Some(0x90), [0xD4, 0xD5, 0xD6]);
            for item in items {
                encode(out, item);
            }
        }
        Value::Map(map) => {
            size_marker(out, map.len(), Some(0xA0), [0xD8, 0xD9, 0xDA]);
            for (key, item) in map {
                encode(out, &Value::String(key.clone()));
                encode(out, item);
            }
        }
        Value::Struct { tag, fields } => {
            // A structure has a maximum of 15 fields.
            let count = u8::try_from(fields.len().min(15)).unwrap_or(15);
            out.push(0xB0 | count);
            out.push(*tag);
            for field in fields.iter().take(15) {
                encode(out, field);
            }
        }
    }
}

// ---------- Decode ----------

/// A message that the decoder cannot read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("The server sent data that is not valid PackStream: {0}")]
pub struct DecodeError(pub String);

/// The deepest nesting of lists, maps, and structures that the decoder reads. It
/// protects the connector from a message that is too deep.
const MAX_DEPTH: usize = 128;

/// The largest number of values in one message. A value in memory is larger than
/// its bytes, thus a message of small values needs this limit too.
const MAX_VALUES: usize = 4_000_000;

struct Decoder<'a> {
    bytes: &'a [u8],
    position: usize,
    values: usize,
}

impl Decoder<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8], DecodeError> {
        let end = self
            .position
            .checked_add(count)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| DecodeError("the message ends in a value".to_owned()))?;
        let part = &self.bytes[self.position..end];
        self.position = end;
        Ok(part)
    }

    fn byte(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn size(&mut self, width: usize) -> Result<usize, DecodeError> {
        let part = self.take(width)?;
        Ok(part
            .iter()
            .fold(0_usize, |size, byte| (size << 8) | usize::from(*byte)))
    }

    fn integer(&mut self, width: usize) -> Result<i64, DecodeError> {
        let part = self.take(width)?;
        let mut bytes = [if part[0] & 0x80 == 0 { 0 } else { 0xFF }; 8];
        bytes[8 - width..].copy_from_slice(part);
        Ok(i64::from_be_bytes(bytes))
    }

    fn string(&mut self, size: usize) -> Result<String, DecodeError> {
        let part = self.take(size)?;
        String::from_utf8(part.to_vec())
            .map_err(|_| DecodeError("a string is not valid UTF-8".to_owned()))
    }

    /// A count that is not larger than the rest of the message. Each item needs at
    /// least one byte, thus a larger count is not valid.
    fn checked_count(&self, count: usize) -> Result<usize, DecodeError> {
        if count > self.bytes.len() - self.position {
            return Err(DecodeError(
                "a list or a map is longer than the message".to_owned(),
            ));
        }
        Ok(count)
    }

    fn list(&mut self, count: usize, depth: usize) -> Result<Value, DecodeError> {
        let count = self.checked_count(count)?;
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(self.value(depth + 1)?);
        }
        Ok(Value::List(items))
    }

    fn map(&mut self, count: usize, depth: usize) -> Result<Value, DecodeError> {
        let count = self.checked_count(count)?;
        let mut map = BTreeMap::new();
        for _ in 0..count {
            let Value::String(key) = self.value(depth + 1)? else {
                return Err(DecodeError("a map key is not a string".to_owned()));
            };
            let item = self.value(depth + 1)?;
            map.insert(key, item);
        }
        Ok(Value::Map(map))
    }

    fn value(&mut self, depth: usize) -> Result<Value, DecodeError> {
        if depth > MAX_DEPTH {
            return Err(DecodeError("the values are nested too deep".to_owned()));
        }
        self.values += 1;
        if self.values > MAX_VALUES {
            return Err(DecodeError("the message has too many values".to_owned()));
        }
        let marker = self.byte()?;
        let low = usize::from(marker & 0x0F);
        Ok(match marker {
            0x00..=0x7F => Value::Integer(i64::from(marker)),
            0xF0..=0xFF => Value::Integer(i64::from(marker) - 0x100),
            0x80..=0x8F => Value::String(self.string(low)?),
            0x90..=0x9F => self.list(low, depth)?,
            0xA0..=0xAF => self.map(low, depth)?,
            0xB0..=0xBF => {
                let tag = self.byte()?;
                let mut fields = Vec::with_capacity(low);
                for _ in 0..low {
                    fields.push(self.value(depth + 1)?);
                }
                Value::Struct { tag, fields }
            }
            0xC0 => Value::Null,
            0xC1 => {
                let mut bytes = [0_u8; 8];
                bytes.copy_from_slice(self.take(8)?);
                Value::Float(f64::from_be_bytes(bytes))
            }
            0xC2 => Value::Boolean(false),
            0xC3 => Value::Boolean(true),
            0xC8 => Value::Integer(self.integer(1)?),
            0xC9 => Value::Integer(self.integer(2)?),
            0xCA => Value::Integer(self.integer(4)?),
            0xCB => Value::Integer(self.integer(8)?),
            0xCC..=0xCE => {
                let size = self.size(1 << (marker - 0xCC))?;
                Value::Bytes(self.take(size)?.to_vec())
            }
            0xD0..=0xD2 => {
                let size = self.size(1 << (marker - 0xD0))?;
                Value::String(self.string(size)?)
            }
            0xD4..=0xD6 => {
                let count = self.size(1 << (marker - 0xD4))?;
                self.list(count, depth)?
            }
            0xD8..=0xDA => {
                let count = self.size(1 << (marker - 0xD8))?;
                self.map(count, depth)?
            }
            other => {
                return Err(DecodeError(format!(
                    "the marker 0x{other:02X} is not known"
                )));
            }
        })
    }
}

/// Reads one value from `bytes`. The value must use all bytes.
///
/// # Errors
///
/// Returns an error if the bytes are not one valid value.
pub fn decode(bytes: &[u8]) -> Result<Value, DecodeError> {
    let mut decoder = Decoder {
        bytes,
        position: 0,
        values: 0,
    };
    let value = decoder.value(0)?;
    if decoder.position != bytes.len() {
        return Err(DecodeError(
            "the message has bytes after its value".to_owned(),
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(value: &Value) -> Value {
        let mut bytes = Vec::new();
        encode(&mut bytes, value);
        decode(&bytes).unwrap()
    }

    #[test]
    fn integers_use_the_smallest_form_and_keep_their_value() {
        let cases: [(i64, &[u8]); 8] = [
            (1, &[0x01]),
            (-16, &[0xF0]),
            (127, &[0x7F]),
            (-17, &[0xC8, 0xEF]),
            (128, &[0xC9, 0x00, 0x80]),
            (-129, &[0xC9, 0xFF, 0x7F]),
            (40_000, &[0xCA, 0x00, 0x00, 0x9C, 0x40]),
            (i64::MIN, &[0xCB, 0x80, 0, 0, 0, 0, 0, 0, 0]),
        ];
        for (number, expected) in cases {
            let mut bytes = Vec::new();
            encode(&mut bytes, &Value::Integer(number));
            assert_eq!(bytes, expected, "{number}");
            assert_eq!(decode(&bytes).unwrap(), Value::Integer(number));
        }
    }

    #[test]
    fn each_kind_of_value_reads_back_without_a_change() {
        let long_text = "x".repeat(70_000);
        let values = [
            Value::Null,
            Value::Boolean(true),
            Value::Boolean(false),
            Value::Float(-1.5),
            Value::Bytes(vec![1, 2, 255]),
            Value::from("Ann"),
            Value::from("a text with more than fifteen bytes"),
            Value::String(long_text),
            Value::List((0..20).map(Value::Integer).collect()),
            map([("name", Value::from("Ann")), ("born", Value::Integer(1964))]),
            Value::Struct {
                tag: 0x4E,
                fields: vec![Value::Integer(1), Value::List(vec![]), map([])],
            },
        ];
        for value in values {
            assert_eq!(round_trip(&value), value);
        }
    }

    #[test]
    fn a_message_of_the_server_reads_as_a_structure() {
        // SUCCESS {"server": "Neo4j/5.26.0"}
        let mut bytes = vec![0xB1, 0x70, 0xA1, 0x86];
        bytes.extend_from_slice(b"server");
        bytes.push(0x8C);
        bytes.extend_from_slice(b"Neo4j/5.26.0");

        let value = decode(&bytes).unwrap();

        let Value::Struct { tag, fields } = value else {
            panic!("not a structure")
        };
        assert_eq!(tag, 0x70);
        assert_eq!(
            fields[0].get("server").and_then(Value::as_str),
            Some("Neo4j/5.26.0")
        );
    }

    #[test]
    fn data_that_is_not_valid_gives_an_error_and_not_a_panic() {
        let cases: [&[u8]; 8] = [
            &[],
            &[0x85, b'a'],
            &[0xD2, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0xD6, 0x7F, 0xFF, 0xFF, 0xFF],
            &[0xA1, 0x01, 0x01],
            &[0x81, 0xFF],
            &[0xC7],
            &[0x01, 0x02],
        ];
        for bytes in cases {
            assert!(decode(bytes).is_err(), "{bytes:?}");
        }
    }

    #[test]
    fn a_message_with_too_many_values_is_refused() {
        // A list of small integers: each integer is one byte.
        let count = MAX_VALUES + 1;
        let mut bytes = vec![0xD6];
        bytes.extend_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        bytes.resize(bytes.len() + count, 0x01);

        assert!(decode(&bytes).unwrap_err().0.contains("too many values"));
    }

    #[test]
    fn a_value_that_is_nested_too_deep_is_refused() {
        let bytes = vec![0x91; MAX_DEPTH + 2];

        assert!(decode(&bytes).unwrap_err().0.contains("too deep"));
    }
}
