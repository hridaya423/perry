//! Strict decoding of plan JSON: `PlanDecodingFields` and the `JSONDecoder` rules it relies on.
//!
//! Unknown fields are an error, and every enum value is an object with exactly one known case.

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::errors::{DecodingError, ExecutablePlanError, RuntimeError};
use crate::file_url::FileUrl;

pub type DecodeResult<T> = Result<T, RuntimeError>;

fn corrupt(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::Decoding(DecodingError::Corrupt(detail.into()))
}

fn missing(key: &str) -> RuntimeError {
    RuntimeError::Decoding(DecodingError::Missing(key.to_owned()))
}

/// A keyed container whose keys are all in an allowed set.
#[derive(Debug, Clone, Copy)]
pub struct Fields<'a> {
    map: &'a Map<String, Value>,
}

impl<'a> Fields<'a> {
    pub fn new(value: &'a Value, allowed: &[&str]) -> DecodeResult<Self> {
        let map = object(value)?;
        let mut unknown: Vec<&str> = map.keys().map(String::as_str).filter(|key| !allowed.contains(key)).collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            return Err(ExecutablePlanError::invalid(format!("unknown plan fields: {}", unknown.join(", "))).into());
        }
        Ok(Self { map })
    }

    /// `decode(_:forKey:)`: the key must be present and not null.
    pub fn decode<T: FromJson>(&self, key: &str) -> DecodeResult<T> {
        match self.map.get(key) {
            None | Some(Value::Null) => Err(missing(key)),
            Some(value) => T::from_json(value),
        }
    }

    /// `decodeIfPresent(_:forKey:)`: absent and null both decode to `None`.
    pub fn optional<T: FromJson>(&self, key: &str) -> DecodeResult<Option<T>> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => T::from_json(value).map(Some),
        }
    }

    /// `superDecoder(forKey:)`: the raw value, which a nested strict decoder then reads.
    pub fn value(&self, key: &str) -> DecodeResult<&'a Value> {
        self.map.get(key).ok_or_else(|| missing(key))
    }
}

pub fn object(value: &Value) -> DecodeResult<&Map<String, Value>> {
    value.as_object().ok_or_else(|| match value {
        Value::Null => RuntimeError::Decoding(DecodingError::Missing("object".into())),
        _ => corrupt("expected a keyed container"),
    })
}

/// `PlanDecodingFields.enumPayload`: exactly one key, naming a known case, holding an object
/// whose keys belong to that case.
pub fn enum_payload<'a>(value: &'a Value, cases: &[(&str, &[&str])]) -> DecodeResult<(&'a str, Fields<'a>)> {
    let map = object(value)?;
    let mut keys = map.keys();
    let (Some(key), None) = (keys.next(), keys.next()) else {
        return Err(ExecutablePlanError::invalid("action value requires exactly one supported variant").into());
    };
    let Some((_, allowed)) = cases.iter().find(|(name, _)| *name == key) else {
        return Err(ExecutablePlanError::invalid("action value requires exactly one supported variant").into());
    };
    Ok((key.as_str(), Fields::new(&map[key], allowed)?))
}

pub trait FromJson: Sized {
    fn from_json(value: &Value) -> DecodeResult<Self>;
}

impl FromJson for String {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        value.as_str().map(str::to_owned).ok_or_else(|| corrupt("expected a string"))
    }
}

impl FromJson for bool {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        value.as_bool().ok_or_else(|| corrupt("expected a boolean"))
    }
}

impl FromJson for f64 {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        value.as_f64().ok_or_else(|| corrupt("expected a number"))
    }
}

fn integer(value: &Value) -> DecodeResult<i128> {
    let Value::Number(number) = value else { return Err(corrupt("expected a number")) };
    if let Some(int) = number.as_i64() {
        return Ok(int.into());
    }
    if let Some(uint) = number.as_u64() {
        return Ok(uint.into());
    }
    match number.as_f64() {
        Some(double) if double.fract() == 0.0 && double.abs() < 1.8e19 => Ok(double as i128),
        _ => Err(corrupt("number is not an integer")),
    }
}

macro_rules! from_json_integer {
    ($($ty:ty),*) => {$(
        impl FromJson for $ty {
            fn from_json(value: &Value) -> DecodeResult<Self> {
                <$ty>::try_from(integer(value)?).map_err(|_| corrupt("number does not fit"))
            }
        }
    )*};
}

from_json_integer!(i32, u32, i64, u64);

impl<T: FromJson> FromJson for Vec<T> {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        value.as_array().ok_or_else(|| corrupt("expected an array"))?.iter().map(T::from_json).collect()
    }
}

/// `UUID(uuidString:)`: exactly the hyphenated 8-4-4-4-12 form, in either case.
pub fn parse_uuid(text: &str) -> Option<Uuid> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    if shaped { Uuid::parse_str(text).ok() } else { None }
}

impl FromJson for Uuid {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let text = String::from_json(value)?;
        parse_uuid(&text).ok_or_else(|| corrupt(format!("Attempted to decode UUID from invalid UUID string. {text}")))
    }
}

impl FromJson for FileUrl {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        FileUrl::parse(&String::from_json(value)?).ok_or_else(|| corrupt("Invalid URL string."))
    }
}

impl FromJson for perry_core::Date {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        f64::from_json(value).map(perry_core::Date::from_reference)
    }
}

/// Decodes a value with serde, mapping any failure to a corrupt-data error.
pub fn serde_value<T: serde::de::DeserializeOwned>(value: &Value) -> DecodeResult<T> {
    serde_json::from_value(value.clone()).map_err(|error| corrupt(error.to_string()))
}

pub fn parse(data: &[u8]) -> DecodeResult<Value> {
    serde_json::from_slice(data).map_err(|error| corrupt(format!("The given data was not valid JSON. {error}")))
}
