use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::text;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId(String);

impl TaskId {
    pub fn new(raw_value: impl Into<String>) -> Self {
        Self(raw_value.into())
    }

    /// A fresh ID: an upper-case UUID, as `UUID().uuidString`.
    pub fn random() -> Self {
        Self(crate::uuid_string(uuid::Uuid::new_v4()))
    }

    pub fn raw_value(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for TaskId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for TaskId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw_value = String::deserialize(deserializer)?;
        if text::trim(&raw_value).is_empty() {
            return Err(D::Error::custom("task ID must not be empty"));
        }
        Ok(Self(raw_value))
    }
}
