use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const UNIX_TO_REFERENCE: f64 = 978_307_200.0;

/// Foundation's `Date`: seconds since 2001-01-01T00:00:00Z as an `f64`.
///
/// Serializes as Foundation's default `JSONEncoder` date strategy, a bare number.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Date {
    pub since_reference: f64,
}

impl Date {
    pub fn now() -> Self {
        let unix = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(elapsed) => elapsed.as_secs_f64(),
            Err(before) => -before.duration().as_secs_f64(),
        };
        Self::from_unix(unix)
    }

    pub fn from_unix(seconds: f64) -> Self {
        Self { since_reference: seconds - UNIX_TO_REFERENCE }
    }

    pub fn from_reference(seconds: f64) -> Self {
        Self { since_reference: seconds }
    }

    pub fn unix(self) -> f64 {
        self.since_reference + UNIX_TO_REFERENCE
    }

    pub fn adding(self, seconds: f64) -> Self {
        Self { since_reference: self.since_reference + seconds }
    }

    pub fn seconds_since(self, other: Date) -> f64 {
        self.since_reference - other.since_reference
    }

    /// `ISO8601DateFormatter().string(from:)`: UTC, whole seconds rounded down.
    pub fn iso8601(self) -> String {
        let seconds = self.unix().floor() as i64;
        match DateTime::from_timestamp(seconds, 0) {
            Some(date) => date.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            None => String::new(),
        }
    }

    /// `ISO8601DateFormatter().date(from:)`: `yyyy-MM-ddTHH:mm:ss` then `Z`, `±HH:mm` or `±HHmm`.
    pub fn parse_iso8601(text: &str) -> Option<Date> {
        let bytes = text.as_bytes();
        if bytes.len() < 20 || bytes[10] != b'T' {
            return None;
        }
        let number = |range: std::ops::Range<usize>| -> Option<u32> {
            let part = text.get(range)?;
            part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok())?
        };
        if bytes[4] != b'-' || bytes[7] != b'-' || bytes[13] != b':' || bytes[16] != b':' {
            return None;
        }
        let date = NaiveDate::from_ymd_opt(number(0..4)? as i32, number(5..7)?, number(8..10)?)?;
        let time = NaiveTime::from_hms_opt(number(11..13)?, number(14..16)?, number(17..19)?)?;
        let offset = match &text[19..] {
            "Z" | "z" => 0,
            zone => {
                let sign = match zone.as_bytes()[0] {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                let (hours, minutes) = match zone.len() {
                    6 if zone.as_bytes()[3] == b':' => (number(20..22)?, number(23..25)?),
                    5 => (number(20..22)?, number(22..24)?),
                    _ => return None,
                };
                if hours > 23 || minutes > 59 {
                    return None;
                }
                sign * (hours as i64 * 3600 + minutes as i64 * 60)
            }
        };
        let seconds = NaiveDateTime::new(date, time).and_utc().timestamp() - offset;
        Some(Date::from_unix(seconds as f64))
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.since_reference)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        f64::deserialize(deserializer).map(Date::from_reference)
    }
}

/// Foundation's `.iso8601` date encoding strategy, for `#[serde(with = ...)]`.
pub mod iso8601 {
    use super::Date;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(date: &Date, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&date.iso8601())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Date, D::Error> {
        let text = String::deserialize(deserializer)?;
        Date::parse_iso8601(&text).ok_or_else(|| D::Error::custom("Expected date string to be ISO8601-formatted."))
    }
}
