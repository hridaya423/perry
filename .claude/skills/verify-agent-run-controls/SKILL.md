---
name: verify-agent-run-controls
description: Use when a change touches how a foreground "do it for me" task handles Pause, Resume or Stop, how the agent loop starts tools, or how the task is finalized and reported (ForegroundTaskController, AgentCoordinator pause/stop/agentTurn, AgentLoop, ToolHost.handle, SessionController execution transitions). Runs a TLA+ model of those controls and says whether the change keeps or breaks three promises.
---

# Verify the agent run controls

Perry promises that during a task you can pause or stop at any time, and that the report tells you what it did. This check models a foreground agent run (`ForegroundTaskController.executeAgentRun`) as the user, the main actor, the `AgentLoop` actor and the tool host interleaving in every order, and checks four rules:

| Rule | Plain sentence | Harm if broken |
|---|---|---|
| `PauseReachesLoop` | Once the strip shows Paused and no pause or resume message is still in flight, the agent loop is paused. | Perry keeps clicking and typing while the user sees Paused. |
| `ReportCountsEveryAction` | When the task reports, every tool that ran is in the step evidence. | The report says "I didn't change anything" after an action ran. |
| `StopIsHonest` | If the user's Stop was accepted, the report says stopped, never completed. | The user is told a stopped task finished. |
| `NoToolFromBeforeASteer` | Once the loop has a correction, no tool from an earlier model reply starts. | Perry does the thing the user just corrected. |

## Run

```sh
scripts/test-on-mini.sh verification/agent-run-controls/check.sh
```

Tests run on the Mac mini; `scripts/test-all.sh` there runs this check with every other suite. It needs `java` (11 or newer) on the mini and, on first run, network access. It downloads TLA+ tools 1.7.4 into `build/tools/tla/` and checks the SHA-256. TLC checks all four rules together. Read `~/Honey/perry-test/build/evidence/verification/agent-run-controls/all.out` on the mini. If that pass fails or a rule has a known violation, the script checks each rule separately and writes `<Rule>.out` in the same directory.

Each line says `ok` when the rule's result matches what is expected, or `CHANGED` when it does not. Exit 0 means every rule matched. `KNOWN_VIOLATIONS` in `check.sh` lists the rules that the current code breaks (see Findings). Deadlock checking is on, so `deadlock` means some run can get stuck before a report.

Read every result with the `/statechart` skill. It turns each violation into its shortest path in plain words, and draws the chart when a rule holds.

## Does my change touch this?

It does if the diff changes any code in the Coverage table, or adds an `await` between two lines that the model treats as one step. The model treats these as atomic, because no `await` separates them in the code:

- `AgentLoop.runTool`: the `pauseRequested` wait, the `steerCount == epoch` check and `sink.yield(.toolCallStarted)`.
- `PerryToolHost.handle` for green and yellow tools: the `Task.isCancelled` check through the start of `executor.run`.
- Each `SessionController` method. They are synchronous on the main actor.
- `AgentCoordinator.pause/resume/stop`: reading `loops[threadID]` and creating the `Task` that delivers the message.

## Coverage

Last confirmed against commit `cc7cce9` plus these working-tree edits in covered files:

- The pause fix (`AgentCoordinator.pausedThreads`, `AgentLoop.init(paused:)`) and the finished-step fix (`recordExecutionStep(finished:)`). The model includes both.
- Unrelated: the circled-area crop in `AgentCoordinator.agentTurn` (no new `await`) and `AgentDesktopConfiguration.warmAccessibility()` in `ForegroundTaskController.preflight`.

Once these are committed, re-read the table against that commit and record it here.

