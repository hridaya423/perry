mod foreground_support;

use std::sync::{Arc, Mutex};

use perry_core::date::Date;
use perry_core::transcript_store::TranscriptStore;
use perry_engine::session::controller::{
    ExecutionFinalizationPhase, ExecutionLifecycle, ExecutionParts, ExecutionSessionState, ExecutionStepEvidence,
    ExecutionVerificationEvidence,
};
use perry_engine::tasks::finalizer::{ExecutionFinalizationIssue, ExecutionFinalizer};
use perry_guide::memory_store::{MemoryConfiguration, MemoryStore};
use perry_guide::task_notification::{Notifying, TaskNotification, TaskNotificationKind};
use perry_runtimes::do_supervisor::DoOutcome;
use uuid::Uuid;

#[derive(Default)]
struct RecordingExecutionNotifier {
    notifications: Mutex<Vec<TaskNotification>>,
}

impl Notifying for RecordingExecutionNotifier {
    fn deliver(&self, notification: TaskNotification) -> perry_runtimes::BoxFuture<'_, ()> {
        self.notifications.lock().unwrap().push(notification);
        Box::pin(async {})
    }
}

fn finished_at() -> Date {
    Date::from_unix(1_800_000_100.0)
}

fn verification(step_id: &str, verified: bool) -> ExecutionVerificationEvidence {
    ExecutionVerificationEvidence { step_id: step_id.into(), verified, warning: None, evidence: None }
}

fn execution_with(
    step_evidence: Vec<ExecutionStepEvidence>,
    verification_evidence: Option<Vec<ExecutionVerificationEvidence>>,
) -> ExecutionSessionState {
    let mut parts = ExecutionParts::new(
        Uuid::parse_str("00000000-0000-0000-0000-000000000101").unwrap(),
        "Rename two files",
        Date::from_unix(1_800_000_000.0),
        Some("com.apple.finder".into()),
        std::env::temp_dir().join("perry-execution-finalizer-tests"),
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying),
    );
    parts.step_evidence = step_evidence;
    parts.verification_evidence =
        verification_evidence.unwrap_or_else(|| vec![verification("first", true), verification("second", true)]);
    parts.total_steps = 2;
    ExecutionSessionState::new(parts)
}

fn execution() -> ExecutionSessionState {
    execution_with(
        vec![
            ExecutionStepEvidence::new("first", "Rename the file"),
            ExecutionStepEvidence::new("second", "Rename the file"),
        ],
        None,
    )
}

fn completed() -> DoOutcome {
    DoOutcome::Completed { steps_run: 2 }
}

#[tokio::test]
async fn test_finalization_persists_completion_and_emits_side_effects() {
    let directory = tempfile::tempdir().unwrap();
    let transcripts = Arc::new(Mutex::new(TranscriptStore::new(Some(directory.path()))));
    let memory = Arc::new(MemoryStore::new(Some(directory.path()), MemoryConfiguration::new(true, Default::default())));
    let notifier = Arc::new(RecordingExecutionNotifier::default());
    let finalizer = ExecutionFinalizer::new(transcripts.clone(), memory.clone(), notifier.clone());

    let result = finalizer.finalize(&execution(), &completed(), finished_at(), None).await;

    assert!(result.issues.is_empty());
    assert_eq!(transcripts.lock().unwrap().snapshot(), vec![result.completion.transcript.clone()]);
    assert_eq!(memory.snapshot(), vec![result.completion.memory.clone()]);
    assert_eq!(*notifier.notifications.lock().unwrap(), vec![result.completion.notification.clone()]);
}

#[tokio::test]
async fn test_transcript_failure_stops_downstream_success_side_effects() {
    let directory = tempfile::tempdir().unwrap();
    let transcripts = Arc::new(Mutex::new(foreground_support::unsavable_transcripts(directory.path())));
    let memory = Arc::new(MemoryStore::new(Some(directory.path()), MemoryConfiguration::default()));
    let notifier = Arc::new(RecordingExecutionNotifier::default());
    let finalizer = ExecutionFinalizer::new(transcripts, memory.clone(), notifier.clone());

    let result = finalizer.finalize(&execution(), &completed(), finished_at(), None).await;

    assert_eq!(result.issues, vec![ExecutionFinalizationIssue::TranscriptPersistence]);
    assert!(!result.history_saved());
    assert!(memory.snapshot().is_empty());
    assert!(notifier.notifications.lock().unwrap().is_empty());
}

