use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::serde_util::upper_uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuggestionCard {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub title: String,
    pub body: String,
    #[serde(rename = "sourcePerryID", default, skip_serializing_if = "Option::is_none", with = "optional_uuid")]
    pub source_perry_id: Option<Uuid>,
    #[serde(rename = "sourceServiceID", default, skip_serializing_if = "Option::is_none")]
    pub source_service_id: Option<String>,
    #[serde(rename = "sourceServiceName", default, skip_serializing_if = "Option::is_none")]
    pub source_service_name: Option<String>,
    pub score: f64,
}

mod optional_uuid {
    use serde::{Deserialize, Deserializer, Serializer};
    use uuid::Uuid;

    pub fn serialize<S: Serializer>(id: &Option<Uuid>, serializer: S) -> Result<S::Ok, S::Error> {
        match id {
            Some(id) => serializer.serialize_str(&perry_core::uuid_string(*id)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Uuid>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|raw| Uuid::parse_str(&raw).map_err(serde::de::Error::custom))
            .transpose()
    }
}

impl SuggestionCard {
    pub fn new(title: impl Into<String>, body: impl Into<String>, source_perry_id: Option<Uuid>, score: f64) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            body: body.into(),
            source_perry_id,
            source_service_id: None,
            source_service_name: None,
            score,
        }
    }
}

pub struct SuggestionRules;

impl SuggestionRules {
    pub const MAX_CARDS: usize = 3;
    pub const BACKOFF_STEP: f64 = 0.15;
    pub const SCORE_CEILING: f64 = 0.9;
    /// `rank`'s default `minScore`.
    pub const DEFAULT_MIN_SCORE: f64 = 0.3;

    pub fn rank(cards: &[SuggestionCard], min_score: f64, limit: usize) -> Vec<SuggestionCard> {
        let mut kept: Vec<SuggestionCard> = cards.iter().filter(|card| card.score >= min_score).cloned().collect();
        kept.sort_by(|a, b| b.score.total_cmp(&a.score));
        kept.truncate(limit);
        kept
    }

    pub fn effective_min_score(base: f64, ignored_days: i64) -> f64 {
        (base + Self::BACKOFF_STEP * ignored_days.max(0) as f64).min(Self::SCORE_CEILING)
    }
}
