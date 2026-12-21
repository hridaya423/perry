use perry_core::date::Date;
use perry_engine::session::controller::{SessionController, SessionState, TalkSessionState};
use uuid::Uuid;

#[test]
fn test_talk_lifecycle() {
    let mut controller = SessionController::new();
    let attempt_id = Uuid::new_v4();
    controller.wake(Date::now(), attempt_id).unwrap();
    let mut talk = TalkSessionState::new(Uuid::new_v4(), Date::now(), "");
    talk.is_listening = true;
    controller.start_talk(talk, attempt_id).unwrap();
    assert!(matches!(controller.state(), SessionState::Talking(_)), "expected .talking");
    controller.update_talk(|talk| talk.transcript = "what is this".into());
    let SessionState::Talking(live) = controller.state() else { panic!("expected .talking") };
    assert_eq!(live.transcript, "what is this");
    controller.complete_dismissal().unwrap();
    assert_eq!(*controller.state(), SessionState::Idle);
}

#[test]
fn test_start_talk_requires_invocation() {
    let mut controller = SessionController::new();
    assert!(controller.start_talk(TalkSessionState::new(Uuid::new_v4(), Date::now(), ""), Uuid::new_v4()).is_err());
}

#[test]
fn test_update_talk_is_no_op_outside_talking() {
    let mut controller = SessionController::new();
    controller.update_talk(|talk| talk.transcript = "ghost".into());
    assert_eq!(*controller.state(), SessionState::Idle);
}
