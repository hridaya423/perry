mod voice_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use perry_engine::voice::dictation::{DictationCallbacks, DictationController};
use perry_voice::stt::session::{DictationRecognitionEvent, DictationRecognitionGate, VoiceInvocationGate};
use perry_voice::stt::{DictationError, make_on_device_request};
use voice_support::run_local;

fn final_transcript(text: &str) -> DictationRecognitionEvent {
    DictationRecognitionEvent::Transcript { text: text.into(), is_final: true, words: Vec::new() }
}

fn partial(text: &str) -> DictationRecognitionEvent {
    DictationRecognitionEvent::Transcript { text: text.into(), is_final: false, words: Vec::new() }
}

fn failure() -> DictationRecognitionEvent {
    DictationRecognitionEvent::Failure(DictationError::Unavailable)
}

struct Recorded {
    transcripts: Rc<RefCell<Vec<String>>>,
    partials: Rc<RefCell<Vec<String>>>,
    failures: Rc<Cell<usize>>,
}

fn recording_controller() -> (DictationController, Recorded) {
    let recorded = Recorded { transcripts: Rc::default(), partials: Rc::default(), failures: Rc::default() };
    let transcripts = recorded.transcripts.clone();
    let partials = recorded.partials.clone();
    let failures = recorded.failures.clone();
    let controller = DictationController::new(
        None,
        DictationCallbacks {
            on_transcript: Box::new(move |text| transcripts.borrow_mut().push(text)),
            on_partial: Box::new(move |text| partials.borrow_mut().push(text)),
            on_failure: Box::new(move |_| failures.set(failures.get() + 1)),
            ..DictationCallbacks::default()
        },
    );
    (controller, recorded)
}

#[test]
fn test_cancelled_finalization_cannot_deliver_into_replacement_invocation() {
    run_local(async {
        let invocation = Rc::new(RefCell::new(VoiceInvocationGate::default()));
        let transcripts = Rc::new(RefCell::new(Vec::new()));
        let gate = invocation.clone();
        let delivered = transcripts.clone();
        let controller = DictationController::new(
            None,
            DictationCallbacks {
                on_transcript: Box::new(move |text| {
                    let mut gate = gate.borrow_mut();
                    let Some(id) = gate.id() else { return };
                    if gate.claim(id) {
                        delivered.borrow_mut().push(text);
                    }
                }),
                ..DictationCallbacks::default()
            },
        );
        invocation.borrow_mut().begin();
        let old_generation = controller.begin_recognition_fixture();
        controller.finish();
        controller.cancel();
        invocation.borrow_mut().begin();
        let replacement_id = invocation.borrow().id();

        controller.handle_recognition(final_transcript("old command"), old_generation, None);

        assert!(transcripts.borrow().is_empty());
        assert_eq!(invocation.borrow().id(), replacement_id);
        let new_generation = controller.begin_recognition_fixture();
        controller.handle_recognition(final_transcript("new command"), new_generation, None);
        assert_eq!(transcripts.borrow().as_slice(), ["new command"]);
        assert_eq!(invocation.borrow().id(), None);
    });
}

#[test]
fn test_error_after_release_does_not_select_microphone_or_dispatch_late_final() {
    run_local(async {
        let (controller, recorded) = recording_controller();
        let generation = controller.begin_recognition_fixture();
        controller.finish();

        controller.handle_recognition(failure(), generation, None);
        controller.handle_recognition(final_transcript("run the task"), generation, None);

        assert_eq!(recorded.failures.get(), 1);
        assert!(recorded.transcripts.borrow().is_empty());
        assert!(!controller.is_running());
    });
}

#[test]
fn test_released_recognition_delivers_one_final_and_ignores_duplicate_callbacks() {
    run_local(async {
        let (controller, recorded) = recording_controller();
        let generation = controller.begin_recognition_fixture();
        controller.finish();

        controller.handle_recognition(final_transcript("open settings"), generation, None);
        controller.handle_recognition(final_transcript("open settings"), generation, None);
        controller.handle_recognition(failure(), generation, None);

        assert_eq!(recorded.transcripts.borrow().as_slice(), ["open settings"]);
        assert_eq!(recorded.failures.get(), 0);
    });
}

#[test]
fn test_cancelled_recognition_ignores_partial_and_final_callbacks() {
    run_local(async {
        let (controller, recorded) = recording_controller();
        let generation = controller.begin_recognition_fixture();
        controller.cancel();

        controller.handle_recognition(partial("late"), generation, None);
        controller.handle_recognition(final_transcript("late command"), generation, None);

        assert!(recorded.transcripts.borrow().is_empty());
        assert!(recorded.partials.borrow().is_empty());
    });
}

#[test]
fn test_rerouted_failure_rejects_late_transcript() {
    run_local(async {
        let (controller, recorded) = recording_controller();
        let generation = controller.begin_recognition_fixture();
        controller.handle_recognition(failure(), generation, Some("fr-FR"));
        controller.handle_recognition(final_transcript("ouvre les réglages"), generation, Some("fr-FR"));

        assert_eq!(recorded.failures.get(), 1);
        assert!(recorded.transcripts.borrow().is_empty());
    });
}

#[test]
fn test_finalization_timeout_reports_failure_without_microphone_recovery() {
    run_local(async {
        let (controller, recorded) = recording_controller();
        controller.begin_recognition_fixture();
        controller.finish();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while recorded.failures.get() == 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(recorded.failures.get(), 1, "finalization expires");
        assert!(recorded.transcripts.borrow().is_empty(), "Unexpected transcript");
        assert!(!controller.is_running());
    });
}

#[test]
fn test_queued_transcript_cannot_claim_cancelled_or_replacement_invocation() {
    let mut invocation = VoiceInvocationGate::default();
    invocation.begin();
    let cancelled_id = invocation.id().unwrap();
    invocation.cancel();
    assert!(!invocation.claim(cancelled_id));

    invocation.begin();
    let replacement_id = invocation.id().unwrap();
    assert!(!invocation.claim(cancelled_id));
    assert!(invocation.claim(replacement_id));
    assert!(!invocation.claim(replacement_id));
}

#[test]
fn test_finalizing_invocation_allows_transcript_but_not_fresh_capture() {
    let mut invocation = VoiceInvocationGate::default();
    invocation.begin();
    let id = invocation.id().unwrap();
    assert!(invocation.input_open());

    invocation.finish_input();

    assert!(!invocation.input_open());
    assert!(invocation.claim(id));
    assert_eq!(invocation.id(), None);
}

#[test]
fn test_release_closes_input_but_allows_one_final_transcript() {
    let mut gate = DictationRecognitionGate::default();
    let generation = gate.advance();
    assert!(gate.input_open());

    gate.finish_input();

    assert!(!gate.input_open());
    assert!(gate.claim(generation));
    assert!(!gate.claim(generation));
}

#[test]
fn test_terminal_failure_closes_input_and_rejects_late_final() {
    let mut gate = DictationRecognitionGate::default();
    let generation = gate.advance();
    gate.invalidate();

    assert!(!gate.input_open());
    assert!(!gate.claim(generation));
}

#[test]
fn test_on_device_request_cannot_permit_server_recognition() {
    let request = make_on_device_request(true, &["Perry".into(), "DaVinci".into()]).unwrap();

    assert!(request.requires_on_device_recognition);
    assert!(request.should_report_partial_results);
    assert_eq!(request.contextual_strings, ["Perry", "DaVinci"]);
}

#[test]
fn test_unsupported_locale_cannot_create_recognition_request() {
    assert_eq!(make_on_device_request(false, &[]), Err(DictationError::OnDeviceUnavailable));
}
