mod voice_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use perry_engine::voice::dictation::{DictationCallbacks, DictationController};
use perry_voice::stt::session::DictationRecognitionEvent;
use voice_support::run_local;

#[test]
fn test_finalization_timeout_delivers_the_latest_partial() {
    run_local(async {
        let transcripts = Rc::new(RefCell::new(Vec::new()));
        let failures = Rc::new(Cell::new(0));
        let delivered = transcripts.clone();
        let failed = failures.clone();
        let controller = DictationController::new(
            None,
            DictationCallbacks {
                on_transcript: Box::new(move |text| delivered.borrow_mut().push(text)),
                on_failure: Box::new(move |_| failed.set(failed.get() + 1)),
                ..DictationCallbacks::default()
            },
        );
        controller.set_finalization_timeout(Duration::from_millis(200));
        let generation = controller.begin_recognition_fixture();
        for text in ["open the", "open the calendar"] {
            controller.handle_recognition(
                DictationRecognitionEvent::Transcript { text: text.into(), is_final: false, words: Vec::new() },
                generation,
                None,
            );
        }
        controller.finish();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while transcripts.borrow().is_empty() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(transcripts.borrow().as_slice(), ["open the calendar"]);
        assert_eq!(failures.get(), 0, "Heard words were dropped");
        assert!(!controller.is_running());
    });
}