| Model action | Code |
|---|---|
| `Init` (phase running, loop absent) | `ForegroundTaskController.executeAgentRun`: `setExecutionPhase(.running)`, then `activeRun = AgentRunHandle(...)`, before `coordinator.runToEnd` |
| `CoordinatorCreatesLoop` | `AgentCoordinator.agentTurn`: `AgentLoop(..., paused: pausedThreads.contains(threadID))`, then `loops[threadID] = loop`, after `await provider(...)` and `await systemPrompt(...)` |
| `TurnCancelledBeforeLoop` | `AgentCoordinator.execute`/`agentTurn`: `Task.checkCancellation()` before the loop exists |
| `LoopReceivesMessage` | `AgentLoop.pause()` / `resume()` / `steer()`, delivered by a `Task` from `AgentCoordinator.pause/resume/steer`. A steer before the loop exists waits in `pendingSteers` and is in the first request |
| `LoopModelReturns` | `AgentLoop.loop` reads tool calls from a model call; `epoch = steerCount` is taken before the call. A tool that takes a `ToolDraft` starts from `.toolCallPart` while the reply is still arriving, which is this action and `LoopStartsTool` in one: the same guards run first, and the loop awaits it (`endDraft` or `runCalls`) before it finishes or calls the model again. A provider that runs tools itself and has `streamsToolCalls` starts the same way; its own call for that id gets this run's result (`nativeCall`) and starts nothing |
| `LoopDropsSupersededCalls` | `runCalls` breaks or catches `Superseded` when `steerCount != epoch`; a superseded model call is cut and its calls discarded |
| `UserSteers` | `ForegroundTaskController.steer` → `AgentRunHandle.steer` → `AgentCoordinator.steer`. It changes neither phase nor pause state |
| `LoopStartsTool` | `AgentLoop.runTool`: `if pauseRequested` ... `guard steerCount == epoch` ... `sink.yield(.toolCallStarted(call))`. Between the steps of a drafted call, `ToolContext.checkContinuation` asks again, and `Chase` asks every 10 ms: its clicks end when the last yes is over 150 ms old |
| `ToolRuns` / `ToolSkippedAfterCancel` | `PerryToolHost.handle`: `guard !Task.isCancelled else { return fail(.cancelled) }` before `executor.run`. A tool that ran yields `.toolCallFinished` with a non-error result |
| `LoopFinishes` | `AgentLoop.loop` returns `finish(...)`. While paused it waits in `suspendUntilResumed` unless cancelled |
| `MainRecordsStep` | `executeAgentRun`'s `onEvent`. `.toolCallStarted` records only while `.running`. A successful `.toolCallFinished` records with `finished: true`, accepted in any phase before finalization. Steps dedupe by call id, so the model counts only finished steps |
| `UserPauses` / `UserResumes` | `ForegroundTaskController.pause/resume` → `setExecutionPhase(.paused/.running)` → `AgentRunHandle.pause/resume` → `AgentCoordinator.pause/resume`, which set `pausedThreads` (`pauseIntent`, only while `tasks[threadID]` is live) and send to `loops[threadID]` if it exists |
| `UserStops` | `ForegroundTaskController.cancel` → `SessionController.requestStop` (sets `stopRequested`, lifecycle `.stopping` or `.finalizing(.stopping)`) → `AgentCoordinator.stop` → `tasks[threadID]?.cancel()` |
| `BeginFinalization` | `ForegroundTaskController.finalizeTask` → `SessionController.beginFinalization`, after `runToEnd` drained every event |
| `CommitFinalization` | `SessionController.commitFinalization`: `stopRequested` forces `.blocked` |
| `Report` | `finalizeTask` → `SessionController.report`. `requestStop` returns `.dismiss` once `finalizationOutcome` is set |

Files: `App/ForegroundTaskController.swift`, `App/Tools/AgentCoordinator.swift`, `App/RunHandle.swift`, `App/SessionController.swift`, `Packages/PerryBrain/Sources/PerryBrain/Tools/AgentLoop.swift`, `Packages/PerryBrain/Sources/PerryBrain/Tools/ToolHost.swift`.

Move the commit above forward only after you have read the covered code at the new commit and confirmed the table still describes it. If you changed the model, rerun the check first.

## Scope and assumptions

- Bounds: `MaxTools = 3` tool calls per run, one steer, 2 calls per model reply, at most 2 undelivered pause, resume or steer messages (`MailboxBound`). One run, one thread.
- Stop cancels the loop task at once. In the code, `tasks[threadID]?.cancel()` reaches the loop through the `AsyncStream` cancellation handler (`continuation.onTermination`) and also through `AgentLoop.interrupt()`.
- Pause and resume messages reach the loop in the order they were sent. Swift does not promise this for unstructured `Task`s, so a real reorder is a further risk the model does not cover.
- One run per thread. A Pause that arrives after the run's task ended must not carry into the next run; `pause` checks `tasks[threadID]` for that, and the model does not cover it.
- Not modeled: the routine path (`ForegroundTaskController+Routine.swift`, `SupervisorRunHandle`), approval cards (orange and red tools count as one pending step), take over, the model provider, background tasks.

## Findings

Fixed: `PauseReachesLoop` broke at `cc7cce9`. The user pressed Pause before `agentTurn` reached `loops[threadID] = loop`. `AgentCoordinator.pause` read `loops[threadID]` as nil, so `Task { await loop?.pause() }` did nothing, and the loop was created unpaused and ran tools while the strip said Paused. Now `pausedThreads` carries the pause into the new loop. `AgentLoopTests.testLoopCreatedPausedRunsNoToolUntilResumed` covers the loop side.

Fixed: `ReportCountsEveryAction` broke at `cc7cce9`. A tool ran, then the user pressed Pause or Stop before the main actor handled `.toolCallStarted`. `recordExecutionStep` threw because the lifecycle was no longer `.running`, so the stop report could say "I didn't change anything." Now `executeAgentRun` also records the step on a successful `.toolCallFinished` with `finished: true`, which `SessionController.recordExecutionStep` accepts while paused, stopping or verifying. `SessionControllerTests.testLateStepsCannotRevivePausedOrStoppingExecution` covers it.

No open findings.

When the code is fixed, the rule should pass. Update the model to match the fix, remove the rule from `KNOWN_VIOLATIONS`, and rerun.

## Real bug or modeling error?

Take the violation's path and replay it in the code, one action at a time, using the Coverage table. Check every step against the code:

- If each step is possible in the code, and two steps are only "atomic" in the model where the code really has no `await` between them, the bug is real. Report it with the path in the code's words. Do not weaken the rule.
- If a step is not possible in the code (a guard the model lacks, or an `await` the model splits wrongly), fix the model to match the code. Say which line you matched it to.

## Updating the model after an intended change

1. Edit `verification/agent-run-controls/AgentRunControls.tla` so that every changed action matches the new code. Keep the action names and update the Coverage table.
2. If the change fixes a finding, remove its rule from `KNOWN_VIOLATIONS`. A new finding goes in only with a written path under Findings.
3. Prove the check can still fail. Break the guard you just relied on in a scratch copy of the model, run `check.sh`, see `CHANGED`, then restore it.
4. Rerun `check.sh` until every line says `ok`, then move the sync commit.
