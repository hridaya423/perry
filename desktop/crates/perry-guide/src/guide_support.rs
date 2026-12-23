//! `GuideSupport.swift`: the everything view and the spoken-intent parser.

use crate::ax_models::{AXSnapshot, Point};
use crate::guide_plan::{GuideStep, Target};
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{drop_characters, trim_chars};

#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    pub id: usize,
    pub number: usize,
    pub position: Point,
    pub caption: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EverythingViewPlan {
    pub markers: Vec<Marker>,
}

pub struct EverythingViewBuilder;

impl EverythingViewBuilder {
    pub fn build(steps: &[GuideStep], snapshot: &AXSnapshot) -> Option<EverythingViewPlan> {
        let mut markers: Vec<Marker> = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let Target::AxElement { stable_id } = &step.target else { continue };
            let Some(element) = snapshot.element(stable_id) else { continue };
            markers.push(Marker {
                id: index,
                number: markers.len() + 1,
                position: element.center(),
                caption: element.label.clone().unwrap_or_else(|| step.instruction.clone()),
            });
        }
        (!markers.is_empty()).then_some(EverythingViewPlan { markers })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    Guide { goal: String },
    ShowEverything { goal: String },
    DoTask { goal: String },
    Dismiss,
    NotAGuideRequest,
}

pub struct GuideIntentParser;

const GUIDE_TRIGGERS: [&str; 4] = ["show me", "teach me", "guide me", "how do i"];
const EVERYTHING_TRIGGERS: [&str; 3] = ["show me everything", "paint it all", "show all steps"];
const DO_TRIGGERS: [&str; 3] = ["perry, do", "do this for me", "take over"];

impl GuideIntentParser {
    pub fn parse(input: &str) -> Intent {
        let text = perry_core::text::trim(input);
        if text.is_empty() {
            return Intent::NotAGuideRequest;
        }
        let lowered = text.to_lowercase();
        if lowered == "stop" || lowered == "dismiss" || lowered == "cancel" {
            return Intent::Dismiss;
        }
        let starts = |trigger: &&str| perry_core::text::has_prefix(&lowered, trigger);
        if let Some(trigger) = EVERYTHING_TRIGGERS.into_iter().find(starts) {
            return Intent::ShowEverything { goal: Self::extract_goal(text, trigger) };
        }
        if let Some(trigger) = DO_TRIGGERS.into_iter().find(starts) {
            return Intent::DoTask { goal: Self::extract_goal(text, trigger) };
        }
        if let Some(trigger) = GUIDE_TRIGGERS.into_iter().find(starts) {
            return Intent::Guide { goal: Self::extract_goal(text, trigger) };
        }
        Intent::NotAGuideRequest
    }

    fn extract_goal(text: &str, prefix: &str) -> String {
        let mut remainder = drop_characters(text, crate::text::count(prefix));
        while let Some(":" | " ") = remainder.graphemes(true).next() {
            remainder = &remainder[1..];
        }
        if prefix == "how do i" && perry_core::text::has_prefix(&remainder.to_lowercase(), "i ") {
            remainder = drop_characters(remainder, 2);
        }
        let cleaned = trim_chars(remainder, &[' ', '\t']);
        if cleaned.is_empty() { text.to_owned() } else { cleaned.to_owned() }
    }
}
