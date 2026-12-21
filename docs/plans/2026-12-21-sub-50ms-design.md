# Perry under 50 ms

Design decision · 21 December 2026 · Mac mini first · No implementation or new benchmark run

**Let Perry decide what to do while the app is still working. When the result appears, verify only what changed and act once.** Start with reversible actions inside one selected window. Keep Cua's ordinary live tool for unfamiliar states. The research question is how much real work can run this way without making a single extra mistake.

Imagine asking Perry to open the matching result as soon as a search finishes. While results load, Perry already knows the search term, window, list and allowed action. When rows appear, a local check must find one exact match, prove it still belongs to this search and open it. Two matches, a covering dialog or a different query cancel that decision. No waiting for a second model turn. No guessing where to click.

## Define the win before optimizing

| Track | Start and finish | Proposed gate |
|---|---|---|
| Local reaction | First visible evidence to the app accepting input | Median ≤30 ms, p95 <50 ms including timing uncertainty, ≥99.5% correct |
| Sustained reactions | New unpredictable target after every hit, 60 s wall time | ≥600 correct/min, stretch 1,000/min, disclose misses, first hit and CPU |
| Useful action | First visible evidence to verified button effect or correct selection | Report separately by app, including mouse-up, failed effects and refusals |
| Full assistant | Same unseen task and prompt to verified result, including planning and recovery | Beat matched competitors on time at equal or better success. Publish coverage and p95 |
| Voice | End of speech to first correct action and first audible response | Compare same recordings and cold/warm sessions. Interrupt during speech and action |

The first two are engineering targets for known rules. Novel reasoning, model inference, or an app taking 200 ms to draw are different costs. A 30 ms median would beat the pooled Perry median by 11.3×. A 50 ms p95 would improve the tail by 7.7×. To claim 10× on both against that baseline, also beat 38.42 ms p95. Keep a matched release baseline for any publication.

