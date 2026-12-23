//! JSON exactly as Foundation's `JSONEncoder` and `JSONDecoder` on macOS write and read it.

use std::fmt;

use serde::de::{DeserializeOwned, Error as _, Visitor};
use serde::{Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Format {
    /// `.prettyPrinted`: two-space indent and `"key" : value`.
    pub pretty: bool,
    /// `.sortedKeys`: keys in Unicode code point order.
    pub sorted_keys: bool,
}

impl Format {
    pub const COMPACT: Format = Format { pretty: false, sorted_keys: false };
    pub const PRETTY_SORTED: Format = Format { pretty: true, sorted_keys: true };
}

pub fn encode<T: Serialize + ?Sized>(value: &T, format: Format) -> Result<Vec<u8>, serde_json::Error> {
    Ok(encode_value(&serde_json::to_value(value)?, format))
}

/// [`encode`] for a value that is already JSON, which cannot fail.
pub fn encode_value(value: &Value, format: Format) -> Vec<u8> {
    let mut out = String::new();
    write_value(&mut out, value, format, 0);
    out.into_bytes()
}

/// A failure `JSONDecoder` reports as a `DecodingError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodingError {
    /// `dataCorrupted` or `typeMismatch`.
    Corrupt,
    /// `keyNotFound` or `valueNotFound`.
    Missing,
}

impl fmt::Display for DecodingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Corrupt => "The data couldn’t be read because it isn’t in the correct format.",
            Self::Missing => "The data couldn’t be read because it is missing.",
        })
    }
}

impl std::error::Error for DecodingError {}

pub fn decode<T: DeserializeOwned>(data: &[u8]) -> Result<T, DecodingError> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    serde_json::from_slice(data).map_err(|error| {
        let message = error.to_string();
        if error.is_data() && (message.starts_with("missing field") || message.starts_with("invalid type: null")) {
            DecodingError::Missing
        } else {
            DecodingError::Corrupt
        }
    })
}

fn write_value(out: &mut String, value: &Value, format: Format, depth: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(int), _, _) => out.push_str(&int.to_string()),
            (None, Some(uint), _) => out.push_str(&uint.to_string()),
            (None, None, Some(double)) => out.push_str(&swift_double(double)),
            (None, None, None) => out.push_str("null"),
        },
        Value::String(text) => write_string(out, text),
        Value::Array(items) => {
            let items: Vec<&Value> = items.iter().collect();
            write_container(out, '[', ']', &items, None, format, depth);
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            if format.sorted_keys {
                entries.sort_by(|a, b| a.0.cmp(b.0));
            }
            let keys: Vec<&String> = entries.iter().map(|entry| entry.0).collect();
            let values: Vec<&Value> = entries.iter().map(|entry| entry.1).collect();
            write_container(out, '{', '}', &values, Some(&keys), format, depth);
        }
    }
}

fn write_container(
    out: &mut String,
    open: char,
    close: char,
    values: &[&Value],
    keys: Option<&[&String]>,
    format: Format,
    depth: usize,
) {
    out.push(open);
    if format.pretty {
        out.push('\n');
        if values.is_empty() {
            out.push('\n');
        }
    }
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(',');
            if format.pretty {
                out.push('\n');
            }
        }
        if format.pretty {
            push_indent(out, depth + 1);
        }
        if let Some(keys) = keys {
            write_string(out, keys[index]);
            out.push_str(if format.pretty { " : " } else { ":" });
        }
        write_value(out, value, format, depth + 1);
    }
    if format.pretty {
        if !values.is_empty() {
            out.push('\n');
        }
        push_indent(out, depth);
    }
    out.push(close);
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A `Double` as `JSONEncoder` writes it: Swift's shortest description without a trailing `.0`.
pub fn swift_double(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let magnitude = value.abs();
    if (1e-4..=9_007_199_254_740_992.0).contains(&magnitude) {
        return format!("{value}");
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.abs())
}

/// Deserializes an integer as `JSONDecoder` does: integral floats such as `1.0` or `1e2` are accepted.
pub fn lenient_int<'de, D: Deserializer<'de>, T: TryFrom<i64> + TryFrom<u64>>(deserializer: D) -> Result<T, D::Error> {
    struct IntVisitor;
    impl Visitor<'_> for IntVisitor {
        type Value = i128;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an integer")
        }

        fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<i128, E> {
            Ok(value.into())
        }

        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<i128, E> {
            Ok(value.into())
        }

        fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<i128, E> {
            if value.fract() == 0.0 && value.abs() < 1.8e19 {
                Ok(value as i128)
            } else {
                Err(E::custom("number is not an integer"))
            }
        }
    }
    let wide = deserializer.deserialize_any(IntVisitor)?;
    let narrowed = match i64::try_from(wide) {
        Ok(signed) => T::try_from(signed).ok(),
        Err(_) => u64::try_from(wide).ok().and_then(|unsigned| T::try_from(unsigned).ok()),
    };
    narrowed.ok_or_else(|| D::Error::custom("number does not fit"))
}

pub fn lenient_optional_int<'de, D: Deserializer<'de>, T: TryFrom<i64> + TryFrom<u64>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    let value: Option<Value> = serde::Deserialize::deserialize(deserializer)?;
    value.map(|value| lenient_int(value).map_err(D::Error::custom)).transpose()
}
