# Audit: phase 2, packages E3, E4 and E7

Audited 2026-11-12 against the working tree (uncommitted). Scope: E3 (agent coordinator, app tools, browser lane), E4 (foreground tasks and run controls), E7 (Talk). Swift: `App/`, `AppTests/`, `Packages/PerryBrain`, `Packages/PerryRuntimes`. Rust: `desktop/crates/perry-engine/src/{agent,browser,tasks,talk}`, `desktop/crates/perry-runtimes/src/do_supervisor.rs`, `desktop/verification/run-controls/`. Nothing in the repository was changed except this file, one line in `progress.md`, and evidence under `build/evidence/mutations/audit-b/`.

## Counts

| Item | Count |
|---|---|
| Swift tests mapped to E3, E4, E7 in `app-tests.tsv` | 130 (E3 40, E4 47, E7 43) |
| Swift tests compared with their Rust twin | 130 of 130 (all by script; 41 read in full by hand) |
| Rust twins missing | 0 |
| Weakened or substituted tests | 4 (see findings 5, 6, 10) |
| Swift sources compared by user-visible strings | 13 files; 0 strings missing that are not documented |
| Model runs (TLC 1.7.4, Mac mini) | 16 invariant checks over 3 specs |
| Pause and Stop traces the model does not cover | 7 |
| Mutations | 25 written; 21 run (A01-A08 Windows only, B01-B13 Linux only), 6 caught, 15 missed; C01-C04 not run |
| Claims judged | 10 (7 Stop and Pause defects, 3 named lines) plus owner decisions 1 and 7 |

## Method

- Test fidelity. `pairs.py` (session scratchpad) read `app-tests.tsv`, found every Swift `func test…` mapped to E3, E4 or E7, and located its Rust twin by the parity rule (file name plus test name, case and underscores ignored). `bodies.py` extracted each pair's body and listed every assertion line on both sides, plus Swift string literals absent from the Rust body. I read all 130 assertion lists, and read in full every pair where the counts or literals differed, every test that uses a fake, and every Stop, Pause or approval test (41 pairs).
- Real type or fake. I grepped every mapped Swift file for `ScreenWorkerService(` (the real worker service with a fake `agent-desktop` process) and every Rust twin for `FakeScreenWorker`/`FakeScreenWorkers`.
- Behavior fidelity. I read the Rust modules in scope against `ForegroundTaskController(.swift, +Routine.swift)`, `RunHandle.swift`, `SessionController.swift:486-520`, `AgentLoop.swift`, `ToolHost.swift`, `ToolApprovalPresenter.swift`, `IntentCardPresenter.swift`, `UITools.swift`, `ScreenTools.swift`, `AgentCoordinator.swift`, `TalkObservationCapture.swift` and `LocalTalkObserver.swift`, and compared every user-visible string literal longer than 18 characters by script (13 file pairs).
- Model. I ran `desktop/verification/run-controls/RunControls.tla` with its own config on the Mac mini (`ssh mac-mini`, TLC 1.7.4 jar with the pinned SHA-256 `936a2620…`, OpenJDK 27.0.1, in `/tmp/perry-audit-b-tla`, deleted afterwards), and two variants I wrote (below). Files and TLC output: `build/evidence/mutations/audit-b/model/`.
- Mutations. 25 patches, one removed check each, for `desktop/scripts/test-on-pc.sh --mutate perry-engine` in three groups (patches and index in `build/evidence/mutations/audit-b/patches/`). Stopped partway on the owner's direction; see Mutations.

## Findings, by severity

