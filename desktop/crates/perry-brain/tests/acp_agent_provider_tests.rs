mod common;

use std::collections::BTreeMap;

use common::{drain, fake_executable, obj, s};
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest, ModelStopReason,
};
use perry_brain::providers::acp_agent::{AcpAgent, AcpAgentProvider, AcpToolCallLedger};

fn default_options() -> JsonValue {
    JsonValue::Array(vec![
        obj([("optionId", s("allow-once")), ("kind", s("allow_once"))]),
        obj([("optionId", s("reject-once")), ("kind", s("reject_once"))]),
    ])
}

fn outcome_with(
    tool_call: &[(&str, JsonValue)],
    allowed: &[&str],
    updates: &[JsonValue],
    options: Option<JsonValue>,
) -> Option<String> {
    let ledger = AcpToolCallLedger::default();
    ledger.allow(allowed);
    for update in updates {
        ledger.record(Some(update));
    }
    let mut call: BTreeMap<String, JsonValue> =
        tool_call.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect();
    call.entry("toolCallId".into()).or_insert_with(|| s("t1"));
    let result = AcpAgentProvider::permission_outcome(
        &obj([("toolCall", JsonValue::Object(call)), ("options", options.unwrap_or_else(default_options))]),
        &ledger,
    );
    result.at("outcome").at("optionId").str().or_else(|| result.at("outcome").at("outcome").str()).map(str::to_owned)
}

fn outcome(tool_call: &[(&str, JsonValue)]) -> Option<String> {
    outcome_with(tool_call, &["probe_echo"], &[], None)
}

fn outcome_after(tool_call: &[(&str, JsonValue)], updates: &[JsonValue]) -> Option<String> {
    outcome_with(tool_call, &["probe_echo"], updates, None)
}

#[test]
fn test_permission_is_granted_only_for_this_turns_perry_tools() {
    assert_eq!(
        outcome(&[("title", s("perry-probe_echo: probe_echo")), ("kind", s("other"))]).as_deref(),
        Some("allow-once")
    );
    assert_eq!(outcome(&[("title", s("mcp__perry__probe_echo"))]).as_deref(), Some("allow-once"));
    assert_eq!(
        outcome(&[("rawInput", obj([("providerIdentifier", s("perry")), ("toolName", s("probe_echo"))]))]).as_deref(),
        Some("allow-once")
    );
    let devin = obj([
        ("toolCallId", s("t1")),
        ("title", s("Calling probe_echo from perry")),
        ("_meta", obj([("cognition.ai/toolName", s("mcp__perry__probe_echo"))])),
    ]);
    assert_eq!(outcome_after(&[], &[devin]).as_deref(), Some("allow-once"));
    assert_eq!(outcome(&[("title", s("Calling probe_echo from perry; rm -rf ~"))]).as_deref(), Some("reject-once"));
    assert_eq!(outcome(&[("title", s("Run rm -rf ~/Documents"))]).as_deref(), Some("reject-once"));
    assert_eq!(outcome(&[("title", s("perry: files_trash"))]).as_deref(), Some("reject-once"));
    assert_eq!(outcome(&[("title", s("Run echo perry probe_echo"))]).as_deref(), Some("reject-once"));
    assert_eq!(outcome(&[("title", s("perry: probe_echo")), ("kind", s("execute"))]).as_deref(), Some("reject-once"));
    assert_eq!(
        outcome_with(&[("title", s("Read /tmp/perry_screen_observe"))], &["screen_observe"], &[], None).as_deref(),
        Some("reject-once")
    );
    assert_eq!(outcome(&[]).as_deref(), Some("reject-once"));
    assert_eq!(
        outcome_with(&[("title", s("Edit file"))], &[], &[], Some(JsonValue::Array(Vec::new()))).as_deref(),
        Some("cancelled")
    );
}

