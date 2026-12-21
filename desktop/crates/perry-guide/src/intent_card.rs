//! `IntentCard.swift`.

use perry_core::{Date, TrustTier};
use serde_json::Value;
use uuid::Uuid;

use crate::codable::{Decode, DecodeError, DecodeResult, Encoded, Keyed};

#[derive(Debug, Clone, PartialEq)]
pub struct IntentCard {
    pub id: Uuid,
    pub title: String,
    pub detail: Option<String>,
    pub tier: TrustTier,
    pub target_summary: String,
    pub required_phrase: Option<String>,
    pub approve_label: Option<String>,
    pub reversible: Option<bool>,
    pub created_at: Date,
}

impl IntentCard {
    pub fn new(title: impl Into<String>, tier: TrustTier, target_summary: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            title: title.into(),
            detail: None,
            tier,
            target_summary: target_summary.into(),
            required_phrase: None,
            approve_label: None,
            reversible: None,
            created_at: Date::now(),
        }
    }

    pub fn red_phrase(&self) -> &str {
        self.required_phrase.as_deref().unwrap_or(&self.target_summary)
    }

    pub fn spoken_line(&self) -> String {
        match self.tier {
            TrustTier::Orange => format!("{} Approve or deny.", self.title),
            TrustTier::Red => format!("{} Confirm on screen. I can’t take a voice yes for this.", self.title),
            _ => self.title.clone(),
        }
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("id", crate::codable::uuid(self.id))
            .put("title", self.title.clone())
            .put_if_present("detail", self.detail.clone())
            .put("tier", self.tier.raw_value())
            .put("targetSummary", self.target_summary.clone())
            .put_if_present("requiredPhrase", self.required_phrase.clone())
            .put_if_present("approveLabel", self.approve_label.clone())
            .put_if_present("reversible", self.reversible)
            .put("createdAt", crate::codable::date(self.created_at))
            .finish()
    }
}

impl Decode for IntentCard {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        let tier: String = c.decode("tier")?;
        let tier = [TrustTier::Green, TrustTier::Yellow, TrustTier::Orange, TrustTier::Red]
            .into_iter()
            .find(|candidate| candidate.raw_value() == tier)
            .ok_or_else(|| {
                DecodeError::corrupt(format!("Cannot initialize TrustTier from invalid String value {tier}"))
            })?;
        Ok(Self {
            id: c.decode("id")?,
            title: c.decode("title")?,
            detail: c.optional("detail")?,
            tier,
            target_summary: c.decode("targetSummary")?,
            required_phrase: c.optional("requiredPhrase")?,
            approve_label: c.optional("approveLabel")?,
            reversible: c.optional("reversible")?,
            created_at: c.decode("createdAt")?,
        })
    }
}
