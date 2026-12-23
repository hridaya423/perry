use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};

use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Role};
use perry_guide::guide_engine::{GuideEngine, Phase};
use perry_guide::guide_plan::{
    GuideCompletionEvidence, GuideContext, GuideDecision, GuideError, GuideObservation, GuideObserving, GuidePlanner,
    GuidePlannerError, GuideProgress, GuideResult, Postcondition, Target,
};
use perry_guide::runtime_ladder::RuntimeGuidePlanner;
use perry_runtimes::BoxFuture;

#[derive(Default)]
struct PromptCapture {
    prompts: Mutex<Vec<String>>,
}

impl PromptCapture {
    fn record(&self, prompt: String) {
        self.prompts.lock().unwrap().push(prompt);
    }

    fn prompts(&self) -> Vec<String> {
        self.prompts.lock().unwrap().clone()
    }
}

#[derive(Debug)]
struct Offline;

impl fmt::Display for Offline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("offline")
    }
}

impl std::error::Error for Offline {}

fn button(id: &str, label: &str) -> AXElement {
    AXElement::new(id, Role::Button, Some(label), AXElementFrame::new(0.0, 0.0, 80.0, 24.0), true)
}

fn observation() -> GuideObservation {
    GuideObservation::new(AXSnapshot::new(
        "com.apple.finder",
        "Desktop",
        vec![button("b1", "Tags"), button("s1", "Share")],
    ))
    .with_window_bounds(AXElementFrame::new(0.0, 0.0, 800.0, 600.0))
}

fn planner_with(
    reply: impl Fn() -> GuideResult<String> + Send + Sync + 'static,
    capture: Option<Arc<PromptCapture>>,
) -> RuntimeGuidePlanner {
    let reply = Arc::new(reply);
    RuntimeGuidePlanner::with_complete(Arc::new(move |prompt, _| {
        let reply = reply.clone();
        let capture = capture.clone();
        Box::pin(async move {
            if let Some(capture) = capture {
                capture.record(prompt);
            }
            reply()
        })
    }))
}

fn planner(reply: &'static str) -> RuntimeGuidePlanner {
    planner_with(move || Ok(reply.to_string()), None)
}

async fn next_step(planner: &RuntimeGuidePlanner, context: &GuideContext) -> GuideResult<GuideDecision> {
    planner.next_step("g", &observation(), &GuideProgress::default(), context).await
}

fn is_invalid_target<T: fmt::Debug>(result: GuideResult<T>) -> bool {
    matches!(result, Err(GuideError::Planner(GuidePlannerError::InvalidTarget(_))))
}

fn is_malformed<T: fmt::Debug>(result: Result<T, GuidePlannerError>) -> bool {
    matches!(result, Err(GuidePlannerError::MalformedResponse(_)))
}

