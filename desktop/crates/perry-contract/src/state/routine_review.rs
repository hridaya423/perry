//! The `routine_review` slice: `RoutineReviewState`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RoutineReviewPhase {
    #[default]
    Recording,
    Review,
    FillParameters,
}

/// A `RoutineStep` as the review lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RoutineStepRow {
    pub summary: String,
    pub requires_human: bool,
    pub types_text: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ParameterPrompt {
    pub name: String,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct RoutineReviewSlice {
    pub phase: RoutineReviewPhase,
    pub event_count: i64,
    pub name: String,
    pub steps: Vec<RoutineStepRow>,
    pub parameterized_steps: Vec<i64>,
    pub parameter_prompts: Vec<ParameterPrompt>,
    pub parameter_values: BTreeMap<String, String>,
}
