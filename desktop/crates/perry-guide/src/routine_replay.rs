//! `RoutineReplay.swift`: turns a learned routine into an execution plan against a fresh window.

use std::collections::BTreeSet;
use std::fmt;

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableAction, ExecutionPlan, KeyModifier, Operation, Postcondition, Selector, WindowIdentity,
};
use sha2::{Digest, Sha256};

use crate::ax_models::AXElement;
use crate::guide_plan::GuideObservation;
use crate::learned_routine::{LearnedRoutine, RoutineAction, RoutineParameters, RoutineTarget, RoutineText};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineReplayError {
    WrongApplication,
    WindowIdentityUnavailable,
    TargetNotFound {
        step: usize,
    },
    AmbiguousTarget {
        step: usize,
    },
    MissingParameter(String),
    MissingVisualBaseline {
        step: usize,
    },
    NoExecutableSteps,
    UnsupportedShortcut {
        step: usize,
    },
    /// The plan failed `ExecutionPlan`'s own validation.
    InvalidPlan(String),
}

impl fmt::Display for RoutineReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongApplication => f.write_str("this routine belongs to a different app than the observed window"),
            Self::WindowIdentityUnavailable => f.write_str("the routine's window could not be identified"),
            Self::TargetNotFound { step } => write!(f, "step {}'s control is no longer on screen", step + 1),
            Self::AmbiguousTarget { step } => write!(f, "step {}'s control matches more than one element", step + 1),
            Self::MissingParameter(name) => write!(f, "the routine needs a value for \"{name}\""),
            Self::MissingVisualBaseline { step } => write!(f, "step {} could not capture a visual baseline", step + 1),
            Self::NoExecutableSteps => f.write_str("the routine has no executable steps"),
            Self::UnsupportedShortcut { step } => write!(f, "step {} uses a shortcut Perry cannot press", step + 1),
            Self::InvalidPlan(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for RoutineReplayError {}

impl From<perry_runtimes::ExecutablePlanError> for RoutineReplayError {
    fn from(error: perry_runtimes::ExecutablePlanError) -> Self {
        Self::InvalidPlan(error.message().to_owned())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoutineStepBinding {
    pub command: ComputerCommand,
    pub baseline_sha256: Option<String>,
}

pub struct RoutineReplay;

const STEP_ID_PREFIX: &str = "routine-step-";

impl RoutineReplay {
    pub fn plan(
        routine: &LearnedRoutine,
        observation: &GuideObservation,
        task_id: TaskId,
        parameters: &RoutineParameters,
    ) -> Result<ExecutionPlan, RoutineReplayError> {
        if !routine.app_bundle_ids.contains(&observation.snapshot.app_bundle_id) {
            return Err(RoutineReplayError::WrongApplication);
        }
        let (Some(process_id), Some(window_id), Some(generation)) =
            (observation.process_id, observation.window_id, observation.connection_generation)
        else {
            return Err(RoutineReplayError::WindowIdentityUnavailable);
        };
        let window_id =
            u32::try_from(window_id).ok().filter(|id| *id > 0).ok_or(RoutineReplayError::WindowIdentityUnavailable)?;
        let window = WindowIdentity::new(routine.bundle_id(), process_id, window_id, generation);
        let elements = &observation.snapshot.elements;
        let mut actions: Vec<ExecutableAction> = Vec::new();
        for (index, step) in routine.steps.iter().enumerate() {
            if matches!(step.action, RoutineAction::Wait { .. }) {
                continue;
            }
            let id = format!("{STEP_ID_PREFIX}{index}");
            if step.requires_human {
                actions.push(ExecutableAction::new(
                    id,
                    step.summary.clone(),
                    ApprovalScope::Action,
                    Operation::AskUser { prompt: format!("Your turn: {}", step.summary), choices: vec!["Done".into()] },
                    Postcondition::Answered,
                )?);
                continue;
            }
            let selector = match &step.target {
                None => None,
                Some(target) if actions.is_empty() => {
                    Some(Selector::AccessibilityId(Self::resolve(target, elements, index)?))
                }
                Some(target) => Some(Selector::AccessibilityId(
                    Self::resolve(target, elements, index).unwrap_or_else(|_| format!("deferred-step-{index}")),
                )),
            };
            let (command, postcondition) = match &step.action {
                RoutineAction::Click => (
                    ComputerCommand::Click(Self::require(selector, index)?),
                    Self::visual_baseline(observation, index)?,
                ),
                RoutineAction::DoubleClick => (
                    ComputerCommand::DoubleClick(Self::require(selector, index)?),
                    Self::visual_baseline(observation, index)?,
                ),
                RoutineAction::TypeText(source) => {
                    let text = match source {
                        RoutineText::Literal(literal) => literal.clone(),
                        RoutineText::Parameter { name, .. } => parameters
                            .get(name)
                            .cloned()
                            .ok_or_else(|| RoutineReplayError::MissingParameter(name.clone()))?,
                    };
                    (
                        ComputerCommand::TypeText { text: text.clone(), target: Self::require(selector, index)? },
                        Postcondition::ElementValue(text),
                    )
                }
                RoutineAction::PressKey(key) => (
                    ComputerCommand::PressKey { key: key.clone(), modifiers: Vec::new(), target: selector },
                    Self::visual_baseline(observation, index)?,
                ),
                RoutineAction::Hotkey { key, modifiers } => (
                    ComputerCommand::Hotkey {
                        key: key.clone(),
                        modifiers: Self::key_modifiers(modifiers, index)?,
                        target: selector,
                    },
                    Self::visual_baseline(observation, index)?,
                ),
                RoutineAction::Wait { .. } => continue,
            };
            actions.push(ExecutableAction::new(
                id,
                step.summary.clone(),
                ApprovalScope::Plan,
                Operation::Computer { window: window.clone(), command },
                postcondition,
            )?);
        }
        if actions.is_empty() {
            return Err(RoutineReplayError::NoExecutableSteps);
        }
        let scopes: BTreeSet<_> = actions.iter().flat_map(|action| action.operation.required_scopes()).collect();
        Ok(ExecutionPlan::new(task_id, routine.name.clone(), actions, scopes)?)
    }

    pub fn step_index(action: &ExecutableAction) -> Option<usize> {
        let raw = action.id.raw_value();
        if !perry_core::text::has_prefix(raw, STEP_ID_PREFIX) {
            return None;
        }
        let index = perry_runtimes::swift_text::parse_swift_int(&raw[STEP_ID_PREFIX.len()..])?;
        usize::try_from(index).ok()
    }

    pub fn binding(
        action: &ExecutableAction,
        routine: &LearnedRoutine,
        observation: &GuideObservation,
    ) -> Result<Option<RoutineStepBinding>, RoutineReplayError> {
        let Operation::Computer { command, .. } = &action.operation else { return Ok(None) };
        let Some(index) = Self::step_index(action).filter(|index| *index < routine.steps.len()) else {
            return Ok(None);
        };
        let selector = match &routine.steps[index].target {
            Some(target) => {
                Some(Selector::AccessibilityId(Self::resolve(target, &observation.snapshot.elements, index)?))
            }
            None => None,
        };
        let binding = match command {
            ComputerCommand::Click(_) => RoutineStepBinding {
                command: ComputerCommand::Click(Self::require(selector, index)?),
                baseline_sha256: Some(Self::screenshot_digest(observation, index)?),
            },
            ComputerCommand::DoubleClick(_) => RoutineStepBinding {
                command: ComputerCommand::DoubleClick(Self::require(selector, index)?),
                baseline_sha256: Some(Self::screenshot_digest(observation, index)?),
            },
            ComputerCommand::TypeText { text, .. } => RoutineStepBinding {
                command: ComputerCommand::TypeText { text: text.clone(), target: Self::require(selector, index)? },
                baseline_sha256: None,
            },
            ComputerCommand::PressKey { key, modifiers, .. } => RoutineStepBinding {
                command: ComputerCommand::PressKey { key: key.clone(), modifiers: modifiers.clone(), target: selector },
                baseline_sha256: Some(Self::screenshot_digest(observation, index)?),
            },
            ComputerCommand::Hotkey { key, modifiers, .. } => RoutineStepBinding {
                command: ComputerCommand::Hotkey { key: key.clone(), modifiers: modifiers.clone(), target: selector },
                baseline_sha256: Some(Self::screenshot_digest(observation, index)?),
            },
            _ => return Ok(None),
        };
        Ok(Some(binding))
    }

    fn key_modifiers(names: &[String], step: usize) -> Result<Vec<KeyModifier>, RoutineReplayError> {
        names
            .iter()
            .map(|name| KeyModifier::from_raw(name).ok_or(RoutineReplayError::UnsupportedShortcut { step }))
            .collect()
    }

    fn resolve(target: &RoutineTarget, elements: &[AXElement], step: usize) -> Result<String, RoutineReplayError> {
        let matches: Vec<&AXElement> = elements
            .iter()
            .filter(|element| {
                (element.role.raw_value() == target.role || element.raw_role.as_deref() == Some(target.role.as_str()))
                    && target.label.as_ref().is_none_or(|label| element.label.as_ref() == Some(label))
                    && target.subrole.as_ref().is_none_or(|subrole| element.subrole.as_ref() == Some(subrole))
            })
            .collect();
        match matches.as_slice() {
            [only] => Ok(only.stable_id.clone()),
            [] => Err(RoutineReplayError::TargetNotFound { step }),
            _ => Err(RoutineReplayError::AmbiguousTarget { step }),
        }
    }

    fn visual_baseline(observation: &GuideObservation, step: usize) -> Result<Postcondition, RoutineReplayError> {
        Ok(Postcondition::VisualChange { baseline_sha256: Self::screenshot_digest(observation, step)? })
    }

    fn screenshot_digest(observation: &GuideObservation, step: usize) -> Result<String, RoutineReplayError> {
        match &observation.screenshot_data {
            Some(screenshot) if !screenshot.is_empty() => {
                Ok(Sha256::digest(screenshot).iter().map(|byte| format!("{byte:02x}")).collect())
            }
            _ => Err(RoutineReplayError::MissingVisualBaseline { step }),
        }
    }

    fn require(selector: Option<Selector>, step: usize) -> Result<Selector, RoutineReplayError> {
        selector.ok_or(RoutineReplayError::TargetNotFound { step })
    }
}