#[tokio::test]
async fn test_parses_a_step() {
    let planner = planner(r#"{"step":{"instruction":"click Tags","target":"b1"}}"#);
    let decision = planner
        .next_step("tag the file", &observation(), &GuideProgress::default(), &GuideContext::empty())
        .await
        .unwrap();
    let GuideDecision::Step(step) = decision else {
        panic!("expected step, got {decision:?}");
    };
    assert_eq!(step.instruction, "click Tags");
    let Target::AxElement { stable_id } = step.target else {
        panic!("expected element target");
    };
    assert_eq!(stable_id, "b1");
}

#[tokio::test]
async fn test_screen_context_reaches_the_planner_request() {
    let capture = Arc::new(PromptCapture::default());
    let planner = planner_with(
        || Ok(r#"{"step":{"instruction":"click Tags","target":"b1"}}"#.to_string()),
        Some(capture.clone()),
    );
    let context = GuideContext {
        spatial_region_description: Some("the toolbar area".into()),
        memory_context: Some("Prefers archive folders".into()),
        ..GuideContext::default()
    };
    planner.next_step("tag the file", &observation(), &GuideProgress::default(), &context).await.unwrap();
    let prompts = capture.prompts();
    let sent = prompts.first().expect("a prompt");
    assert!(sent.contains("the toolbar area"), "spatial region missing from planner request");
    assert!(sent.contains("Prefers archive folders"), "memory context missing from planner request");
    assert!(sent.contains("com.apple.finder"), "app identity missing from planner request");
    assert!(sent.contains("Tags"), "visible controls missing from planner request");
}

#[tokio::test]
async fn test_done_signal_ends_the_session() {
    let decision = next_step(&planner(r#"{"done":true}"#), &GuideContext::empty()).await.unwrap();
    assert_eq!(decision, GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly });
}

#[tokio::test]
async fn test_invented_element_id_is_rejected() {
    let planner = planner(r#"{"step":{"instruction":"ghost","target":"invented"}}"#);
    assert!(is_invalid_target(next_step(&planner, &GuideContext::empty()).await), "expected invalidTarget");
}

#[tokio::test]
async fn test_out_of_window_point_is_rejected() {
    let planner = planner(r#"{"step":{"instruction":"far","target":[5000,5000]}}"#);
    assert!(is_invalid_target(next_step(&planner, &GuideContext::empty()).await), "expected invalidTarget");
}

#[tokio::test]
async fn test_a_malformed_reply_is_asked_for_once_more() {
    let capture = Arc::new(PromptCapture::default());
    let replies = Arc::new(Mutex::new(VecDeque::from([
        r#"{"step":{"instruction":"x","target":"b1","post":{"label":"b1","equals":"="}}} Wait, corrected: {"step":{"instruction":"x","target":"b1"}}"#.to_string(),
        r#"{"step":{"instruction":"x","target":"b1"}}"#.to_string(),
    ])));
    let planner = planner_with(move || Ok(replies.lock().unwrap().pop_front().unwrap()), Some(capture.clone()));
    let decision = next_step(&planner, &GuideContext::empty()).await.unwrap();
    let GuideDecision::Step(step) = decision else {
        panic!("expected step decision");
    };
    assert_eq!(step.target, Target::ax("b1"));
    let prompts = capture.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains("Your previous reply was rejected"));
}

#[tokio::test]
async fn test_malformed_response_surfaces_honestly() {
    let result = next_step(&planner("not json at all"), &GuideContext::empty()).await;
    assert!(
        matches!(result, Err(GuideError::Planner(GuidePlannerError::MalformedResponse(_)))),
        "expected malformedResponse"
    );
}

#[tokio::test]
async fn test_completion_failure_surfaces_unchanged() {
    let planner = planner_with(|| Err(GuideError::other(Offline)), None);
    match next_step(&planner, &GuideContext::empty()).await {
        Err(GuideError::Other(error)) => assert!(error.is::<Offline>(), "expected failure"),
        other => panic!("expected failure, got {other:?}"),
    }
}

#[tokio::test]
async fn test_visible_path_rejects_any_ungrounded_step() {
    let planner = planner(
        r#"{"steps":[{"instruction":"click Tags","target":"b1"},{"instruction":"ghost","target":"invented"},{"instruction":"click Share","target":"s1"}]}"#,
    );
    let result = planner.visible_path("tag a file", &observation(), &GuideContext::empty()).await;
    assert!(is_invalid_target(result), "expected invalidTarget");
}

#[tokio::test]
async fn test_visible_path_returns_grounded_steps() {
    let planner = planner(
        r#"{"steps":[{"instruction":"click Tags","target":"b1"},{"instruction":"click Share","target":"s1"}]}"#,
    );
    let steps = planner.visible_path("tag a file", &observation(), &GuideContext::empty()).await.unwrap();
    assert_eq!(steps.len(), 2);
    let instructions: Vec<&str> = steps.iter().map(|s| s.instruction.as_str()).collect();
    assert_eq!(instructions, ["click Tags", "click Share"]);
    for step in &steps {
        let Target::AxElement { stable_id } = &step.target else {
            panic!("visible path must only contain grounded targets");
        };
        assert!(observation().snapshot.element(stable_id).is_some());
    }
}

#[tokio::test]
async fn test_visible_path_rejects_more_than_twenty_five_steps() {
    let list: Vec<String> = (0..26).map(|i| format!(r#"{{"instruction":"click {i}","target":"b1"}}"#)).collect();
    let body = format!("{{\"steps\":[{}]}}", list.join(","));
    let planner = planner_with(move || Ok(body.clone()), None);
    let result = planner.visible_path("tag a file", &observation(), &GuideContext::empty()).await;
    assert!(
        matches!(result, Err(GuideError::Planner(GuidePlannerError::MalformedResponse(_)))),
        "expected malformedResponse"
    );
}

#[test]
fn test_parser_rejects_malformed_responses() {
    let malformed = [
        r#"Here is your step: {"step":{"instruction":"x","target":"b1"}}"#,
        r#"{"step":{"instruction":"x","target":"b1"}} hope that helps"#,
        "```json\n{\"step\":{\"instruction\":\"x\",\"target\":\"b1\"}}\n```",
        r#"{"done":true} {"step":{"instruction":"x","target":"b1"}}"#,
        r#"{"done":false}"#,
        r#"{"done":false,"done":true}"#,
        r#"{"done":true,}"#,
        r#"{"needs_input":{"prompt":"Which?","choices":["a",]}}"#,
        r#"{"step":{"instruction":"x","target":"b1","target":"s1"}}"#,
        r#"{"step":{"instruction":"x","target":"b1","target":"s1"}}"#,
        r#"{"done":1}"#,
        r#"{"done":true,"step":{"instruction":"x","target":"b1"}}"#,
        r#"{"step":{"instruction":"x","target":"b1"},"extra":1}"#,
        r#"{"step":{"instruction":"x"}}"#,
        r#"{"step":{"instruction":"x","target":true}}"#,
        r#"{"step":{"instruction":"x","target":""}}"#,
        r#"{"step":{"instruction":"x","target":"null"}}"#,
        r#"{"step":{"instruction":"x","target":{}}}"#,
        r#"{"step":{"instruction":"x","target":{"x":1}}}"#,
        r#"{"step":{"instruction":"x","target":[1]}}"#,
        r#"{"step":{"instruction":"x","target":{"x":true,"y":2}}}"#,
        r#"{"step":{"instruction":"x","target":[true,2]}}"#,
        r#"{"step":{"instruction":"x","target":"b1","wait":1}}"#,
        r#"{"step":{"instruction":"x","target":"b1","wait":"yes"}}"#,
        r#"{"step":{"instruction":"x","target":"b1","wait":null}}"#,
        r#"{"step":{"instruction":"x","target":"b1","bogus":1}}"#,
        r#"{"blocked":""}"#,
        r#"{"blocked":"   "}"#,
        r#"{"blocked":null}"#,
        r#"{"needs_input":null}"#,
        r#"{"needs_input":{"prompt":"","choices":[]}}"#,
        r#"{"needs_input":{"prompt":"  ","choices":["a"]}}"#,
        r#"{"needs_input":{"prompt":"x"}}"#,
        r#"{"needs_input":{"prompt":"x","choices":null}}"#,
        r#"{"needs_input":{"prompt":"x","choices":["a","b","c","d","e"]}}"#,
        r#"{"needs_input":{"prompt":"x","choices":["a",""]}}"#,
        r#"{"needs_input":{"prompt":"x","choices":[],"extra":1}}"#,
    ];
    for body in malformed {
        let result = RuntimeGuidePlanner::parse_next_step(body, &observation());
        assert!(is_malformed(result.clone()), "{body}: expected malformedResponse, got {result:?}");
    }
}

#[test]
fn test_parser_accepts_valid_responses() {
    assert_eq!(
        RuntimeGuidePlanner::parse_next_step("  \n {\"done\":true} \n", &observation()).unwrap(),
        GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly }
    );

    let GuideDecision::Step(verbal) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"look at the toolbar","target":null,"wait":false}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    assert!(verbal.target.is_verbal());
    assert!(!verbal.wait_for_user_action);

    let GuideDecision::Step(element) =
        RuntimeGuidePlanner::parse_next_step(r#"{"step":{"instruction":"click Tags","target":"b1"}}"#, &observation())
            .unwrap()
    else {
        panic!("expected step decision");
    };
    let Target::AxElement { stable_id } = &element.target else {
        panic!("expected element target");
    };
    assert_eq!(stable_id, "b1");
    assert!(element.wait_for_user_action);

    let GuideDecision::Step(pair) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"click there","target":[10,20]}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    let Target::ScreenPoint(p1) = pair.target else {
        panic!("expected point target");
    };
    assert_eq!(p1.x, 10.0);
    assert_eq!(p1.y, 20.0);

    let GuideDecision::Step(dict) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"click there","target":{"x":10.5,"y":20.25}}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    let Target::ScreenPoint(p2) = dict.target else {
        panic!("expected point target");
    };
    assert_eq!(p2.x, 10.5);
    assert_eq!(p2.y, 20.25);
}

#[test]
fn test_opens_window_flag_is_accepted_and_decoded() {
    let GuideDecision::Step(step) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"open preferences","target":"b1","opens_window":true}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    assert!(step.opens_window);

    let GuideDecision::Step(plain) =
        RuntimeGuidePlanner::parse_next_step(r#"{"step":{"instruction":"click Tags","target":"b1"}}"#, &observation())
            .unwrap()
    else {
        panic!("expected step decision");
    };
    assert!(!plain.opens_window);
}

#[test]
fn test_opens_window_rejects_non_boolean() {
    let result = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"open preferences","target":"b1","opens_window":"yes"}}"#,
        &observation(),
    );
    assert!(is_malformed(result.clone()), "expected malformedResponse, got {result:?}");
}