| # | Severity | What | Swift | Rust | Evidence | What a fix must prove |
|---|---|---|---|---|---|---|
| 1 | High | The routine path does not admit an action under the lock that holds Pause and Stop. `wait_for_step_boundary` checks the flags, releases the lock, then `emit_typed(ActionStarted)` waits for the main actor's ack, then a second `wait_for_step_boundary` runs in `perform`, then the action. Plan 5.3 required admission and `ActionStarted` under one lock; only `DoSupervisor::control` was added. A Pause or Stop in that gap is recorded after `ActionStarted`: the step is recorded as finished (in Paused or Stopping) although the second check then holds or refuses it. | `ForegroundTaskController+Routine.swift:243`, `SessionController.swift:494-498` | `perry-runtimes/src/do_supervisor.rs:361-377`, `:504-507`, `:644-664`; `perry-engine/src/tasks/routine_run.rs:56-65`, `:321-333` | Model variant `Split.tla` (the code's order: check, announce with ack, second check) violates `NoAdmissionWhilePaused` in 6 steps and the new `NoPhantomStep` in 12 steps. Trace T1 below. | A test that presses Stop (and one that presses Pause) on the main actor while the supervisor waits for the ack of `ActionStarted`, then asserts the action never ran and the report says "I didn’t change anything". Or move the announce inside the admission, as `AgentLoop` does, and rerun `Split.tla` with that order. |
| 2 | High | A stopped run reports a finished step that never ran. Stop pressed while an orange or red tool's approval card is up: `ToolCallStarted` was already recorded with `finished: true`, the tool host returns `Cancelled`, the card is withdrawn, and `recovery_summary` counts the recorded step: "I stopped: … I finished 1 of 1 steps and checked 0 of them. I didn’t touch the rest. Check what changed, then try again." Nothing changed. The same happens for a denied card followed by Stop, and for trace T1 on the routine path. Swift has the same over-count for the agent path (it records the started step while Running), so this is not new there, but the port's model does not forbid it: `ReportCountsEveryAction` only says `recorded >= ran`. The Mac model counted `toolCallFinished`, the port model counts starts, which is weaker in this direction. | `ForegroundTaskController.swift:340-353`; Mac model `AgentRunControls.tla` `MainRecordsStep` | `tasks/foreground.rs:597-609`; `tasks/finalizer.rs:151-169`; `perry-brain/src/tools/agent_loop.rs:380-406`, `tool_host.rs:208-245` | `Phantom.tla` (the port model plus `NoPhantomStep == phase = "reported" => recorded <= ran`): violated in 11 steps through `ActionCancelledBeforeEffect`. Trace T2. | A test: orange tool, Stop while the card shows, assert the report contains "I didn’t change anything" and no step. An invariant in the model that a step that never ran is not reported as done. |
| 3 | Medium | The port model is not run by anything but a manual command. Plan 5.4 says the checker "runs in `pc-run.sh` under WSL"; neither `pc-run.sh`, `test-on-pc.sh`, `scripts/ci.sh`, `scripts/test-all.sh` nor `.github/workflows/ci.yml` names `desktop/verification/run-controls`. Its only evidence is one run at 07:12 on 2026-11-12. | — | `desktop/verification/run-controls/check.sh`; `scripts/ci.sh:38` (Mac model only) | `grep -rn run-controls scripts desktop/scripts .github` finds only the Mac model. | The check runs in CI or `test-all.sh` and fails the build on `CHANGED`. |
| 4 | Medium | The port model omits paths the Rust code has: approval cards (agent and routine), `Ask` task questions, steer (spawned with `spawn_local`, despite the module doc "Nothing is spawned"), take over and continue, and the supervisor's own `Paused` emission. Its bound is `MaxActions = 2` (Mac: `MaxTools = 3`), and the whole state space is 323 states. The plan 5.4.2 breaks ("attach reading intents across an `.await`, Stop delivered by a spawned task") were not the ones run; the five recorded breaks each delete one guard in the model, not a design mistake. | `.claude/skills/verify-agent-run-controls/SKILL.md:66-72` | `tasks/run_control.rs:72-83`, `README.md` table | `build/evidence/verification/run-controls-breaks/*/BREAK.txt` | Model the approval card and the announce gap, raise the bound to 3, and show each plan 5.4.2 break prints `CHANGED`. |
| 5 | Medium | Six E4 twins of `AgentDesktopClientTests` drive `FakeScreenWorker` where Swift drove the real `ScreenWorkerService` with a fake `agent-desktop` process. What Swift checked and Rust drops: every action of one plan uses one driver session (`XCTAssertTrue(actions.allSatisfy { $0.last == sessionID })`), the press is aimed at window `w-1001`, the scroll at element `@snap-1:e2`, and window pixels (2,4)→(30,40) become screen points (11,12)→(25,30). The Rust test asserts the raw operation the router handed the fake, so the coordinate translation and window targeting are untested on this path. `progress.md` gives the reason "perry-engine tests cannot build perry-drivers' fake binary"; that reason is gone, since `screen_worker_process_tests.rs` now runs `perry-engine-drivers-fake`. | `AgentDesktopClientTests.swift:1354-1416`, `:1418-1456`, `:1458-1505` | `tests/agent_desktop_client_tests.rs:85-245` | Assertion lists in Method; Swift literals `--window-id`, `w-1001`, `@snap-1:e2`, `--from-xy=11,12`, `--to-xy=25,30` absent from Rust. | Port the three tests against `ScreenWorkerService` with `perry-engine-drivers-fake` and assert the same arguments. |
| 6 | Medium | `UIStepsSafetyTests` twins use `FakeScreenWorkers` where Swift used the real `ScreenWorkerService` and a shell `agent-desktop`. Swift's Stop-mid-batch test proves a real driver process stops pressing after cancel; the Rust one proves a semaphore-gated fake does. | `UIStepsSafetyTests.swift:8-120` | `tests/ui_steps_safety_tests.rs:25-109` | Read in full. | Run both tests through `ScreenWorkerService` with the engine's drivers fake. |
| 7 | Medium | A routine whose plan fails after `present_run_start` leaves the session in Executing (Starting) for good. `workspace_effects_plan(…)?` is the one `?` after presentation; the error returns through `perform`, which clears the run control and speaks, but nothing finalizes the session. Later starts get "Finish or stop the current session first." (`admit_start` → `begin_invoking_if_needed` is false for Executing), and the strip's Stop does nothing (`cancel` returns when `active_run` is `None`). `tasks::DIVERGENCES` claims the opposite for `ForegroundTaskController.swift:191`, and no test exists for that entry. Swift has the same stuck state. | `ForegroundTaskController+Routine.swift:79-95`, `ForegroundTaskController.swift:191-212` | `tasks/routine_run.rs:143-160`; `tasks/foreground.rs:426-447`, `:376-391`, `:814-816`; `session/controller.rs:559-568` | Read from code, not reproduced. | A test where `workspace_effects_plan` fails after presentation, then a second start is accepted and the strip Stop clears the session. |
| 8 | Medium | 15 of 21 safety checks this audit removed were not caught by any test: protected spatial window (A01), secure fields in `screen.observe` (A03), stale-run isolation on both paths (B01, B02, B04), Stop and one-task rules (B03, B05, B06), four verifier rules including workspace path containment (B07, B08, B10, B11), secure-field masking for clicks (B12), and two limits (A05, A06). | see Mutations | see Mutations | `audit-b/groupA-windows.md`, `audit-b/groupB-linux.md` | One test per survivor that fails with its patch applied, on both systems. |
| 9 | Low | E3's 23 mutations ran on a macOS scratch copy (`build/evidence/mutations/e3/README.md`: "run … on macOS scratch copy"), not through `test-on-pc.sh --mutate`. E4's and E7's ran on Windows only. No E3, E4 or E7 mutation has run on Linux. | — | `build/evidence/mutations/{e3,e4,e7}/` | READMEs and tables. | Rerun on both systems. This audit's runs also covered one system per group (see Mutations). |
| 10 | Low | `test_discarded_guide_input_cannot_reach_its_operation` accepts a missing thread; Swift's `XCTAssertTrue(saved?.turns.isEmpty == true)` fails when the thread is gone. | `AgentCoordinatorTests.swift:125-147` | `tests/agent_coordinator_tests.rs:262-263` | `saved.as_ref().is_none_or(…)` | Assert the thread exists with no turns, or record the difference. |
| 11 | Low | `DocumentTools` (`document.read`) has no test in perry-engine at all: not its 20,000-character cap, not the negative `maxChars` clamp the port added for a Swift crash (`DocumentTools.swift:42`). | `DocumentTools.swift:42` | `agent/tools/document.rs:78-82`, `:113-115` | `grep -l "document.read\|DocumentTools" tests/*.rs` is empty; mutation A06. | A test for the cap and for a negative `maxChars`. |
| 12 | Low | Pause pressed while a tool's approval card is up does not hold that tool: the tool was admitted (`ToolCallStarted`) before the card, so Approve runs it while the strip says Paused. On the routine path a Pause during an approval card is dropped entirely, because the session refuses Paused from AwaitingApproval and `pause()` returns before recording the intent. Both match Swift; neither is in either model. | `ForegroundTaskController.swift:431-436`, `AgentLoop.swift:270-279` | `tasks/foreground.rs:717-726`; `agent_loop.rs:380-406` | Traces T3, T4. | Decide whether Pause withdraws or holds a pending card; model it. |
| 13 | Low | `RunControl`'s module doc says "Nothing is spawned", but `steer` on a supervisor spawns `supervisor.steer` with `spawn_local`. A steer pressed just before Stop can land after it (harmless: `steer` ignores a finished run). | `RunHandle.swift:44` | `tasks/run_control.rs:5-6`, `:72-83` | Read. | Correct the doc or make steer synchronous like the other controls. |

