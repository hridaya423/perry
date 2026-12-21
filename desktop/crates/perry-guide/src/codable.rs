//! `JSONDecoder` and `JSONEncoder` rules for the non-strict PerryGuide types.

use std::fmt;

use perry_core::Date;
use serde_json::{Map, Value};
use uuid::Uuid;

/// A failure `JSONDecoder` reports as a `DecodingError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// `dataCorrupted` or `typeMismatch`.
    Corrupt(String),
    /// `keyNotFound` or `valueNotFound`.
    Missing(String),
}

impl DecodeError {
    pub fn corrupt(detail: impl Into<String>) -> Self {
        Self::Corrupt(detail.into())
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Corrupt(_) => "The data couldn’t be read because it isn’t in the correct format.",
            Self::Missing(_) => "The data couldn’t be read because it is missing.",
        })
    }
}

impl std::error::Error for DecodeError {}

pub type DecodeResult<T> = Result<T, DecodeError>;

pub fn parse(data: &[u8]) -> DecodeResult<Value> {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    serde_json::from_slice(data).map_err(|error| DecodeError::corrupt(error.to_string()))
}

/// `JSONDecoder().decode(T.self, from: data)`.
pub fn decode_data<T: Decode>(data: &[u8]) -> DecodeResult<T> {
    T::decode(&parse(data)?)
}

pub fn object(value: &Value) -> DecodeResult<&Map<String, Value>> {
    match value {
        Value::Object(map) => Ok(map),
        Value::Null => Err(DecodeError::Missing("object".into())),
        _ => Err(DecodeError::corrupt("expected a keyed container")),
    }
}

/// A keyed container that ignores keys it does not know.
#[derive(Debug, Clone, Copy)]
pub struct Keyed<'a> {
    pub map: &'a Map<String, Value>,
}

impl<'a> Keyed<'a> {
    pub fn new(value: &'a Value) -> DecodeResult<Self> {
        object(value).map(|map| Self { map })
    }

    /// `decode(_:forKey:)`.
    pub fn decode<T: Decode>(&self, key: &str) -> DecodeResult<T> {
        match self.map.get(key) {
            None | Some(Value::Null) => Err(DecodeError::Missing(key.into())),
            Some(value) => T::decode(value),
        }
    }

    /// `decodeIfPresent(_:forKey:)`.
    pub fn optional<T: Decode>(&self, key: &str) -> DecodeResult<Option<T>> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => T::decode(value).map(Some),
        }
    }

    pub fn raw(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }
}

/// A synthesized `Codable` enum: one key naming the case, holding a keyed container.
pub fn enum_case(value: &Value) -> DecodeResult<(&str, Keyed<'_>)> {
    let map = object(value)?;
    let mut entries = map.iter();
    let (Some((key, payload)), None) = (entries.next(), entries.next()) else {
        return Err(DecodeError::corrupt("Invalid number of keys found, expected one."));
    };
    Ok((key.as_str(), Keyed::new(payload)?))
}

pub trait Decode: Sized {
    fn decode(value: &Value) -> DecodeResult<Self>;
}

impl Decode for String {
    fn decode(value: &Value) -> DecodeResult<Self> {
        value.as_str().map(str::to_owned).ok_or_else(|| DecodeError::corrupt("expected a string"))
    }
}

impl Decode for bool {
    fn decode(value: &Value) -> DecodeResult<Self> {
        value.as_bool().ok_or_else(|| DecodeError::corrupt("expected a boolean"))
    }
}

impl Decode for f64 {
    fn decode(value: &Value) -> DecodeResult<Self> {
        value.as_f64().ok_or_else(|| DecodeError::corrupt("expected a number"))
    }
}

fn integer(value: &Value) -> DecodeResult<i128> {
    let Value::Number(number) = value else { return Err(DecodeError::corrupt("expected a number")) };
    if let Some(int) = number.as_i64() {
        return Ok(int.into());
    }
    if let Some(uint) = number.as_u64() {
        return Ok(uint.into());
    }
    match number.as_f64() {
        Some(double) if double.fract() == 0.0 && double.abs() < 1.8e19 => Ok(double as i128),
        _ => Err(DecodeError::corrupt("number is not an integer")),
    }
}

macro_rules! decode_integer {
    ($($ty:ty),*) => {$(
        impl Decode for $ty {
            fn decode(value: &Value) -> DecodeResult<Self> {
                <$ty>::try_from(integer(value)?).map_err(|_| DecodeError::corrupt("number does not fit"))
            }
        }
    )*};
}

decode_integer!(i32, u32, i64, u64, usize);

impl<T: Decode> Decode for Vec<T> {
    fn decode(value: &Value) -> DecodeResult<Self> {
        value.as_array().ok_or_else(|| DecodeError::corrupt("expected an array"))?.iter().map(T::decode).collect()
    }
}

impl Decode for Uuid {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let text = String::decode(value)?;
        perry_runtimes::strict_json::parse_uuid(&text)
            .ok_or_else(|| DecodeError::corrupt(format!("Attempted to decode UUID from invalid UUID string. {text}")))
    }
}

impl Decode for Date {
    fn decode(value: &Value) -> DecodeResult<Self> {
        f64::decode(value).map(Date::from_reference)
    }
}

impl Decode for Value {
    fn decode(value: &Value) -> DecodeResult<Self> {
        Ok(value.clone())
    }
}

/// Builds a keyed container the way the synthesized `encode(to:)` does: `encodeIfPresent` skips `None`.
#[derive(Debug, Default)]
pub struct Encoded(Map<String, Value>);

impl Encoded {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.into(), value.into());
        self
    }

    pub fn put_if_present(self, key: &str, value: Option<impl Into<Value>>) -> Self {
        match value {
            Some(value) => self.put(key, value),
            None => self,
        }
    }

    pub fn finish(self) -> Value {
        Value::Object(self.0)
    }
}

/// A synthesized `Codable` enum case with a payload container.
pub fn enum_value(case: &str, payload: Encoded) -> Value {
    Encoded::new().put(case, payload.finish()).finish()
}

pub fn date(date: Date) -> Value {
    number(date.since_reference)
}

pub fn uuid(id: Uuid) -> Value {
    Value::from(perry_core::uuid_string(id))
}

pub fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.0e15 && !(value == 0.0 && value.is_sign_negative()) {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value).map(Value::Number).unwrap_or(Value::Null)
    }
}

/// `JSONEncoder()` output: compact, keys in insertion order, `/` escaped.
pub fn compact(value: &Value) -> Vec<u8> {
    perry_core::json::encode(value, perry_core::json::Format::COMPACT).unwrap_or_default()
}

/// `JSONEncoder` with `[.prettyPrinted, .sortedKeys]`.
pub fn pretty_sorted(value: &Value) -> Vec<u8> {
    perry_core::json::encode(value, perry_core::json::Format::PRETTY_SORTED).unwrap_or_default()
}