#[test]
fn test_postcondition_is_accepted_and_decoded() {
    let GuideDecision::Step(step) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"click Open","target":"b1","post":{"exists":"b2"}}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    assert_eq!(step.postcondition, Some(Postcondition::exists("b2")));

    let GuideDecision::Step(labelled) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"save","target":"b1","post":{"label":"b1","equals":"Saved"}}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    assert_eq!(labelled.postcondition, Some(Postcondition::label_equals("b1", "Saved")));

    let GuideDecision::Step(titled) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"open prefs","target":"b1","post":{"window_title":"Preferences"}}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    assert_eq!(titled.postcondition, Some(Postcondition::WindowTitleEquals("Preferences".into())));
}

#[test]
fn test_postcondition_drops_ungrounded_element_i_ds() {
    for text in [
        r#"{"step":{"instruction":"click","target":"b1","post":{"absent":"nope"}}}"#,
        r#"{"step":{"instruction":"click","target":"b1","post":{"label":"nope","equals":"X"}}}"#,
    ] {
        let GuideDecision::Step(step) = RuntimeGuidePlanner::parse_next_step(text, &observation()).unwrap() else {
            panic!("expected step decision");
        };
        assert_eq!(step.postcondition, None);
    }
    let result = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"click","target":"b1","post":{"exists":123}}}"#,
        &observation(),
    );
    assert!(is_malformed(result.clone()), "expected malformedResponse, got {result:?}");
}