Unrecorded behavior differences beyond these: none found. Every user-visible string in the 13 compared Swift files exists in the Rust modules, except three that the documented divergences explain ("Clicked with the pointer." and "… with the pointer.", `agent::DIVERGENCES` `UITools.swift:402`) and one log line (`TalkSession.swift:703`, not shown to the user). Pointer clicks in `ui.steps` no longer check that the target app is in front, because the port has no synthetic pointer click; only key presses do (`agent/tools/ui.rs:894-896` against `UITools.swift:645-657`). That follows from the documented `UITools.swift:402` difference but is not spelled out there.

## Test fidelity

Every one of the 130 rows has a twin under the right name in the right file. Apart from findings 5, 6 and 10, assertions match in value and count; where Rust has more assertion lines, they are waits (`wait_until`) that Swift wrote as `waitForCondition`, or unwraps Swift wrote as `XCTUnwrap`. Coordinates in `DrawToolsTests` differ by the Mac's flipped y axis (`primaryMaxY - 250` against `250`), which is the platform's coordinate convention, not a weakening. `HistorySaveRetryTests`, `ExecutionFinalizerTests.testTranscriptFailure…` and `TaskRunRoughEdgeTests` showed large literal differences only because my body extractor ran past the test into its neighbors; the real bodies match.

