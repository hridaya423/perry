use std::cmp::Ordering;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::text;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActionId(String);

impl ActionId {
    /// Panics when `raw_value` is empty or only whitespace, as Swift's `precondition` traps.
    pub fn new(raw_value: impl Into<String>) -> Self {
        let raw_value = raw_value.into();
        assert!(!text::trim(&raw_value).is_empty(), "action ID must not be empty");
        Self(raw_value)
    }

    pub fn raw_value(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for ActionId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ActionId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw_value = String::deserialize(deserializer)?;
        if text::trim(&raw_value).is_empty() {
            return Err(D::Error::custom("action ID must not be empty"));
        }
        Ok(Self(raw_value))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApprovalScope {
    None,
    Action,
    Plan,
}

impl ApprovalScope {
    fn strictness_rank(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Plan => 1,
            Self::Action => 2,
        }
    }

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Action => "action",
            Self::Plan => "plan",
        }
    }
}

impl PartialOrd for ApprovalScope {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ApprovalScope {
    fn cmp(&self, other: &Self) -> Ordering {
        self.strictness_rank().cmp(&other.strictness_rank())
    }
}

impl Serialize for ApprovalScope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.raw_value())
    }
}

impl<'de> Deserialize<'de> for ApprovalScope {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match String::deserialize(deserializer)?.as_str() {
            "none" => Ok(Self::None),
            "action" => Ok(Self::Action),
            "plan" => Ok(Self::Plan),
            _ => Err(D::Error::custom("unknown approval scope")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IdempotencyPolicy {
    Idempotent,
    NonIdempotent,
    Keyed(String),
}

impl IdempotencyPolicy {
    pub fn can_repeat(&self) -> bool {
        !matches!(self, Self::NonIdempotent)
    }
}

impl Serialize for IdempotencyPolicy {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Idempotent => serializer.serialize_str("idempotent"),
            Self::NonIdempotent => serializer.serialize_str("nonIdempotent"),
            Self::Keyed(key) => serializer.serialize_str(&format!("keyed:{key}")),
        }
    }
}

impl<'de> Deserialize<'de> for IdempotencyPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "idempotent" => Ok(Self::Idempotent),
            "nonIdempotent" => Ok(Self::NonIdempotent),
            keyed => match keyed.strip_prefix("keyed:") {
                Some(key) if text::trim(key).is_empty() => Err(D::Error::custom("idempotency key must not be empty")),
                Some(key) => Ok(Self::Keyed(key.to_owned())),
                None => Err(D::Error::custom("unknown idempotency policy")),
            },
        }
    }
}
