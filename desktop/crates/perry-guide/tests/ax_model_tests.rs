use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Role};
use perry_guide::codable::{compact, decode_data};
use perry_guide::guide_plan::{GuideObservation, GuidePostcondition, GuideStep, Target};

fn element(id: &str, role: Role, label: Option<&str>, frame: AXElementFrame) -> AXElement {
    AXElement::new(id, role, label, frame, true)
}

fn default_frame() -> AXElementFrame {
    AXElementFrame::new(10.0, 10.0, 80.0, 24.0)
}

#[test]
fn test_snapshot_round_trips_through_codable() {
    let snapshot = AXSnapshot::new(
        "com.apple.finder",
        "Desktop",
        vec![element("btn-1", Role::Button, Some("New Folder"), default_frame())],
    );
    let data = compact(&snapshot.to_json());
    let decoded: AXSnapshot = decode_data(&data).unwrap();
    assert_eq!(decoded, snapshot);
}

#[test]
fn test_actionable_filtering() {
    let inert =
        AXElement::new("text-1", Role::StaticText, Some("Title"), AXElementFrame::new(0.0, 0.0, 40.0, 12.0), false);
    let snapshot = AXSnapshot::new(
        "com.apple.finder",
        "Desktop",
        vec![element("btn-1", Role::Button, None, default_frame()), inert],
    );
    let ids: Vec<&str> = snapshot.actionable_elements().iter().map(|e| e.stable_id.as_str()).collect();
    assert_eq!(ids, ["btn-1"]);
}

#[test]
fn test_missing_sensitivity_decodes_as_unknown() {
    let json = r#"{"stableID":"f1","role":"textField","label":"Name","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true}"#;
    let decoded: AXElement = decode_data(json.as_bytes()).unwrap();
    assert_eq!(decoded.sensitivity, AXSensitivity::Unknown);
    assert_eq!(decoded.value, None);
    assert_eq!(decoded.raw_role, None);
    assert_eq!(decoded.subrole, None);
}

#[test]
fn test_unrecognized_sensitivity_decodes_as_unknown() {
    let json = r#"{"stableID":"f1","role":"textField","label":null,"frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"totally-fine"}"#;
    let decoded: AXElement = decode_data(json.as_bytes()).unwrap();
    assert_eq!(decoded.sensitivity, AXSensitivity::Unknown);
}

#[test]
fn test_value_stays_separate_from_label() {
    let field =
        AXElement::new("f1", Role::TextField, Some("Username"), AXElementFrame::new(0.0, 0.0, 100.0, 24.0), true)
            .with_value(Some("alice"), AXSensitivity::Ordinary);
    let decoded: AXElement = decode_data(&compact(&field.to_json())).unwrap();
    assert_eq!(decoded.label.as_deref(), Some("Username"));
    assert_eq!(decoded.value.as_deref(), Some("alice"));
    assert_eq!(decoded.sensitivity, AXSensitivity::Ordinary);
    assert_eq!(decoded, field);
}

#[test]
fn test_sensitive_and_unknown_values_are_discarded_before_encoding() {
    for sensitivity in [AXSensitivity::Secure, AXSensitivity::Unknown] {
        let field =
            AXElement::new("f1", Role::TextField, Some("Input"), AXElementFrame::new(0.0, 0.0, 100.0, 24.0), true)
                .with_value(Some("private-sentinel"), sensitivity);
        assert_eq!(field.value, None);
        assert!(!String::from_utf8(compact(&field.to_json())).unwrap().contains("private-sentinel"));
        let json = format!(
            r#"{{"stableID":"f1","role":"textField","label":"Input","value":"private-sentinel","frame":{{"x":0,"y":0,"width":100,"height":24}},"isActionable":true,"sensitivity":"{}"}}"#,
            sensitivity.raw_value()
        );
        let decoded: AXElement = decode_data(json.as_bytes()).unwrap();
        assert_eq!(decoded.value, None);
        assert!(!String::from_utf8(compact(&decoded.to_json())).unwrap().contains("private-sentinel"));
    }
}

#[test]
fn test_observation_carries_explicit_id() {
    let snapshot = AXSnapshot::new("x", "w", vec![]);
    let driver_bound = GuideObservation::new(snapshot.clone()).with_observation_id("snapshot-7");
    assert_eq!(driver_bound.observation_id, "snapshot-7");
    let generated = GuideObservation::new(snapshot.clone());
    assert!(!generated.observation_id.is_empty());
    assert_ne!(generated.observation_id, GuideObservation::new(snapshot).observation_id);
}

#[test]
fn test_a_step_follows_its_control_into_the_next_read_even_when_indexes_shift() {
    let earlier = AXSnapshot::new(
        "com.apple.systempreferences",
        "General",
        vec![
            element("s00000001:12", Role::Button, Some("Appearance"), AXElementFrame::new(10.0, 200.0, 180.0, 24.0)),
            element(
                "s00000001:13",
                Role::Button,
                Some("Desktop & Dock"),
                AXElementFrame::new(10.0, 224.0, 180.0, 24.0),
            ),
            element("s00000001:14", Role::Button, Some("Play"), AXElementFrame::new(300.0, 40.0, 40.0, 20.0)),
        ],
    );
    let later = AXSnapshot::new(
        "com.apple.systempreferences",
        "Appearance",
        vec![
            element("s00000002:12", Role::Button, Some("Dark"), AXElementFrame::new(400.0, 120.0, 60.0, 40.0)),
            element("s00000002:13", Role::Button, Some("Appearance"), AXElementFrame::new(10.0, 200.0, 180.0, 24.0)),
            element("s00000002:15", Role::Button, Some("Pause"), AXElementFrame::new(300.0, 40.0, 40.0, 20.0)),
        ],
    );
    let step = GuideStep::new("Click Appearance", Target::ax("s00000001:12"))
        .with_postcondition(GuidePostcondition::absent("s00000001:13"));

    let moved = step.rebound(&earlier, &later);
    assert_eq!(moved.target, Target::ax("s00000002:13"));
    assert!(moved.postcondition.as_ref().unwrap().is_satisfied(&later));
    assert!(later.element("s00000001:12").is_none());
    assert!(GuidePostcondition::label_equals("s00000001:14", "Pause").rebound(&earlier, &later).is_satisfied(&later));
    assert!(!GuidePostcondition::exists("s00000001:13").rebound(&earlier, &later).is_satisfied(&later));
}