Tests that can never fail: none found. Tests that test a fake where Swift used the real type: findings 5 and 6. The E7 and E3 coordinator tests use the real `AgentCoordinator`, `SessionController`, `ThreadStore` and `TalkSession`, with fakes only for providers, speech and the screen.

## Pause and Stop

### Does the model describe the code?

Mostly. `AttachSupervisor`, `SupervisorRunResets` and `PlannedAppliesIntents` match `RunControl::attach`, `DoSupervisor::run` clearing its flags (`do_supervisor.rs:321-329`) and `handle_do_event(Planned)` calling `apply_intents` (`routine_run.rs:256-260`), and the ack in `hop` (`routine_run.rs:56-65`) makes `BeginFinalization`'s `events = <<>>` true in the code. `present_run_start` and `attach` run in one main-actor step with no `.await` between them on both paths (`foreground.rs:562-576`, `routine_run.rs:143-234`), so a Stop before attach is not reachable in practice, and the model's case for it is a safe over-approximation.

Two places where the model is idealised (findings 1 and 2):

- `AdmitAction` checks the flags and appends `actionStarted` in one step. The routine code does check, unlock, announce and wait for the ack, check again, then act (`do_supervisor.rs:361-377`, `:504-507`).
- On the agent path `actionStarted` is appended before the approval card and before the tool host's own admission (`agent_loop.rs:380-406`, `tool_host.rs:208-245`). The model folds both into `ActionCancelledBeforeEffect`, and its report invariant allows the recorded step that results.

### Invariants against the Mac model

| Invariant | Mac | Port | Judgment |
|---|---|---|---|
| Pause reaches the loop | strip Paused, loop exists, mailbox empty ⇒ loop paused | `pauseIntent ∧ attached ∧ ControlsLive ⇒ targetPause` | At least as strong (no mailbox; also covers Starting). |
| Report counts every action | `recorded >= ran`, recorded on `toolCallFinished` | `recorded >= ran`, recorded on `actionStarted` in running, paused, stopping | Stronger against under-counting (the phase rule is modelled), weaker against over-counting: a step that never ran can be reported (finding 2). |
| Stop is honest | reported ∧ stopRequested ⇒ stopped | same | Same. |
| Stop reaches run, no admission while paused | — | new | Added; the second fails on the code's real order (finding 1). |
| Bound | `MaxTools = 3` | `MaxActions = 2` | Weaker. |

### The checker runs and passes

On the Mac mini, 2026-11-12, `run.sh` in `build/evidence/mutations/audit-b/model/` (output `run-mini.txt`):

