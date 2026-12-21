# Perry should react as soon as the screen changes

Speed proposal · 21 December 2026 · macOS first · No benchmark results yet

Imagine a square that jumps somewhere new every time you click it. Perry has to find it again each time. It can't memorize the next position, run a saved routine or send twelve clicks at once. If it can follow that square, notice an unexpected dialog and stop the instant you interrupt, the engine is doing something useful.

The real test comes next. Ask Perry to find an item in an unfamiliar app, change it, then correct your request halfway through. Watch how long the app sits there waiting for Perry. That's the delay to remove.

## What counts as catching Skydive?

[OpenAI](https://openai.com/index/meet-skydive/) describes continuous observation during actions. It reports 17× and 26× faster visual reactions than its earlier computer use, but only about 5× faster completion on OSWorld 2.1. A fast click and a fast task are different results.

A [third-party reading of the demo](https://bingqiangzhou.github.io/posts/skydive-principles/#41-反应速度60-秒点击测试) reports 276 ms average and 210 clicks/minute for Default, 178 ms and 322 clicks/minute for Fastest. Use those as provisional targets. The averages aren't p95s, guarantees or measurements of Perry. Use **Fastest** as the reference for the proposed comparison.

| Question | Proposed test | Pass condition |
|---|---|---|
| Is the engine fast enough? | Fresh random targets, local pixel detector, real app input | ≤50 ms median and ≤100 ms p95 from visible target to accepted click, ≥99.5% accuracy |
| Does Perry feel as fast? | Current vision model, same tasks as Skydive Fastest | Match or beat its mean and p95 reaction, correct hits/minute and task times at equal or better success |
| Can the 1,500 TPS model help? | Only after both checks pass, change just the model | Keep improvements in verified task speed that preserve accuracy and interruption behavior |
| Where can we win by 10×? | Same previously unseen jobs, including a native app, a web form and a canvas | Report each ratio separately. Claim 10× only for jobs that actually finish in a tenth of Skydive's time |

The first gate is deliberately tighter than the demo to leave time for the model. Track the **10× engine goal** separately. Divide current Perry's median and p95 reaction times by the new engine's corresponding times on the same random-target test. Both ratios must reach 10 at equal or better accuracy to claim it. If Fastest isn't accessible, label the head-to-head comparison outstanding. Keep the new model disconnected.

## The largest delay we can see in Perry's code

On a successful, attended, single pointer click with the cursor overlay enabled and an already active window, [UITools.swift](../../App/Tools/UITools.swift#L400) explicitly schedules these waits.

| Before the click | After the click |
|---|---|
| 12 pointer moves × 20 ms, then 120 ms | 60 ms after the click, then 400 ms |
| **360 ms before input** | **460 ms before returning for verification** |

That's **820 ms of requested sleep** across a complete cycle, before adding model, app or capture work. Only the first 360 ms delay the initial click. Raising an inactive app can add 300 ms. The visible click can post directly through macOS and bypass both drivers. Test whether that path ran by logging the actual route. The tool description also promises the user's pointer will stay put, yet this branch moves it.

A separate [unattended batch path](../../App/Tools/UITools.swift#L619) reaches [AgentDesktopClient](../../App/AgentDesktopClient.swift#L243). Six operations there incur five 300 ms gaps, or 1.5 seconds. Don't add this figure to the foreground click. [ScreenWorkerService](../../App/ScreenWorkerService.swift#L124) uses agent-desktop first and [Cua 0.38.0](../../scripts/cua-driver.lock) as a fallback. Replacing that binary alone would miss the foreground waits.

Other places to measure are [post-action capture](../../App/Tools/UITools.swift#L465), image resizing, target refresh and the interval from a complete tool call to dispatch. For providers where Perry runs the tools, [AgentLoop](../../Packages/PerryBrain/Sources/PerryBrain/Tools/AgentLoop.swift#L139) collects calls until the stream ends. Some providers run tools themselves. Trace both separately.

## What changed in Cua

Inspected [main at ee4129a](https://github.com/trycua/cua/tree/ee4129a045dc7adcfa74ccd992173576047c0bfb) on 21 December. The [changelog](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/CHANGELOG.md) lists 0.82.1. The project has advanced since Neon's 0.78.1 snapshot.

- **0.79.0** separated large frames from control messages in the [local daemon](https://github.com/trycua/cua/pull/9829). The 1.50 ms median frame handoff and 1.02 ms p99 Stop are Linux transport measurements. Perry's [existing client](../../App/CuaDriverClient.swift#L372) starts direct MCP. We cannot credit it with those timings or assume it uses that shared memory.
- **0.80.0** added [DesktopState and focus leases](https://github.com/trycua/cua/pull/9838). Native notifications wake watchers when focus, windows or content change. Apps that need focus can borrow it briefly and yield on interruption. Perry still has to decide which change matters.
- **0.82.x** includes [breaking changes](https://github.com/trycua/cua/pull/9903). Check the exact signed Mac build, tool inventory, packaging, permissions, app identity, image coordinates and session lifetime. Perry currently calls individual tools. Start a separate live session behind a switch. Keep the old path intact for comparisons.

The [live interface](https://cua.ai/docs/cua-driver/guides/realtime-agent) keeps a window under observation. One action request can carry up to 12 known actions and return the next view. A [preview](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/cua-driver/src/live/preview.rs) is read-only. The [camera](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/cua-driver/src/live/camera.rs) coalesces passive reads with an 80 ms minimum period, while an active request can wake it sooner. Pushed preview images require an experimental feature. Neither a 60 fps transport test nor a zero reporting wait on selected tools proves 60 decisions a second.

## How one live action should work

Suppose Perry clicks a search box, types a name and waits for the results to reshuffle.

1. **Watch the approved window.** Keep one session warm for the run. Bind it to the process, window, geometry and current run. Exclude protected content before capture. Reuse [Perry's existing change observer](../../App/AXAppChangeMonitor.swift) where it fills a measured gap. Start with Cua's watcher.
2. **Keep watching during input.** A change wakes Perry even if the last click hasn't returned. Keep only the latest useful image. Preserve every Stop, focus change, permission change, dialog and action result in order. The cursor overlay follows the action asynchronously. It never delays input.
3. **Decide from fresh evidence.** The search field and text are known. Send them together only when their targets and permissions are stable. The result row is unknown. End the batch there. A blinking caret is no reason to click the first row. Wait for the requested name and a fresh view. If an event is missed, make a bounded fresh read, then pause if still uncertain.
4. **Allow one writer.** The model may prepare a next action while input runs. Discard it if the view or user instruction changed. Only a complete validated call may execute against the matching single-use view. Never attach old coordinates to a newer view. Avoid speculative execution of partial model output.
5. **Verify the effect.** Read the selected record's identity from the returned view. If delivery is uncertain, inspect before retrying. Never automatically retry a write through the other driver. If the requested record isn't open, the task is incomplete.

**Stop has priority.** Close admission locally, invalidate outstanding work, cancel the model and signal Cua without waiting for pixels. Distinguish stopping new input from confirming an in-flight effect. A stopped run stays stopped. Resume with fresh evidence. Split at approvals, protected fields and irreversible actions. Keep bulk scripts outside this first live path. If per-step checks cannot be enforced inside a batch, send one action at a time.

## Build in this order

### 1. Measure Perry as it stands

On the Mac mini, extend the [torture fixture](../../scripts/lab/torture-fixture/main.swift) with a random target that moves only after an accepted hit. Draw it on a canvas with no exposed target coordinates. The detector only sees Perry's normal captured pixels. Only the scorer gets the target log. Record the first presented frame and the app's accepted input on a common monotonic clock. Check frame timing against a recording and report display refresh uncertainty.

Give each run, action, frame and view an ID. Record target visible, frame ready, model request, first token, complete valid call, authorization, input dispatch, app acceptance, next confirmed state and Stop. Keep the trace free of private pixels and typed content. Measure the cold first action separately. [driver-bench.py](../../scripts/lab/driver-bench.py) isolates the helper. It misses the extra Swift waits, so run through Perry's tool host too.

### 2. Remove waiting one cause at a time

Compare four configurations on the same Mac with the same fixture and permissions. Alternate their order across runs.

| Version | What it isolates |
|---|---|
| Current Perry | Baseline for both attended and unattended execution |
| Current driver, revised Swift timing | Cost of blocking pointer animation and fixed sleeps |
| Cua 0.82.1 live, one action per decision | Cost of observing, checking and acting on a new target |
| Same live connection, short batches | Benefit on predictable steps only |

Keep the real pointer still where possible. Preserve takeover detection when removing the glide. Replace fixed waits with evidence of readiness and bounded recovery. A cosmetic animation must never decide whether input is safe. If Cua alone is fast and Perry is slow, profile the Swift bridge and image copies. If fresh views dominate, compare the direct client with the daemon and a window-scoped ScreenCaptureKit feed. A faster passive feed still needs an authorized action view. Only consider SDK integration after measuring that boundary.

### 3. Try to break it

Run ten 60-second target trials per configuration plus a separate set with random pauses and decoys. Count every miss, duplicate, late hit and timeout. Use a fixed two-second timeout scored as a failure and include it in latency summaries. Report counts, mean, median, p95 and raw traces. Compare matched runs across the same screen scale, app build, power mode and focus settings.

Use a second app to interrupt mid-click. Move the window, open a sheet, switch focus, stall the image reader, cancel during a batch and change the requested row while results load. Require zero wrong-window inputs, no dispatch after the local stop barrier, no protected captures, no silent approvals and no focus theft in background mode. Target ≤10 ms p95 from Stop to local input cutoff. Log the last observed effect and driver shutdown separately. Extend [run-control verification](../../verification/agent-run-controls/check.sh) and exercise the real app on the mini. Check idle CPU and memory with [idle-probe.sh](../../scripts/lab/idle-probe.sh) after each run. A closed session must release the watch.

### 4. Establish parity before trying the new model

Use the current vision provider through Perry. In the same fixture, run Skydive Fastest with identical instructions, screen size and cursor settings recorded. Use the same independent scorer. Repeat three real tasks with varied inputs at least 20 times each.

- **Native app.** Find a phrase in a new TextEdit document, replace one occurrence and verify the exact text.
- **Browser.** Find a contact in a local test page whose results reorder after typing, then edit a draft. Verify the intended record and fields.
- **Canvas.** Drag a shape to a randomly placed destination. Change the destination during a separate run and verify the correction.

Use visible UI only for both systems. No replay, direct file edits, scripts or privileged target data. Match each task's median and p95 completion time and success rate, plus the moving-target criteria. Show per-task uncertainty across runs. Repeat inconclusive comparisons. Measure correction latency separately. If the engine passes and Perry still lags, isolate network, image processing, first-token latency and tool buffering with the current provider. Do not move the gate.

### 5. Then test the 1,500 TPS model

Confirm the endpoint can accept the needed input and produce valid actions. If it is text-only, report a separate experiment with a fixed visual encoder. At the stated rate, 30 generated tokens take about 20 ms once generation is underway. That excludes image understanding, network and startup. Compare first valid action and verified completion, preserving the same inputs, controls and scorer. Retain the faster configuration only where it performs reliably.

## What survives from Neon's larger plan

Once the live loop works, let a deeper model plan while the fast path follows the current window. Add streaming voice and pointing so a correction can replace the next action. Test local recognition on difficult canvases where it could avoid a network round trip. Measure recognition accuracy and total response time together.

Next, let independent apps work concurrently with one owner per window and one foreground owner. Try the hidden desktop behind the notch only for apps that need focus. Use supported app commands and short, audited scripts for bulk tasks. Compare those separately with ordinary UI use. Keep existing replays. Defer automatic routine creation. Try multiple project copies and undo only for changes Perry can actually reverse.

**First decision:** use the moving square as the engine test and real applications as the release test. Keep agent-desktop available until the new path wins both speed and correctness checks. No driver deletion, model change or dependency addition is part of this proposal.
