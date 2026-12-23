//! `App/RoutineRunCopy.swift`: what Perry says when a routine run ends.

use perry_guide::learned_routine::LearnedRoutine;
use perry_guide::routine_replay::RoutineReplayError;

/// `RoutineRunCopy.success(priorVerifiedRuns:)`.
pub fn success(prior_verified_runs: i64) -> Option<String> {
    (prior_verified_runs == 0).then(|| "Done. I’ll remember this routine.".to_owned())
}

/// `RoutineRunCopy.step(of:)`.
pub fn step(error: &RoutineReplayError) -> Option<usize> {
    match error {
        RoutineReplayError::TargetNotFound { step }
        | RoutineReplayError::AmbiguousTarget { step }
        | RoutineReplayError::MissingVisualBaseline { step }
        | RoutineReplayError::UnsupportedShortcut { step } => Some(*step),
        _ => None,
    }
}

/// `RoutineRunCopy.stopped(routine:step:error:reason:)`.
pub fn stopped(
    routine: &LearnedRoutine,
    step: Option<usize>,
    error: Option<&RoutineReplayError>,
    reason: &str,
) -> String {
    let Some(step) = step else { return format!("I stopped before the first step. {}", sentence(reason)) };
    let label = routine
        .steps
        .get(step)
        .and_then(|routine_step| routine_step.target.as_ref())
        .and_then(|target| target.label.clone());
    let head = format!("I stopped at step {}.", step + 1);
    match (error, label) {
        (Some(RoutineReplayError::TargetNotFound { .. }), Some(label)) => format!("{head} I couldn’t find “{label}”."),
        (Some(RoutineReplayError::TargetNotFound { .. }), None) => format!("{head} I couldn’t find that control."),
        (Some(RoutineReplayError::AmbiguousTarget { .. }), Some(label)) => {
            format!("{head} More than one control looks like “{label}”.")
        }
        (Some(RoutineReplayError::AmbiguousTarget { .. }), None) => {
            format!("{head} More than one control looks right.")
        }
        _ => format!("{head} {}", sentence(reason)),
    }
}

fn sentence(reason: &str) -> String {
    let trimmed = reason.trim_matches(|c: char| c == '.' || (c.is_whitespace() && c != '\n' && c != '\r'));
    let mut characters = trimmed.chars();
    match characters.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), characters.as_str()),
        None => String::new(),
    }
}