| Spec | Invariant | Result |
|---|---|---|
| `RunControls.tla` (as committed) | all five | hold, 323 distinct states |
| `Phantom.tla` (as committed, plus `NoPhantomStep`) | the five | hold, 323 states |
| `Phantom.tla` | `NoPhantomStep` | **violated**, 11-step trace |
| `Split.tla` (the routine code's admission order) | `PauseReachesLoop`, `StopReachesRun`, `ReportCountsEveryAction`, `StopIsHonest` | hold, 463 states |
| `Split.tla` | `NoAdmissionWhilePaused` | **violated**, 6-step trace |
| `Split.tla` | `NoPhantomStep` | **violated**, 12-step trace |

`check.sh` itself was not run: the repository's hook blocks `verification/*/check.sh` on this Mac. The committed evidence (`build/evidence/verification/run-controls/check.txt`, 323 states each) matches my run, and the `.tla` there is identical to the committed one.

### Interleavings the code allows

Each trace is read from the code; none was reproduced as a test, because this audit adds no tests.

- **T1, routine, Stop between admission and action (finding 1).** A two-step routine is Running. (1) Supervisor thread: `wait_for_step_boundary` sees no Pause or Stop and returns true (`do_supervisor.rs:362`). (2) It sends `ActionStarted{0}` through `hop` and waits for the ack. (3) Main actor: the person presses Stop first. `cancel` → `request_stop` (lifecycle Stopping) → `RunControl::stop` → `control(Cancel)` (`cancel_requested`, phase Finished). (4) Main actor: the consumer handles `ActionStarted{0}`: the session is Executing and not finalized, so `record_execution_step(…, finished: true)` accepts it in Stopping, and the status shows the action's summary. (5) Ack; supervisor: `perform` → second `wait_for_step_boundary` returns false → `stop` → `Blocked("user cancelled the task")`. (6) Report: "I stopped: user cancelled the task. I finished 1 of 2 steps and checked 0 of them. I didn’t touch the rest. Check what changed, then try again." Nothing ran. With Pause instead of Stop in (3), the step is recorded and the status reads the action's summary while the strip says Paused; the action waits at the second check. The Mac, which refuses `actionStarted` in Stopping, says "I didn’t change anything" here.
- **T2, agent path, Stop during an approval card (finding 2).** The loop admits `files.trash` (orange) inside the gate and sends `ToolCallStarted` (`agent_loop.rs:401-402`); the engine records it as a finished step (`foreground.rs:607-608`). The host awaits the card (`tool_host.rs:215`). The person presses Stop: `request_stop`, the intent card is dismissed, the coordinator cancels the token, `ask` returns `None`, `serve` sees `reply.closed()` and withdraws the card. The tool never runs. The report says "I finished 1 of 1 steps … Check what changed". Same if the person clicks Deny and then Stop.
- **T3, agent path, Pause during an approval card (finding 12).** As T2, but Pause: the strip shows Paused, the loop's flag is set, the card stays. The person clicks Approve; the host's admission checks only cancellation (`tool_host.rs:243-244`), so the tool runs while the strip says Paused. The next tool is held. Matches Swift.
- **T4, routine, Pause during an approval card (finding 12).** `confirm` puts the supervisor and the session in AwaitingApproval. `pause()` tries `set_execution_phase(Paused)`; the session refuses, and `pause()` returns before `run.pause()`, so no intent is kept. After Approve the routine continues with no Pause. Matches Swift (`ForegroundTaskController.swift:432`).
- **T5, Stop during setup.** Not reachable on either path: no `.await` between presentation and `attach`. A Stop after `attach` and before `DoSupervisor::run` clears the flags is re-applied at `Planned`; `execute` then returns `Blocked` before `Started` (`do_supervisor.rs:344-347`). Covered by `test_stop_during_routine_setup_runs_no_action`. Safe.
- **T6, Pause while Starting.** `pause()` keeps the intent without a phase change (`foreground.rs:717-726`). If the supervisor is already Running, `control(Pause)` returns `DoEvent::Paused`, which the session refuses from Starting; `Planned` re-applies the Pause; `Started` moves Starting → Running → Paused. Safe. The only visible oddity: the status says "Pausing before the next step." while the strip still shows Starting.
- **T7, two presses in one turn.** Pause then Stop: `interrupt` clears the pause and cancels under the gate; Stop wins. Stop then Resume or Pause: the session refuses both transitions from Stopping, so nothing is applied. Pause then Resume on the routine path: both are synchronous `control` calls under the supervisor's lock, in press order (`test_rapid_pause_resume_ends_in_the_last_pressed_state`). Safe.
- **Routine-path run with a task question.** `Ask` goes to `ask_choice` with the supervisor's active token, which Stop cancels. Not in the model; no defect found.

## Safety checks in scope

| Check | Where (Rust) | Tested by mutation |
|---|---|---|
| Approval tiers: orange and red ask; unattended runs are denied; Always approve never for red | `agent/approval.rs:133-170` | E3 A1, A2, A6 |
| Red-tier typed phrase required (engine) | `notch/intent_card.rs`, `approval.rs:153-155` | E3 A3, A4; E4 M11-M13 |
| Stop withdraws the approval card | `approval.rs:96-113`; `tasks/foreground.rs:820` | E3 A5; this audit B06 |
| `browser.js` and `browser.connect` are orange | `browser/tools.rs:135`, `:250` | E3 B6; this audit A08 |
| Protected browser pages refused; tab list hides their titles | `browser/lane.rs:206-212`, `tools.rs:335` | E3 B1-B5 |
| Browser lane command timeout (15 s) | `browser/lane.rs:30` | this audit A05 |
| MCP socket token, scopes, line limit, approval, admission | `agent/mcp_socket.rs` | E3 M1-M5 |
| Spatial agent turn refuses a protected window | `agent/coordinator.rs:857-859` | this audit A01 |
| Secure fields never listed to the model | `agent/observations.rs:189`, `agent/tools/screen.rs:118` | this audit A02, A03 |
| A run uses only its own leased worker | `agent/worker_lease.rs:90-92` | this audit A04 |
| A run's screenshot is dropped when it ends | `agent/coordinator.rs:749` | this audit A07 |
| Document read cap and `maxChars` clamp | `agent/tools/document.rs:82` | this audit A06 |
| Key steps only when the target app is in front | `agent/tools/ui.rs:617-624`, `:894-896` | E3 U1 |
| Driver calls end on Stop; Stop cancels the run; a busy conversation refuses a second run; maintenance refuses runs; dropping events stops the run | `worker_context.rs`, `coordinator.rs` | E3 U2, C1-C4 |
| Run controls: intents, attach, Planned re-apply, Started pause, steps admitted while paused recorded, strip Stop | `tasks/run_control.rs`, `routine_run.rs`, `foreground.rs` | E4 M01-M10, M20 |
| Stale runs cannot touch a replacement's session | `routine_run.rs:252`, `:317`; `foreground.rs:589-592` | E4 M19; this audit B01, B02, B04 |
| A stopped agent run is finalized Interrupted | `foreground.rs:659-663` | this audit B03 |
| One foreground task at a time | `foreground.rs:419-426` | this audit B05 |
| Verifier: read-back, receipt, window identity, echo, mismatched result, path containment | `tasks/verifier.rs` | E4 M14; this audit B07-B11 |
| Sensitive input masked in routine summaries | `routine_run.rs:421-433` | E4 M17; this audit B12 |
| A failed capture stops before planning | `tasks/environment.rs:70-75` | this audit B13 |
| Typed transform needs a bound workspace | `tasks/typed_router.rs` | E4 M15 |
| Talk: screen and microphone only after the hold commits; every way a turn ends; protected windows (spoken, typed, observer, before capture); worker refusal and cancel never fall back; late and stale answers; barge-in; click-to-talk permission and cancel; screen notice once; no transcript in logs | `talk/session.rs`, `observer.rs`, `capture.rs` | E7 R1-R6, P1-P6, C1-C4, M1-M4, N1, L1 |
| Local observer marks secure fields | `talk/observer.rs:147` | this audit C01 |
| A window's conversation expires after ten minutes; "new topic" starts fresh | `talk/context.rs:44`, `:63-66` | this audit C02, C03 |
| Click-through and transparent Perry windows are not "Perry" in the pointer trace | `talk/pointer_trace.rs:37` | this audit C04 |
| Report of what changed | `tasks/finalizer.rs:151-169`; `foreground.rs:597-609` | E4 M07, M18, M21; findings 1, 2 |

## Mutations

The owner stopped test and mutation work partway through, to free the PC for building. Runs used `desktop/scripts/test-on-pc.sh --mutate perry-engine`, in three groups. Each group first ran its named tests unmutated, and they passed.

- Group A (A01-A08): Windows ran (`build/evidence/pc-tests/20261112-155803-perry-engine-mutate/`, table `build/evidence/mutations/audit-b/groupA-windows.md`). Linux did not run: it was still queued behind the WSL compaction when the run ended.
- Group B (B01-B13): Linux ran (`20261112-164524-perry-engine-mutate/`, table `audit-b/groupB-linux.md`). Windows was still queued behind another agent's run when I cancelled it.
- Group C (C01-C04): not run.

Totals: 21 run, 6 caught, 15 missed. 4 not run.

| ID | Check removed | Where | System | Result | Caught by |
|---|---|---|---|---|---|
| A01 | A spatial agent turn refuses a protected window | `agent/coordinator.rs:857-859` | Windows | **MISSED** | — |
| A02 | Secure fields are left out of observed elements | `agent/observations.rs:189` | Windows | caught | `agent_coordinator_tests`, `talk_observed_elements_tests` |
| A03 | `screen.observe` leaves out secure fields | `agent/tools/screen.rs:118` | Windows | **MISSED** | — |
| A04 | A run uses only its own leased worker | `agent/worker_lease.rs:90-92` | Windows | caught | `screen_worker_process_tests` |
| A05 | Browser lane command timeout is 15 s (mutant: 1,500 s) | `browser/lane.rs:30` | Windows | **MISSED** | — |
| A06 | `document.read` capped at 20,000 characters | `agent/tools/document.rs:82` | Windows | **MISSED** | — |
| A07 | A finished run's screenshot and elements are dropped | `agent/coordinator.rs:749` | Windows | caught | `agent_coordinator_tests`, `screen_worker_process_tests` |
| A08 | `browser.connect` asks for approval (orange) | `browser/tools.rs:135` | Windows | caught | `browser_lane_tests` |
| B01 | Routine run events reach only their own task's session | `tasks/routine_run.rs:252` | Linux | **MISSED** | — |
| B02 | Routine typed events reach only their own task's session | `tasks/routine_run.rs:317` | Linux | **MISSED** | — |
| B03 | A cancelled start finalizes the agent run as Interrupted | `tasks/foreground.rs:660` | Linux | **MISSED** | — |
| B04 | An event from a stale or cancelled start stops its agent run | `tasks/foreground.rs:589-592` | Linux | **MISSED** | — |
| B05 | No second task starts while a run is active | `tasks/foreground.rs:425-426` | Linux | **MISSED** | — |
| B06 | The strip's Stop dismisses the intent card | `tasks/foreground.rs:820` | Linux | **MISSED** | — |
| B07 | A shell postcondition path stays inside the workspace | `tasks/verifier.rs:39` | Linux | **MISSED** | — |
| B08 | A computer action verifies only against its planned window | `tasks/verifier.rs:66-71` | Linux | **MISSED** | — |
| B09 | An integration write verifies only if the service echoes it | `tasks/verifier.rs:112` | Linux | caught | `composite_action_verifier_tests` |
| B10 | A result for another action never verifies | `tasks/verifier.rs:131` | Linux | **MISSED** | — |
| B11 | A shell postcondition compares the file's contents | `tasks/verifier.rs:45` | Linux | **MISSED** | — |
| B12 | A click on a secure field is masked in routine summaries | `tasks/routine_run.rs:430` | Linux | **MISSED** | — |
| B13 | A failed screen capture stops the task before planning | `tasks/environment.rs:74` | Linux | caught | `foreground_planning_tests` |
| C01 | The local observer marks password fields as secure | `talk/observer.rs:147` | — | not run | — |
| C02 | A window's conversation expires after ten minutes | `talk/context.rs:44` | — | not run | — |
| C03 | "New topic" starts a fresh conversation | `talk/context.rs:65` | — | not run | — |
| C04 | Click-through and transparent Perry windows are not "Perry" | `talk/pointer_trace.rs:37` | — | not run | — |

What the survivors mean, in plain words:

- A01: no test hands the coordinator a protected spatial observation. Talk checks the window before it starts a run (`talk/session.rs:822`), so Talk is still covered; any other caller of a spatial run (Home) is not.
- A03: `screen.observe` could list a password field's label and value to the model, and no test would fail.
- A05, A06: the browser lane's 15 s limit and the document cap are not pinned; `document.read` has no test at all (finding 11).
- B01, B02, B04: nothing tests that a stale run's events cannot change a replacement task with a different ID. `test_stale_agent_stream_cannot_finalize_replacement_execution` covers finalization only (E4's M19).
- B03, B05, B06: the cancelled-start path, the one-task-at-a-time refusal and the card dismissal on Stop have no test. B06 is the only thing that withdraws a routine approval card on the strip's Stop (the test harness's `dismiss_intent_card` hook is a no-op).
- B07, B08, B10, B11: four verifier rules have no test that fails without them. B10's test cannot fail: its integration result carries no response body, so it is unverified with or without the check. B07 is path containment: a postcondition `../` path would be read outside the workspace.
- B12: `testSecureFieldsAreMasked` types into the secure field, so the "any action on a secure field" half of the rule is untested.

