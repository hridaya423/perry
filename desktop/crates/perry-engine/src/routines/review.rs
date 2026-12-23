//! `RoutineReviewState`: what the routine review card shows.

use std::collections::{BTreeMap, BTreeSet};

use perry_contract::state::routine_review::{ParameterPrompt, RoutineReviewPhase, RoutineReviewSlice, RoutineStepRow};
use perry_guide::learned_routine::{LearnedRoutine, RoutineAction, RoutineStep, RoutineText};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoutineReviewState {
    pub phase: RoutineReviewPhase,
    pub event_count: usize,
    pub name: String,
    pub steps: Vec<RoutineStep>,
    pub parameterized_steps: BTreeSet<usize>,
    pub parameter_prompts: Vec<(String, String)>,
    pub parameter_values: BTreeMap<String, String>,
}

pub fn types_literal_text(step: &RoutineStep) -> bool {
    matches!(step.action, RoutineAction::TypeText(RoutineText::Literal(_)))
}

impl RoutineReviewState {
    pub fn begin_recording(&mut self) {
        *self = Self::default();
    }

    pub fn present_review(&mut self, steps: Vec<RoutineStep>) {
        self.phase = RoutineReviewPhase::Review;
        self.parameterized_steps = steps
            .iter()
            .enumerate()
            .filter(|(_, step)| types_literal_text(step))
            .map(|(index, _)| index)
            .take(LearnedRoutine::MAXIMUM_PARAMETERS)
            .collect();
        self.steps = steps;
    }

    pub fn toggle_parameter(&mut self, index: usize) {
        if !self.parameterized_steps.remove(&index) {
            self.parameterized_steps.insert(index);
        }
    }

    pub fn begin_fill_parameters(&mut self, routine_name: &str, parameters: Vec<(String, String)>) {
        self.phase = RoutineReviewPhase::FillParameters;
        self.name = routine_name.to_owned();
        self.parameter_prompts = parameters;
        self.parameter_values.clear();
    }

    pub fn slice(&self) -> RoutineReviewSlice {
        RoutineReviewSlice {
            phase: self.phase,
            event_count: self.event_count as i64,
            name: self.name.clone(),
            steps: self
                .steps
                .iter()
                .map(|step| RoutineStepRow {
                    summary: step.summary.clone(),
                    requires_human: step.requires_human,
                    types_text: types_literal_text(step),
                })
                .collect(),
            parameterized_steps: self.parameterized_steps.iter().map(|index| *index as i64).collect(),
            parameter_prompts: self
                .parameter_prompts
                .iter()
                .map(|(name, prompt)| ParameterPrompt { name: name.clone(), prompt: prompt.clone() })
                .collect(),
            parameter_values: self.parameter_values.clone(),
        }
    }
}
