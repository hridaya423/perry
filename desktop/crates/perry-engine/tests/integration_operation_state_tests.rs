use perry_engine::integrations::connections::IntegrationOperationState;

#[test]
fn test_idle_has_no_message_or_announcement() {
    let state = IntegrationOperationState::Idle;

    assert_eq!(state.message(), None);
    assert_eq!(state.accessibility_label(), None);
    assert!(!state.is_working());
}

#[test]
fn test_working_state_classifies_progress() {
    let state = IntegrationOperationState::Working("Testing the connection…".into());

    assert_eq!(state.message(), Some("Testing the connection…"));
    assert_eq!(state.accessibility_label().as_deref(), Some("In progress: Testing the connection…"));
    assert!(state.is_working());
}

#[test]
fn test_completion_states_classify_their_outcome() {
    let success = IntegrationOperationState::Succeeded("Connected on this Mac.".into());
    let failure = IntegrationOperationState::Failed("Authorization expired.".into());

    assert_eq!(success.accessibility_label().as_deref(), Some("Succeeded: Connected on this Mac."));
    assert_eq!(failure.accessibility_label().as_deref(), Some("Failed: Authorization expired."));
    assert!(!success.is_working());
    assert!(!failure.is_working());
}
