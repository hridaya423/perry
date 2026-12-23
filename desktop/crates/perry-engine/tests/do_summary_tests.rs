use perry_engine::tasks::foreground::ForegroundTaskController;

#[test]
fn test_a_run_with_no_actions_reports_the_models_answer_instead_of_done() {
    assert_eq!(
        ForegroundTaskController::do_headline(0, None, " Dark Mode is already on. ").as_deref(),
        Some("Dark Mode is already on.")
    );
    assert_eq!(ForegroundTaskController::do_headline(0, None, "").as_deref(), Some("I didn’t change anything."));
}

#[test]
fn test_a_failed_last_action_is_not_reported_as_done() {
    assert_eq!(
        ForegroundTaskController::do_headline(2, Some("ui.click Save failed: element is gone"), "Saved.").as_deref(),
        Some("I finished, but my last action failed: ui.click Save failed: element is gone.")
    );
}

#[test]
fn test_successful_actions_keep_the_standard_summary() {
    assert_eq!(ForegroundTaskController::do_headline(3, None, "Saved."), None);
}

#[test]
fn test_a_password_field_refusal_reaches_the_report_as_one_plain_sentence() {
    let refusal = "I can’t enter text in a password field here. Type it yourself, then continue.";
    let failure = perry_engine::tasks::foreground::action_failure(
        "ui.type",
        "ui.type",
        Some(&format!("ui.type failed: {refusal}")),
    );
    assert_eq!(failure, refusal);
    assert_eq!(ForegroundTaskController::do_headline(1, Some(&failure), "").as_deref(), Some(refusal));
}

#[test]
fn test_a_raw_tool_error_is_still_named_by_its_step() {
    let failure = perry_engine::tasks::foreground::action_failure(
        "ui.click",
        "ui.click Save",
        Some("ui.click failed: element is gone"),
    );
    assert_eq!(failure, "ui.click Save failed: ui.click failed: element is gone");
}
