# Run controls model (port)

`RunControls.tla` models Pause, Resume and Stop in the Rust foreground controller, for both
paths (`path` is `"agent"` or `"routine"` in `Init`). `check.sh` runs TLC 1.7.4 (jar pinned by
SHA-256) once for all six invariants. On a failure or known violation, it checks each rule separately.
It needs a JDK. On the Mac mini put `/opt/homebrew/opt/openjdk/bin`
on `PATH`. Evidence: `build/evidence/verification/run-controls/` (853 states, `MaxActions = 3`, 2026-11-12); breaks that restore the pre-fix order and recording, each violating `NoPhantomStep`: `build/evidence/verification/run-controls-phantom-breaks/`; one scratch break per invariant,
each reported as `CHANGED`: `build/evidence/verification/run-controls-breaks/`.

| Invariant | Meaning |
|---|---|
| `PauseReachesLoop` | Once the target exists and its run has begun, a pressed Pause is on the target. |
| `StopReachesRun` | The same for Stop. |
| `NoAdmissionWhilePaused` | No action is admitted while the last press was Pause. |
| `ReportCountsEveryAction` | The report holds at least every action that ran. |
| `NoPhantomStep` | The report holds no step whose action never ran (audit B, finding 2). |
| `StopIsHonest` | A stopped task is never reported as completed. |

| Model action | Rust |
|---|---|
| `Init` (`presented` for a routine) | `ForegroundTaskController::present_run_start` creates the `RunControl` (`tasks/foreground.rs`) |
| `AgentRunPresented` | `execute_agent_run`: `present_run_start`, then `set_execution_phase(Running)` |
| `AttachAgentLoop` | `execute_agent_run`: `coordinator.run`, then `RunControl::attach(RunTarget::Agent)` |
| `AttachSupervisor` | `run_routine`: `RunControl::attach(RunTarget::Supervisor)` (`tasks/routine_run.rs`) |
| `SupervisorRunResets` | `DoSupervisor::run` clears `pause_requested` and `cancel_requested` (perry-runtimes) |
| `PlannedAppliesIntents` | `handle_do_event(DoEvent::Planned)` calls `RunControl::apply_intents` |
| `SupervisorStarts` | `handle_do_event(DoEvent::Started)`: Running, then Paused if `pause_intent` |
| `AdmitAction` | Routine: the second `DoSupervisor::wait_for_step_boundary`, after the approval card, `reserve` and the grant, with nothing that can refuse the action after it. Agent: `AgentLoop::execute_tool` admits under the gate and sends `ToolCallStarted` in the same step |
| `AnnounceAction` | Routine: `TypedDoEvent::ActionStarted`, emitted after admission; a Pause or Stop may land in between |
| `ActionRuns` | Routine: `DoSupervisor::execute_with_timeout` polls the executor once with a token no Stop has reached, then registers it as `in_flight` for Stop. Agent: the tool host runs the tool and the loop sends `ToolCallFinished` |
| `ToolRefusedAtCard` | Agent: the tool host returns `Cancelled`, `ApprovalDenied`, `ConfirmationRequired` (or another refusal) without running the tool |
| `MainHandlesEvent` | Routine: `handle_typed_do_event(ActionStarted)` records the step. Agent: the `ToolCallFinished` arm records it unless `refused_before_running` (`tasks/foreground.rs`) |
| `RunEnds` | `DoSupervisor::run` returns; agent `RunEvents::to_end` returns |
| `UserPauses`, `UserResumes` | `ForegroundTaskController::{pause, resume}` → `RunControl::{pause, resume}` → `DoSupervisor::control` or `AgentCoordinator::{pause, resume}` |
| `UserStops` | `ForegroundTaskController::{cancel, cancel_active_supervisor}` → `SessionController::request_stop`, `RunControl::stop` |
| `BeginFinalization`, `CommitFinalization`, `Report` | `finalize_task` → `SessionController::begin_finalization`, `ExecutionFinalizer::finalize`, `report` |