#[test]
fn test_completion_preserves_action_identity_order_and_verification() {
    let completion = ExecutionFinalizer::completion(&execution(), &completed(), finished_at(), None);

    assert_eq!(completion.transcript.steps, vec!["Rename the file", "Rename the file"]);
    assert_eq!(completion.summary(), "Done. I ran 2 steps.");
    assert_eq!(completion.transcript.verified, Some(true));
    assert_eq!(completion.notification.kind, TaskNotificationKind::Completed);
}

#[test]
fn test_a_headline_replaces_the_success_and_failure_opening() {
    let success = ExecutionFinalizer::completion(
        &execution(),
        &completed(),
        finished_at(),
        Some("Done. I’ll remember this routine."),
    );
    assert_eq!(success.summary(), "Done. I’ll remember this routine.");

    let failure = ExecutionFinalizer::completion(
        &execution(),
        &DoOutcome::Failed { step_summary: "Click Export".into(), reason: "gone".into() },
        finished_at(),
        Some("I stopped at step 3. I couldn’t find “Export”."),
    );
    assert!(failure.summary().starts_with("I stopped at step 3. I couldn’t find “Export”. "));
    assert!(!failure.summary().contains("Stopped at Click Export"));
}

#[test]
fn test_a_reason_that_ends_its_own_sentence_gets_no_second_period() {
    let failure = ExecutionFinalizer::completion(
        &execution(),
        &DoOutcome::Failed {
            step_summary: "the model".into(),
            reason: "Custom OpenAI-compatible turned this request down (error 400). Try again, or choose another brain in Settings > Brain.".into(),
        },
        finished_at(),
        None,
    );
    assert!(failure.summary().starts_with("I stopped at the model: Custom OpenAI-compatible turned this request down (error 400). Try again, or choose another brain in Settings > Brain. "), "{}", failure.summary());
    let blocked = ExecutionFinalizer::completion(
        &execution(),
        &DoOutcome::Blocked { reason: "the window closed".into() },
        finished_at(),
        None,
    );
    assert!(blocked.summary().starts_with("I stopped: the window closed. "), "{}", blocked.summary());
}

#[test]
fn test_transcript_carries_the_selected_provider_route() {
    let state = execution();
    let mut parts = ExecutionParts::new(
        state.task_id,
        state.goal.clone(),
        state.started_at,
        state.app_bundle_id.clone(),
        state.workspace.clone(),
        state.lifecycle().clone(),
    );
    parts.provider_route = Some("Perry local planner".into());
    parts.step_evidence = state.step_evidence().to_vec();
    parts.verification_evidence = state.verification_evidence().to_vec();
    parts.total_steps = state.total_steps();
    let completion =
        ExecutionFinalizer::completion(&ExecutionSessionState::new(parts), &completed(), finished_at(), None);
    assert_eq!(completion.transcript.provider_route.as_deref(), Some("Perry local planner"));
}

#[test]
fn test_partial_verification_does_not_verify_the_whole_task() {
    let completion = ExecutionFinalizer::completion(
        &execution_with(execution().step_evidence().to_vec(), Some(vec![verification("first", true)])),
        &completed(),
        finished_at(),
        None,
    );

    assert_eq!(completion.transcript.verified, None);
}

#[test]
fn test_failed_verification_remains_false_when_other_evidence_is_missing() {
    let completion = ExecutionFinalizer::completion(
        &execution_with(execution().step_evidence().to_vec(), Some(vec![verification("first", false)])),
        &DoOutcome::Failed { step_summary: "Rename the file".into(), reason: "read-back failed".into() },
        finished_at(),
        None,
    );

    assert_eq!(completion.transcript.verified, Some(false));
}

#[test]
fn test_blocked_summary_says_nothing_changed_and_gives_safe_next_step() {
    let completion = ExecutionFinalizer::completion(
        &execution_with(Vec::new(), Some(Vec::new())),
        &DoOutcome::blocked("the plan was rejected"),
        finished_at(),
        None,
    );

    assert!(completion.summary().contains("I didn’t change anything"));
    assert!(completion.summary().contains("try again"));
}

#[test]
fn test_failed_summary_reports_partial_progress_uncertainty_and_next_step() {
    let completion = ExecutionFinalizer::completion(
        &execution_with(execution().step_evidence().to_vec(), Some(vec![verification("first", true)])),
        &DoOutcome::Failed { step_summary: "Rename the file".into(), reason: "read-back failed".into() },
        finished_at(),
        None,
    );

    assert!(completion.summary().contains("checked 1 of them"));
    assert!(completion.summary().contains("can’t tell whether the last step"));
    assert!(completion.summary().contains("didn’t touch the rest"));
    assert!(completion.summary().contains("try again"));
}
