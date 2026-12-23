use perry_brain::geometry::CgRect;
use perry_engine::agent::observations::observed_elements;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;

#[test]
fn test_secure_elements_are_filtered_out() {
    let mut password = AXElement::new(
        "e2",
        Role::TextField,
        Some("Password"),
        AXElementFrame { x: 10.0, y: 60.0, width: 200.0, height: 30.0 },
        true,
    );
    password.sensitivity = AXSensitivity::Secure;
    let observation = GuideObservation::new(AXSnapshot::new(
        "com.example",
        "Main",
        vec![
            AXElement::new(
                "e1",
                Role::Button,
                Some("Save"),
                AXElementFrame { x: 10.0, y: 20.0, width: 80.0, height: 30.0 },
                true,
            ),
            password,
        ],
    ))
    .identified(None, Some(42), None);
    let elements = observed_elements(&observation);
    assert_eq!(elements.iter().map(|element| element.id.as_str()).collect::<Vec<_>>(), ["e1"]);
    assert_eq!(elements.first().map(|element| element.window_id), Some(42));
    assert_eq!(elements.first().map(|element| element.frame), Some(CgRect::new(10.0, 20.0, 80.0, 30.0)));
}
