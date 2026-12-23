//! Serde adapters for Foundation's `Codable` formats.

/// `UUID` as Foundation encodes it: uppercase, hyphenated; decoding accepts any case.
pub mod upper_uuid {
    use serde::{Deserialize, Deserializer, Serializer};
    use uuid::Uuid;

    pub fn serialize<S: Serializer>(id: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&perry_core::uuid_string(*id))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
        let raw = String::deserialize(deserializer)?;
        if raw.len() != 36 {
            return Err(serde::de::Error::custom("Attempted to decode UUID from invalid UUID string."));
        }
        Uuid::parse_str(&raw)
            .map_err(|_| serde::de::Error::custom("Attempted to decode UUID from invalid UUID string."))
    }
}

/// Optional `Date` with the `.iso8601` strategy.
pub mod optional_iso8601 {
    use perry_core::Date;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(date: &Option<Date>, serializer: S) -> Result<S::Ok, S::Error> {
        match date {
            Some(date) => serializer.serialize_str(&date.iso8601()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Date>, D::Error> {
        let Some(text) = Option::<String>::deserialize(deserializer)? else { return Ok(None) };
        Date::parse_iso8601(&text)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("Expected date string to be ISO8601-formatted."))
    }
}

/// `DecodingError.localizedDescription` for a serde failure.
pub fn decoding_message(error: &serde_json::Error) -> String {
    let text = error.to_string();
    if text.contains("missing field") {
        "The data couldn’t be read because it is missing.".into()
    } else {
        "The data couldn’t be read because it isn’t in the correct format.".into()
    }
}