#[test]
fn test_an_id_copied_with_its_list_brackets_still_grounds() {
    let GuideDecision::Step(step) = RuntimeGuidePlanner::parse_next_step(
        r#"{"step":{"instruction":"click","target":"[b1]","post":{"label":"[b1]","equals":"Saved"}}}"#,
        &observation(),
    )
    .unwrap() else {
        panic!("expected step decision");
    };
    assert_eq!(step.target, Target::ax("b1"));
    assert_eq!(step.postcondition, Some(Postcondition::label_equals("b1", "Saved")));
}

#[test]
fn test_blocked_outcome_returns_blocked_decision() {
    let decision =
        RuntimeGuidePlanner::parse_next_step(r#"{"blocked":"no matching control is visible"}"#, &observation())
            .unwrap();
    assert_eq!(decision, GuideDecision::Blocked { reason: "no matching control is visible".into() });
}

#[test]
fn test_json_keys_are_scoped_to_their_own_object_and_strings_stay_opaque() {
    let object = RuntimeGuidePlanner::strict_json_object(
        r#"{"items":[{"key":"escaped quote: \" and colon: : and braces: {}"},{"key":"backslash: \\"}]}"#,
    )
    .unwrap();
    let items = object["items"].as_array().unwrap();
    assert!(items.iter().all(|item| item.as_object().is_some_and(|o| o.values().all(|v| v.is_string()))));
    assert_eq!(items.len(), 2);
    let padded = " ".repeat(65_537) + r#"{"done":true}"#;
    assert!(RuntimeGuidePlanner::strict_json_object(&padded).is_err());
}

#[test]
fn test_needs_input_schema_is_accepted() {
    let decision = RuntimeGuidePlanner::parse_next_step(
        r#"{"needs_input":{"prompt":"Which file should I rename?","choices":["a.txt","b.txt"]}}"#,
        &observation(),
    )
    .unwrap();
    assert_eq!(
        decision,
        GuideDecision::NeedsInput {
            prompt: "Which file should I rename?".into(),
            choices: vec!["a.txt".into(), "b.txt".into()],
        }
    );
}

struct FixedObserver {
    observation: GuideObservation,
}

impl GuideObserving for FixedObserver {
    fn observe(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        let observation = self.observation.clone();
        Box::pin(async move { Ok(observation) })
    }
}

#[tokio::test]
async fn test_engine_surfaces_blocked_planner_outcome() {
    let planner = planner(r#"{"blocked":"nothing on screen advances this"}"#);
    let observer = FixedObserver { observation: observation() };
    let engine = GuideEngine::new(Arc::new(planner), Arc::new(observer));
    match engine.start("g", None, GuideContext::empty()).await {
        Err(GuideError::Planner(GuidePlannerError::Blocked(reason))) => {
            assert_eq!(reason, "nothing on screen advances this");
        }
        other => panic!("expected blocked, got {other:?}"),
    }
    assert_ne!(engine.phase(), Phase::Finished);
}
