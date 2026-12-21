use perry_overlay::state::OverlayState;

#[test]
fn test_bubble_clears_after_expiry() {
    let mut state = OverlayState::default();
    state.set_task_bubble_text(Some("Answer ready".into()));
    state.expire_task_bubble(0.05, 100.0);
    assert!(!state.expire(100.01));
    assert_eq!(state.task_bubble_text.as_deref(), Some("Answer ready"));
    state.expire(100.2);
    assert_eq!(state.task_bubble_text, None);
}

#[test]
fn test_newer_text_survives_older_expiry() {
    let mut state = OverlayState::default();
    state.set_task_bubble_text(Some("First sentence.".into()));
    state.expire_task_bubble(0.05, 100.0);
    state.set_task_bubble_text(Some("Second sentence.".into()));
    state.expire(100.2);
    assert_eq!(state.task_bubble_text.as_deref(), Some("Second sentence."));
}