[OpenAI](https://openai.com/index/meet-skydive/) reports relative visual reaction gains. A [third-party reading of the 60-second demo, §4.1](https://bingqiangzhou.github.io/posts/skydive-principles/) reports 178 ms **mean** and 322 clicks/min for Fastest. I could not establish 45 ms or 360 clicks/s as comparable results. At 360/min the interval is 166.7 ms. At 360/s it is 2.78 ms, possible as an event burst but impossible as 360 serial responses to separate visible frames on a 60 Hz display. [HeyClicky](https://www.hiclicky.com/) describes voice and agent use. We have no comparable measured times for it. Without Skydive access, publish the task kit and leave competitor cells empty until someone runs the identical protocol.

## What the traces actually prove

Source directory for each artifact below is `build/evidence/live-speed/mini/`. Existing Debug runs used a local color detector, 56-point target, no decoys, and three 20-second runs per configuration. See [method](../perry-latency.md).

| Warm sample | Hits | Median | p95 |
|---|---:|---:|---:|
| Signed soleLive | 151 | 358.7 ms | 389.5 ms |
| Signed push3 | 170 | 307.8 ms | 362.2 ms |
| Signed pooled | 321 | 339.2 ms | 384.2 ms |
| Experimental push3 | 168 | 307.5 ms | 350.8 ms |

1. **The next target waits on the previous reply.** Pair each push3/data run's fixture presented rows with successful harness clicks in order, exclude each first target, and subtract current presented_ns from prior click end_ns. Median 70.3 ms, p95 102.2 ms. In 160/170 cases this alone consumed ≥50 ms by the fixture clock. From reply to next call the median was only 3.85 ms. The previous hit's 99.1 ms return time overlaps the next target, so don't add it again.
2. **The current click also misses the deadline independently.** Subtract current click start_ns from hit t_ns. Even the fastest took 214.4 ms, median 235.3 ms, p95 265.8 ms. The detector median was 3.8 ms. Removing detection entirely would barely move the result.
3. **Most time is inside Cua.** Filter soleLive.trace to act.end with next_view > 2, 151 warm actions. Median timeline step start 38 ms, end minus start 210 ms, driver duration minus step end 125 ms, outer act ms minus driver_ms 2.4 ms. The last residual peaked at 544 ms. Trace that outlier separately. These are different runs and clocks. The step includes work after mouse-down. Never add medians to reconstruct a hit.
4. **The push comparison never switched decision inputs.** [MovingTargetBenchTests.swift](../../AppTests/MovingTargetBenchTests.swift#L435) waits for ui.click and extracts its returned image. The [subscriber](../../AppTests/MovingTargetBenchTests.swift#L531) counts display-only frames. 176 arrived. One cold stale-pixel refusal recovered, failing strict experimental validity. Experimental first hits took 806–1,698 ms versus 540–618 ms signed. Keep signed as default.

## Where the 166 ms may be hiding

Gemini 4 Neon identified the route. Independent source comparison found no differences in the relevant mouse, click, pixel route, interactive input and live camera/dispatch files between 9daf84643781286443a1fcb949c0e76abfa9bd75 and ee4129a045dc7adcfa74ccd992173576047c0bfb. The actual branch still needs a runtime marker.

- [UITools.swift](../../App/Tools/UITools.swift#L409) raises the observed window even when its app is active. [CuaLiveSession.swift](../../App/CuaLiveSession.swift#L50) launches with --direct --pid. [Cua dispatch](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/cua-driver/src/live/mod.rs#L540) sends background delivery absent explicit foreground mode. Attended UI and background driver delivery can coexist.
- On the ordinary window-addressed left-click BackgroundPid branch, [click.rs](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/platform-macos/src/tools/click.rs#L2009) prepares focus without raising. [mouse.rs](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/platform-macos/src/input/mouse.rs#L670) waits 50 ms, then the Chromium-compatible path waits 15 ms after move, 1 ms after offscreen down and 100 ms after offscreen up. That totals 166 ms before target down even for a native window taking this route. Other routes differ. The 150 ms foreground AXPress sleep belongs to another branch.
- Subtracting 166 from 235.3 still leaves 69.3 ms under ideal assumptions. [Camera verification](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/cua-driver/src/live/camera.rs#L341) needs a new sample. The 80 ms poll minimum does not apply to every actor read. [LiveToolRoute](../../App/Tools/LiveToolRoute.swift#L12) sets a 300 ms change deadline, not a fixed sleep.
- [Cua's ScreenCaptureKit watcher](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/platform-macos/src/capture/live.rs#L66) emits repaint pulses at up to 30 Hz and discards the image. [InteractiveInputSession](https://github.com/trycua/cua/blob/ee4129a045dc7adcfa74ccd992173576047c0bfb/libs/cua-driver/rust/crates/platform-macos/src/input/interactive.rs#L140) already posts ordered input to a specific process. It acknowledges OS dispatch and caches bounds for 100 ms. It is a library primitive, not a verified automation endpoint. A direct swap would weaken safety.

## Three moves

### 1. Keep each tool call and isolate each cost

Instrument the pinned experimental Cua build beside signed Cua. Tag route, verification, focus, toolkit probe, primer, down, up, post-read and return. Preserve the same authority. Compare unchanged vs skipping redundant raise only when the exact window is already key, then test shorter primers on controlled fixtures only. Never turn on global foreground HID to improve a score.

**One day test.** Record 100 warm clicks per arm. If the expected route doesn't fire, discard the 166 ms explanation. If it does, measure the delta against each removed delay. If a native control misses an effect or focus moves, reject that optimization. This gives a strong control but leaves the serial reply dependency.

### 2. Make the selected window drive the next decision

Break the assumption that one call must return a screenshot before Perry can look again. Inside the experimental driver, adapt the existing capture subscription to retain just the newest complete window buffer at native refresh during an armed session. Keep capture consent and teardown. Use [displayTime and dirtyRects](https://developer.apple.com/documentation/screencapturekit/scstreamframeinfo/displaytime) and scale metadata. Compare a CPU crop against Metal only if measured. Full scan on lost damage history, invalidate on size, scale or window changes. Treat preview as display-only.

Keep one input owner under ScreenWorkerService. Start from Cua's background interactive worker and check fresh geometry on that worker immediately before posting. Bind evidence to the exact frame, target, policy and run. Keep prompt, window, focus, toolkit and cancellation checks. Use trusted AXPress for a verified semantic button. Use window-addressed pixels only for validated surfaces. A later image may confirm the effect and supply the next observation simultaneously. No second mutation while the prior effect is unresolved.

**One day test.** Measure three independent floors on the mini. A passive stream times presentation to usable buffer. A fixture-only input probe times a known point to accepted down and button effect. A third run connects them with the same random detector and guards. Compare 2/8/16/28 ms down-up gaps on NSButton, WebKit and Chromium. Reject any route that drops effects. If capture alone exceeds 25 ms p95, isolate stream scheduling vs display measurement before touching the detector. If guarded dispatch alone exceeds 20 ms p95, split native delivery from focus and validation. Never publish known-point timing as reaction.

### 3. Prepare the next decision before the target exists

Break the assumption that each new frame needs a new plan. Borrow partial evaluation from compilers. While waiting, reduce an approved intent to one bounded predicate and one reversible action. Freeze the search identity, target scope, permission, expiry and expected outcome. Leave only the matching row or pixel region unresolved. Use the existing AXAppChangeMonitor to invalidate stale candidates. For a stable grid, precompute safe interiors of enabled controls. Intersect changed regions with those interiors and revalidate the matching control. Moving or previously unknown controls must be located afresh.

A local event can satisfy the predicate. It cannot expand permission. Only a single matching, current result may consume the action. A new frame alone cannot rearm it. Require a distinct verified transition and a remaining user-approved repetition budget. No arbitrary generated scripts, speculative input or memorized positions.

**One day test.** Run in shadow mode on held-out search results, a native button becoming enabled and a web list that reorders. Include duplicate names, stale results and modal interruptions. Compare with ordinary decisions on identical traces. Reject any false authorization. Advance only if ≥70% of eligible transitions can be prepared correctly. Report coverage across all steps too. If coverage is low, retain move 2 and abandon the compiler for that workflow.

## What to remove and what to keep

Keep one approval path, one action owner and one receipt shared by voice, replay and model requests. Remove full image encoding, JSON image transport, repeated planning, redundant raises and waiting for the overlay from the local reaction path. Keep screenshots on demand for unfamiliar states. Keep the overlay informative and asynchronous. Reuse existing Cua and Perry code. Delete old branches only after the replacement passes the same safety and app tests. Do not build a second general desktop driver.

After a direction is chosen, run these gates in order.

1. **Attribute.** Use move 1 as the control. Add route and timestamp markers, including before and after every native post. Compare equivalent builds, same screen, randomized arm order, with and without tracing. Check the 544 ms outlier against scheduling and transport. Record release configuration and tool hashes.
2. **Prove the floor.** Run move 2 on the mini. Proposed allocation is 14 ms to frame delivery, 3 ms to local match, 5 ms to current-state checks, 6 ms to app acceptance and 2 ms slack. These are design budgets. Measure total latency per event. Component percentiles cannot certify a total percentile.
3. **Try to break it.** One issuer, one outstanding gesture. Serialize final admission with Stop. Revoke on pause, user override, changed geometry, new sheet, identity mismatch, permission loss or expired evidence. A prior down may need a matching release. Never start another gesture after revocation. A queued batch must recheck at dequeue. Unknown outcome freezes that operation pending reconciliation. Fall back only before dispatch or after confirmed non-delivery and a fresh observation. Never escalate to global input. Exclude destructive or sensitive actions from automatic rules. Require zero wrong-window, duplicate, post-Stop or focus-stealing actions. Extend the existing run-control model for queued and partially delivered actions.
4. **Prove transfer.** Compare baseline, capture-only, input-only, combined and prepared decisions. Use 10 independent 60-second trials per arm plus unpredictable pauses, cold starts, tiny targets, decoys, multiple scales, scrolling, stalled apps and a busy machine. Include an actual overlay and microphone load. Hold seeds outside the engine. Report every offered target, refusal, timeout, wrong effect and dropped frame, p50/p95/p99, max, correct/min, resource use and run-level confidence intervals. Treat timeouts as failures with deadline latency or worse. Keep captures ephemeral. Verify idle resource budgets after teardown.
5. **Prove the clock.** [The fixture](../../scripts/lab/moving-target-fixture/main.swift#L110) predicts presentation to within roughly one refresh and counts mouseDown. Validate clock conversion and correlate frame identity with an independent presentation measurement. Retain negative samples as diagnostics. At 60 Hz require p95 plus a validated error bound below 50 ms. A 16.7 ms bound requires a measured p95 below 33.3 ms. Use high-speed video or a photodiode if uncertainty decides the result. Retain the old scorer as a baseline and add this stricter gate separately.
6. **Prove usefulness.** Run move 3 on unfamiliar layouts. Verify resulting text, selection or navigation externally. Publish the same kit for Skydive and HeyClicky. Count setup, fallbacks and errors in full task time. For voice, overlap streaming transcription and read-only preparation, authorize on final intent, and stream speech independently. Route barge-in to the same cancellation owner. Measure audio playback via loopback when permitted. Keep the 1,500 TPS model disconnected until parity with the current provider is established.

## Alternatives considered

Higher FPS alone, smaller sleeps, packing clicks and swapping models all retain at least one measured bottleneck.

| Design choice | Candidate | Decision |
|---|---|---|
| When to decide | Prepare the permitted action during app latency | Keep. Bind only missing evidence late |
| Data format | Encode a smaller JPEG every turn | Drop. Still serializes every observation |
| Who initiates | New window content wakes the local rule | Keep. No reply dependency |
| Success criterion | Declare success on OS receipt | Drop. A button can ignore the click |
| Borrowed technique | Speculatively click and roll back | Drop. External effects may be irreversible |

**Recommendation.** Measure 1 as the control, build 2 first and earn 3 through shadow trials. If 2 fails the guarded fixture, spend nothing on model speed until the failing stage is isolated. Keep the signed driver as rollback throughout.