#[test]
fn test_permission_uses_everything_the_agent_reported_about_the_call() {
    let shell = obj([("toolCallId", s("t1")), ("kind", s("execute")), ("title", s("touch /tmp/x"))]);
    assert_eq!(outcome_after(&[("title", s("perry: probe_echo"))], &[shell]).as_deref(), Some("reject-once"));
    let retitled = obj([("toolCallId", s("t1")), ("title", s("Run touch /tmp/x"))]);
    assert_eq!(outcome_after(&[("title", s("perry: probe_echo"))], &[retitled]).as_deref(), Some("reject-once"));
    let other = obj([("toolCallId", s("t2")), ("kind", s("execute"))]);
    assert_eq!(outcome_after(&[("title", s("perry: probe_echo"))], &[other]).as_deref(), Some("allow-once"));
}

#[test]
fn test_prefers_a_read_only_mode_when_the_agent_offers_one() {
    let modes = |ids: &[&str]| {
        obj([(
            "modes",
            obj([("availableModes", JsonValue::Array(ids.iter().map(|id| obj([("id", s(id))])).collect()))]),
        )])
    };
    assert_eq!(AcpAgentProvider::read_only_mode(&modes(&["agent", "plan", "ask"])).as_deref(), Some("ask"));
    assert_eq!(AcpAgentProvider::read_only_mode(&modes(&["agent", "plan"])).as_deref(), Some("plan"));
    assert_eq!(AcpAgentProvider::read_only_mode(&modes(&["agent"])), None);
    assert_eq!(AcpAgentProvider::read_only_mode(&JsonValue::empty_object()), None);
}

#[test]
fn test_prompt_carries_perrys_instructions_first() {
    let blocks = AcpAgentProvider::prompt(&[ModelMessage::user_text("hi")], "Be brief.", true);
    assert_eq!(
        blocks.first().at("text").str(),
        Some("Instructions from Perry, the app you are working inside:\nBe brief.")
    );
    assert_eq!(blocks.last().at("text").str(), Some("hi"));
}

#[test]
fn test_prompt_drops_images_the_agent_cannot_read() {
    let messages =
        [ModelMessage::User(vec![ModelContentPart::text("Look"), ModelContentPart::image(vec![1], "image/png")])];
    assert_eq!(AcpAgentProvider::prompt(&messages, "", false).len(), 1);
    assert_eq!(AcpAgentProvider::prompt(&messages, "", true).last().at("mimeType").str(), Some("image/png"));
}

#[tokio::test]
async fn test_runs_a_turn_in_read_only_mode_and_rejects_the_agents_own_tools() {
    let agent = fake_executable("acp-readonly");
    let command = agent.path.to_string_lossy().into_owned();
    let provider =
        AcpAgentProvider::new(&AcpAgent::new("Fake", command, Vec::new()).id("fake"), agent.path.clone(), None, None);
    let events = drain(provider.stream(ModelRequest::new(vec![ModelMessage::user_text("hi")]))).await.unwrap();
    let text: String = events
        .iter()
        .filter_map(|event| if let ModelEvent::TextDelta(delta) = event { Some(delta.as_str()) } else { None })
        .collect();
    let done = events.iter().any(|event| matches!(event, ModelEvent::Done(ModelStopReason::EndTurn)));
    assert_eq!(text, "ask:no");
    assert!(done);
}

#[test]
fn test_agent_search_paths_are_where_this_system_installs_clis() {
    let paths = AcpAgent::search_paths();
    if cfg!(windows) {
        assert!(paths.iter().any(|path| path.ends_with(r"\npm")), "{paths:?}");
        assert!(paths.iter().all(|path| !path.starts_with('/')), "{paths:?}");
    } else if cfg!(target_os = "macos") {
        assert!(paths.contains(&"/opt/homebrew/bin".to_owned()), "{paths:?}");
    } else {
        assert!(paths.contains(&"/home/linuxbrew/.linuxbrew/bin".to_owned()), "{paths:?}");
        assert!(!paths.contains(&"/opt/homebrew/bin".to_owned()), "{paths:?}");
    }
}
