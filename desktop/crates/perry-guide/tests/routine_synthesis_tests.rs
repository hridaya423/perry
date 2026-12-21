use perry_guide::learned_routine::{
    LearnedRoutine, RoutineAction, RoutineError, RoutineStep, RoutineSynthesis, RoutineTarget, RoutineText,
};

fn draft() -> LearnedRoutine {
    LearnedRoutine::new(
        "New routine",
        vec!["com.example.app".into()],
        vec![
            RoutineStep::new(
                "Click Save",
                Some(RoutineTarget::new("button", Some("Save"), None)),
                RoutineAction::Click,
            ),
            RoutineStep::new(
                "Type literal",
                Some(RoutineTarget::new("textField", Some("Title"), None)),
                RoutineAction::TypeText(RoutineText::Literal("draft".into())),
            ),
        ],
    )
    .unwrap()
}

async fn polish(raw: String) -> Result<LearnedRoutine, RoutineError> {
    RoutineSynthesis::polish(&draft(), move |_| Box::pin(async move { Ok(raw) })).await
}

fn summaries(routine: &LearnedRoutine) -> Vec<&str> {
    routine.steps.iter().map(|step| step.summary.as_str()).collect()
}

#[tokio::test]
async fn test_polish_renames_and_rephrases() {
    let raw = r#"{"name":"Save a draft","stepSummaries":["Press Save","Enter the draft title"]}"#;
    let routine = polish(raw.into()).await.unwrap();
    assert_eq!(routine.name, "Save a draft");
    assert_eq!(summaries(&routine), ["Press Save", "Enter the draft title"]);
    let actions: Vec<_> = routine.steps.iter().map(|s| s.action.clone()).collect();
    let expected: Vec<_> = draft().steps.iter().map(|s| s.action.clone()).collect();
    assert_eq!(actions, expected);
}

#[tokio::test]
async fn test_fenced_json_and_oversize_names_tolerated() {
    let long_name = "x".repeat(200);
    let raw = format!("```json\n{{\"name\":\"{long_name}\",\"stepSummaries\":[\"One\",\"Two\"]}}\n```");
    let routine = polish(raw).await.unwrap();
    assert_eq!(routine.name, "New routine");
    assert_eq!(summaries(&routine), ["One", "Two"]);
}

#[tokio::test]
async fn test_malformed_or_mismatched_responses_throw() {
    for raw in [
        "not json".to_string(),
        r#"{"name":"x","stepSummaries":["only one"]}"#.to_string(),
        r#"{"name":"x","stepSummaries":["a","b"],"extra":true}"#.to_string(),
        "y".repeat(RoutineSynthesis::MAXIMUM_RESPONSE_BYTES + 1),
    ] {
        assert!(polish(raw.clone()).await.is_err(), "expected throw for {raw:.40}");
    }
}

#[tokio::test]
async fn test_provider_failure_propagates() {
    let result =
        RoutineSynthesis::polish(&draft(), |_| Box::pin(async { Err(RoutineError::Provider("Boom".into())) })).await;
    assert!(result.is_err(), "expected throw");
}