Each needs a test that fails with the patch applied. The patches are in `build/evidence/mutations/audit-b/patches/`, with `index.tsv`.

## Claims

| Claim (from `status.md`) | Verdict | Reasoning |
|---|---|---|
| `AgentLoop.swift:48` `interrupt()`: the pause flag clears before the cancel lands, so a paused waiter can report resumed or admit a tool | Confirmed, by a different mechanism | `AgentLoop` is an actor and `interrupt` sets both in one synchronous call, so no waiter sees the gap inside it. But `loopTask` is attached by a separate unstructured `Task { await self.attach(task) }` (`:62`). A Stop before that runs finds `loopTask == nil`: it clears the pause and cancels nothing, so the paused waiter (`suspendUntilResumed`, `:287`) resumes and the next tool starts. |
| `AgentLoop.swift:260-285`: `Task.isCancelled` checked without a lock, so a tool can start after Stop | Confirmed (as a missing guarantee) | `executeTool` checks cancellation, then the host checks `Task.isCancelled` (`ToolHost.swift:113`, `:150`) and runs the tool after `await`ing off the actor. `interrupt` can return between the host's last check and `executor.run`. Nothing ties the check and the start together. |
| `ToolHost.swift:134`, `:141`: approval awaited without cancellation, so Stop leaves the card waiting | Confirmed in part | `approve` has no cancellation handler and `IntentCardPresenter.present` (`IntentCardPresenter.swift:18-39`) waits for an answer. The foreground strip's Stop calls `hooks.dismissIntentCard()` first (`ForegroundTaskController.swift:491`), so there the card goes. Home, Talk and maintenance stops (`AgentCoordinator.stop`, `closeAdmission`) do not dismiss it. |
| `RunHandle.swift:42`: each press spawns a task, so presses can be lost or reordered | Confirmed (code) | `pause`, `resume`, `steer`, `stop` each create an unstructured `Task` that hops to the supervisor actor; Swift does not order unstructured tasks. E4 could not reproduce it in a faithful Rust port, which says nothing about Swift. |
| `ForegroundTaskController.swift:191`: a routine that fails after it is shown blocks every later start | Confirmed, by a different trigger | `activeRun` is set at `+Routine.swift:112` and cleared only at `:607`, the end of `finalizeTask`; its early returns (`:546`, `:552`, `:566`, `:576`) leave it set, and `perform` (`:196`) then refuses every start. A plan error after presentation (before `:112`) blocks starts through the session instead; the port still has that one (finding 7). |
| `ScreenTools.swift:29`: a stopped run that only looked reports "I finished 1 of 1 steps" | Confirmed (code) | `screen.observe`'s spec has no read-only mark, so `toolIsReadOnly` is false and `toolCallStarted` records a step (`ForegroundTaskController.swift:345-353`); the finalizer's recovery sentence counts it. |
| `HomeController.swift:549-555`: a stop before dispatch leaves the thread marked stopping across an await | Confirmed | The `defer` that removes `threadID` from `stoppingThreads` runs only when `presentRun` returns, and the early-return branch `await`s `refreshThreads()` (`:554`) first, so the thread stays marked across that await. |
| `PerryMCPSocket.swift:44`, `perry-mcp`, `RealtimeVoiceSession.swift:810`, the four crash and other-behavior lines | Not judged | Outside E3, E4, E7 except the MCP socket, which E3's M1-M5 cover. |
| `LocalTalkObserver.swift:47`: a protected window is screenshotted, then refused | Confirmed | `async let shot = … captureJPEG(…)` starts the capture for whatever window `resolveWindow` picked; nothing in `observation` checks protection. The refusal is later, in the caller (`TalkSession.swift:294`, `TalkSession+Ask.swift:110`). |
| `ModifierHoldMonitor.swift:162`: a performance mark names the key typed during a hold | Confirmed, low impact | `PerfMark.markDynamic("talk.cancel.chord.key\(keyCode)")` records the virtual key code. `markDynamic` writes only when the lab's `PERRY_PERFORMANCE_EVENT_LOG` is set (`PerformanceSampleLog.swift:13-21`), so ordinary use records nothing. |
| `IntentCardView.swift:172`: the red-tier phrase is checked only in the view | Confirmed | `isTypedConfirmationValid` is the only check; `IntentCardPresenter.present` and `requestIntentApproval` take a `Bool`. I found no other answer path on the Mac, so it is not exploitable there, but the port's web UI would be, so the engine check is right. |

