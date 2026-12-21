#![allow(dead_code)]

use perry_core::date::Date;
use perry_engine::session::controller::{
    AskSessionState, ExecutionLifecycle, ExecutionParts, ExecutionSessionState, GuideSessionState,
    IllegalSessionTransitionError, SessionController, SessionState, TransitionResult,
};
use uuid::Uuid;

pub fn started_at() -> Date {
    Date::from_unix(1_700_000_000.0)
}

pub const TASK_ID: Uuid = Uuid::from_u128(1);
pub const GUIDE_ID: Uuid = Uuid::from_u128(2);

fn invoking_attempt_id(controller: &SessionController) -> TransitionResult<Uuid> {
    match controller.state() {
        SessionState::Invoking(invocation) => Ok(invocation.id),
        state => {
            Err(IllegalSessionTransitionError { state: Box::new(state.clone()), operation: "start invocation".into() })
        }
    }
}

pub fn start_guide(controller: &mut SessionController, guide: GuideSessionState) -> TransitionResult {
    let id = invoking_attempt_id(controller)?;
    controller.start_guide(guide, id)
}

pub fn start_execution(controller: &mut SessionController, execution: ExecutionSessionState) -> TransitionResult {
    let id = invoking_attempt_id(controller)?;
    controller.start_execution(execution, id)
}

pub fn start_ask(controller: &mut SessionController, ask: AskSessionState) -> TransitionResult {
    let id = invoking_attempt_id(controller)?;
    controller.start_ask(ask, id)
}

pub fn wake(controller: &mut SessionController) -> TransitionResult {
    controller.wake(started_at(), Uuid::new_v4())
}

pub fn make_execution_with(
    task_id: Uuid,
    goal: &str,
    workspace: &str,
    lifecycle: ExecutionLifecycle,
) -> ExecutionSessionState {
    ExecutionSessionState::new(ExecutionParts::new(
        task_id,
        goal,
        started_at(),
        Some("com.apple.finder".into()),
        workspace,
        lifecycle,
    ))
}

pub fn make_execution(lifecycle: ExecutionLifecycle) -> ExecutionSessionState {
    make_execution_with(TASK_ID, "Rename the selected file", "/tmp/perry-session-controller-tests", lifecycle)
}
