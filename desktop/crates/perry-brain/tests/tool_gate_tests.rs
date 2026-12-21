use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::{ToolRejection, ToolSurface, tool_gate};

fn call(name: &str, id: &str) -> ToolCall {
    ToolCall::new(id, name, JsonValue::empty_object())
}

fn spec(name: &str) -> ToolSpec {
    ToolSpec::new(name, "", JsonValue::empty_object())
}

#[test]
fn test_talk_can_act_when_asked() {
    assert!(tool_gate::check(&call("ui.click", "c1"), ToolSurface::Talk).is_none());
    assert!(tool_gate::check(&call("app.launch", "c1"), ToolSurface::Talk).is_none());
}

#[test]
fn test_ui_click_rejected_on_guide() {
    let rejection = tool_gate::check(&call("ui.click", "c9"), ToolSurface::Guide);
    assert_eq!(rejection, Some(ToolRejection::new("c9", "ui.click", ToolSurface::Guide)));
}

#[test]
fn test_ring_allowed_on_talk() {
    assert!(tool_gate::allows("ring", ToolSurface::Talk));
    assert!(tool_gate::check(&call("ring", "c1"), ToolSurface::Talk).is_none());
}

#[test]
fn test_observe_tool_allowed_on_talk() {
    assert!(tool_gate::allows("screen.observe", ToolSurface::Talk));
}

#[test]
fn test_ui_click_allowed_on_agent() {
    assert!(tool_gate::allows("ui.click", ToolSurface::Agent));
    assert!(tool_gate::check(&call("ui.click", "c1"), ToolSurface::Agent).is_none());
}

#[test]
fn test_filter_strips_act_tools_for_guide() {
    let specs = [spec("screen.observe"), spec("ui.click"), spec("ring"), spec("files.delete")];
    assert_eq!(
        tool_gate::filter(&specs, ToolSurface::Guide).iter().map(|spec| spec.name.as_str()).collect::<Vec<_>>(),
        ["screen.observe", "ring"]
    );
    assert_eq!(tool_gate::filter(&specs, ToolSurface::Talk).len(), 4);
    assert_eq!(tool_gate::filter(&specs, ToolSurface::Agent).len(), 4);
}

#[test]
fn test_talk_is_offered_every_agent_tool() {
    let agent_only = ToolSpec::new("app.launch", "", JsonValue::empty_object()).surfaces(&[ToolSurface::Agent]);
    assert!(agent_only.is_offered(ToolSurface::Talk));
    assert!(!agent_only.is_offered(ToolSurface::Guide));
    assert!(!agent_only.is_offered(ToolSurface::Suggestions));
}

#[test]
fn test_files_delete_rejected_on_guide() {
    let rejection = tool_gate::check(&call("files.delete", "c7"), ToolSurface::Guide);
    assert_eq!(rejection, Some(ToolRejection::new("c7", "files.delete", ToolSurface::Guide)));
}
