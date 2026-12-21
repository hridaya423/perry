use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Role};
use perry_guide::guide_plan::{GuideStep, Target};
use perry_guide::guide_support::EverythingViewBuilder;

fn button(id: &str, x: f64, label: Option<&str>) -> AXElement {
    AXElement::new(id, Role::Button, label, AXElementFrame::new(x, 40.0, 90.0, 30.0), true)
}

#[test]
fn test_everything_view_builds_numbered_markers() {
    let snapshot = AXSnapshot::new(
        "com.apple.finder",
        "Desktop",
        vec![button("a", 0.0, Some("First")), button("b", 200.0, Some("Second"))],
    );
    let steps = [GuideStep::new("this one First", Target::ax("a")), GuideStep::new("next one Second", Target::ax("b"))];

    let view_plan = EverythingViewBuilder::build(&steps, &snapshot);

    assert!(view_plan.is_some());
    let markers = &view_plan.as_ref().unwrap().markers;
    assert_eq!(markers.iter().map(|m| m.number).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[1].position.x, 245.0);
}

#[test]
fn test_everything_view_skips_missing_targets_and_verbal_steps() {
    let snapshot = AXSnapshot::new("x", "W", vec![button("exists", 10.0, None)]);
    let steps = [
        GuideStep::new("gone", Target::ax("missing")),
        GuideStep::new("just words", Target::VerbalOnly),
        GuideStep::new("real one", Target::ax("exists")),
    ];

    let view_plan = EverythingViewBuilder::build(&steps, &snapshot);
    assert_eq!(view_plan.map(|plan| plan.markers.len()), Some(1));
}

#[test]
fn test_everything_view_nil_when_nothing_drawable() {
    let snapshot = AXSnapshot::new("x", "W", vec![]);
    let steps = [GuideStep::new("words", Target::VerbalOnly)];
    assert!(EverythingViewBuilder::build(&steps, &snapshot).is_none());
}
