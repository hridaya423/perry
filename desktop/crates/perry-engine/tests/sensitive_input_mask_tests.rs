use perry_core::action_policy::{ActionId, ApprovalScope, IdempotencyPolicy};
use perry_core::task_id::TaskId;
use perry_engine::tasks::routine_run::masking_sensitive_inputs;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, Role};
use perry_runtimes::execution_plan::{
    ComputerCommand, DEFAULT_ACTION_TIMEOUT, ExecutableAction, ExecutionPlan, Operation, Postcondition, Selector,
    WindowIdentity,
};

fn plan(actions: Vec<ExecutableAction>) -> ExecutionPlan {
    let scopes: Vec<_> = actions.iter().flat_map(|action| action.operation.required_scopes()).collect();
    ExecutionPlan::new(TaskId::new("task"), "goal", actions, scopes).unwrap()
}

fn computer_action(summary: &str, command: ComputerCommand) -> ExecutableAction {
    ExecutableAction::create(
        ActionId::new(summary),
        summary.into(),
        DEFAULT_ACTION_TIMEOUT,
        ApprovalScope::Action,
        IdempotencyPolicy::NonIdempotent,
        Operation::Computer { window: WindowIdentity::new("com.example.Editor", 4242, 1001, 7), command },
        Postcondition::VisualChange { baseline_sha256: "a".repeat(64) },
    )
    .unwrap()
}

fn frame(x: f64, y: f64, width: f64, height: f64) -> AXElementFrame {
    AXElementFrame { x, y, width, height }
}

fn element(id: &str, role: Role, label: &str, frame: AXElementFrame, sensitivity: Option<AXSensitivity>) -> AXElement {
    let mut element = AXElement::new(id, role, Some(label), frame, true);
    if let Some(sensitivity) = sensitivity {
        element.sensitivity = sensitivity;
    }
    element
}

fn summaries(plan: &ExecutionPlan) -> Vec<String> {
    plan.actions().iter().map(|action| action.summary.clone()).collect()
}

fn type_text(text: &str, target: Selector) -> ComputerCommand {
    ComputerCommand::TypeText { text: text.into(), target }
}

fn ax(id: &str) -> Selector {
    Selector::AccessibilityId(id.into())
}

#[test]
fn test_secure_fields_are_masked() {
    let plan = plan(vec![computer_action("Type password", type_text("hunter2", ax("ax-secret")))]);
    let elements =
        [element("ax-secret", Role::TextField, "Password", frame(1.0, 2.0, 3.0, 4.0), Some(AXSensitivity::Secure))];

    let masked = masking_sensitive_inputs(&plan, &elements).unwrap();

    assert_eq!(summaries(&masked), vec!["Enter sensitive input"]);
    assert_eq!(
        masked.actions().iter().map(|action| &action.operation).collect::<Vec<_>>(),
        plan.actions().iter().map(|action| &action.operation).collect::<Vec<_>>()
    );
    assert_eq!(masked.plan_id(), plan.plan_id());
    assert_eq!(masked.task_id(), plan.task_id());
}

#[test]
fn test_only_typing_into_an_unknown_field_is_masked_not_a_click() {
    let plan = plan(vec![
        computer_action("Click Save", ComputerCommand::Click(ax("ax-save"))),
        computer_action("Type note", type_text("hello", ax("ax-note"))),
    ]);
    let elements = [
        element("ax-save", Role::Button, "Save", frame(0.0, 0.0, 10.0, 10.0), None),
        element("ax-note", Role::TextField, "Note", frame(0.0, 20.0, 10.0, 10.0), None),
    ];

    let masked = masking_sensitive_inputs(&plan, &elements).unwrap();

    assert_eq!(summaries(&masked), vec!["Click Save", "Enter sensitive input"]);
}

#[test]
fn test_ordinary_targets_are_not_masked() {
    let plan = plan(vec![computer_action("Click Save", ComputerCommand::Click(ax("ax-save")))]);

    let masked = masking_sensitive_inputs(
        &plan,
        &[element("ax-save", Role::Button, "ax-save", frame(0.0, 0.0, 10.0, 10.0), Some(AXSensitivity::Ordinary))],
    )
    .unwrap();

    assert_eq!(summaries(&masked), summaries(&plan));
}

#[test]
fn test_pixel_targets_and_missing_elements_are_not_masked() {
    let plan = plan(vec![
        computer_action("Type pixel", type_text("x", Selector::WindowPixels { x: 1.0, y: 1.0 })),
        computer_action("Type missing", type_text("x", ax("ax-gone"))),
    ]);

    let masked = masking_sensitive_inputs(&plan, &[]).unwrap();

    assert_eq!(summaries(&masked), vec!["Type pixel", "Type missing"]);
}