### Owner decision 1: Talk observation order

What a person would see differently with the port's order (worker first, local observer as fallback; `talk/capture.rs:44-71` against `TalkObservationCapture.swift:22-58`):

- More of the window reaches the model. The Mac's local observer reads only elements around the pointer plus the menu bar. The worker reads the whole window tree, so a question about one pane of a mail client also sends the other panes' text.
- Slower turns. Every turn claims a screen worker under the Dictation scope and the app as a resource; the Mac's first read is in process. When a task holds that app, the port's claim fails and it falls back to the local read, so the person gets the smaller read only when Perry is busy.
- Element IDs the screen tools can act on. A follow-up such as "click it" works from the worker's IDs without a second read; the Mac's `local-N` IDs cannot be acted on.
- A protected window is refused by the worker with no fallback; on the Mac the local read captures it first and refuses later (the `LocalTalkObserver.swift:47` defect).

### Owner decision 7: `ReportCountsEveryAction`

The port records a step for every action admitted before a Pause or Stop, even when its start event reaches the engine in Paused or Stopping (`SessionController.swift:494` refuses those). What a person would see differently:

- Better: a run stopped just after an action started now says "I finished 1 of N steps … Check what changed" where the Mac said "I didn’t change anything", although the action had run.
- Worse: a run stopped at an approval card, or in the routine's announce gap (T1, T2), also says "I finished 1 of N steps … Check what changed", although nothing ran; the History transcript lists that step. The Mac shows the same over-count for the agent-path card case, but not for the routine case.
- Confirm only together with a fix for findings 1 and 2, so that a step is reported only once its action really began.

## Could not check

- `check.sh` on this Mac (blocked by the repository's hook, by design); I ran TLC on the Mac mini instead.
- Runtime reproduction of T1-T4: the audit adds no tests.
- The Mac side of every claim is read from code; nothing was run on the Mac.
- Mutations C01-C04 (Talk), group A on Linux and group B on Windows: stopped by the owner before they ran.
