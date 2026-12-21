//! `JSONValue`: a JSON tree that reads like `JSONSerialization` and writes like `JSONEncoder` with sorted keys.

use std::collections::BTreeMap;

use serde::de::{Deserialize, Deserializer};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};

use crate::error::BrainError;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum JsonValue {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    /// `JSONValue(parsing:)`: any JSON fragment, numbers as doubles.
    pub fn parse(data: &[u8]) -> Result<JsonValue, BrainError> {
        let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
        let value: serde_json::Value = serde_json::from_slice(data).map_err(|_| {
            BrainError::Other("The data couldn’t be read because it isn’t in the correct format.".into())
        })?;
        Ok(Self::from_serde(value))
    }

    pub fn parse_str(text: &str) -> Result<JsonValue, BrainError> {
        Self::parse(text.as_bytes())
    }

    pub fn from_serde(value: serde_json::Value) -> JsonValue {
        match value {
            serde_json::Value::Null => JsonValue::Null,
            serde_json::Value::Bool(flag) => JsonValue::Bool(flag),
            serde_json::Value::Number(number) => JsonValue::Number(number.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(text) => JsonValue::String(text),
            serde_json::Value::Array(items) => JsonValue::Array(items.into_iter().map(Self::from_serde).collect()),
            serde_json::Value::Object(map) => {
                JsonValue::Object(map.into_iter().map(|(key, value)| (key, Self::from_serde(value))).collect())
            }
        }
    }

    /// `data()`: compact, sorted keys, `/` escaped, doubles in Swift's shortest form.
    pub fn data(&self) -> Vec<u8> {
        perry_core::json::encode(self, perry_core::json::Format { pretty: false, sorted_keys: true })
            .unwrap_or_default()
    }

    pub fn to_json_string(&self) -> String {
        String::from_utf8(self.data()).unwrap_or_default()
    }

    pub fn object<I: IntoIterator<Item = (K, JsonValue)>, K: Into<String>>(entries: I) -> JsonValue {
        JsonValue::Object(entries.into_iter().map(|(key, value)| (key.into(), value)).collect())
    }

    pub fn empty_object() -> JsonValue {
        JsonValue::Object(BTreeMap::new())
    }

    pub fn string(text: impl Into<String>) -> JsonValue {
        JsonValue::String(text.into())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<JsonValue>> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    /// `value[key]`: the member of an object, or nothing.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|map| map.get(key))
    }

    /// Applies `transform` to every string in the tree.
    pub fn map_strings(&self, transform: &dyn Fn(&str) -> String) -> JsonValue {
        match self {
            JsonValue::String(text) => JsonValue::String(transform(text)),
            JsonValue::Array(items) => JsonValue::Array(items.iter().map(|item| item.map_strings(transform)).collect()),
            JsonValue::Object(map) => {
                JsonValue::Object(map.iter().map(|(key, value)| (key.clone(), value.map_strings(transform))).collect())
            }
            other => other.clone(),
        }
    }
}

/// Optional chaining over `JsonValue`, as Swift's `value?["key"]?.stringValue`.
pub trait JsonLookup<'a> {
    fn at(self, key: &str) -> Option<&'a JsonValue>;
    fn str(self) -> Option<&'a str>;
    fn num(self) -> Option<f64>;
    fn flag(self) -> Option<bool>;
    fn arr(self) -> Option<&'a Vec<JsonValue>>;
    fn obj(self) -> Option<&'a BTreeMap<String, JsonValue>>;
}

impl<'a> JsonLookup<'a> for Option<&'a JsonValue> {
    fn at(self, key: &str) -> Option<&'a JsonValue> {
        self.and_then(|value| value.get(key))
    }
    fn str(self) -> Option<&'a str> {
        self.and_then(JsonValue::as_str)
    }
    fn num(self) -> Option<f64> {
        self.and_then(JsonValue::as_f64)
    }
    fn flag(self) -> Option<bool> {
        self.and_then(JsonValue::as_bool)
    }
    fn arr(self) -> Option<&'a Vec<JsonValue>> {
        self.and_then(JsonValue::as_array)
    }
    fn obj(self) -> Option<&'a BTreeMap<String, JsonValue>> {
        self.and_then(JsonValue::as_object)
    }
}

impl<'a> JsonLookup<'a> for &'a JsonValue {
    fn at(self, key: &str) -> Option<&'a JsonValue> {
        self.get(key)
    }
    fn str(self) -> Option<&'a str> {
        self.as_str()
    }
    fn num(self) -> Option<f64> {
        self.as_f64()
    }
    fn flag(self) -> Option<bool> {
        self.as_bool()
    }
    fn arr(self) -> Option<&'a Vec<JsonValue>> {
        self.as_array()
    }
    fn obj(self) -> Option<&'a BTreeMap<String, JsonValue>> {
        self.as_object()
    }
}

impl From<&str> for JsonValue {
    fn from(text: &str) -> Self {
        JsonValue::String(text.to_owned())
    }
}

impl From<String> for JsonValue {
    fn from(text: String) -> Self {
        JsonValue::String(text)
    }
}

impl From<bool> for JsonValue {
    fn from(flag: bool) -> Self {
        JsonValue::Bool(flag)
    }
}

impl From<f64> for JsonValue {
    fn from(number: f64) -> Self {
        JsonValue::Number(number)
    }
}

impl From<Vec<JsonValue>> for JsonValue {
    fn from(items: Vec<JsonValue>) -> Self {
        JsonValue::Array(items)
    }
}

impl Serialize for JsonValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            JsonValue::Null => serializer.serialize_unit(),
            JsonValue::Bool(flag) => serializer.serialize_bool(*flag),
            JsonValue::Number(number) => serializer.serialize_f64(*number),
            JsonValue::String(text) => serializer.serialize_str(text),
            JsonValue::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            JsonValue::Object(map) => {
                let mut out = serializer.serialize_map(Some(map.len()))?;
                for (key, value) in map {
                    out.serialize_entry(key, value)?;
                }
                out.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for JsonValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde_json::Value::deserialize(deserializer).map(JsonValue::from_serde)
    }
}

/// Builds a `JsonValue::Object` from `key => value` pairs.
#[macro_export]
macro_rules! jobj {
    () => { $crate::json_value::JsonValue::Object(::std::collections::BTreeMap::new()) };
    ($($key:expr => $value:expr),+ $(,)?) => {{
        let mut map = ::std::collections::BTreeMap::new();
        $( map.insert(::std::string::String::from($key), $crate::json_value::JsonValue::from($value)); )+
        $crate::json_value::JsonValue::Object(map)
    }};
}

/// Builds a `JsonValue::Array`.
#[macro_export]
macro_rules! jarr {
    ($($value:expr),* $(,)?) => {
        $crate::json_value::JsonValue::Array(vec![$($crate::json_value::JsonValue::from($value)),*])
    };
}
