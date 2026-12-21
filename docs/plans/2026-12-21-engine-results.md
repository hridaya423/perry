# Perry engine measurements, 21 December 2026

**Perry verified 60 of 60 individual button presses within 50 ms. A real model still took 5.95 seconds to issue one six-step tool call.** The two tests start different clocks. The button test starts with an authorized command on a ready window. The live test starts before a model request on a disposable form. Neither measures speech to visible effect.

## How to read the measurements

The Mac mini ran the Debug build on macOS 27.0.1. Numbers below are milliseconds. Each row has its own sample count. The 95th percentile uses linear interpolation. A single observation has no percentile. Scripts, fixture failures and raw data are logged locally under `build/evidence/sprint/`. The directory is ignored by Git.

| Boundary | Trials | Median | 95th percentile |
| --- | ---: | ---: | ---: |
| Button dispatch to app acceptance | 60 | 9.99 | 13.27 |
| Button dispatch to verified state | 60 | 16.29 | 19.11 |
| Five field updates and verified button | 60 | 33.43 | 52.86 |
| New TextEdit document, insert through exact saved bytes before | 20 | 47.07 | 62.78 |
| Same after | 20 | 42.88 | 63.41 |
| TextEdit launch through saved bytes before | 20 | 640.91 | 678.14 |
| Same after | 20 | 644.13 | 682.04 |
| Reused TextEdit, foreground edit and save | 20 | 18.90 | 34.37 |
| Reused TextEdit, background edit and save | 20 | 23.48 | 35.53 |
| Chrome HTML input, insert | 20 | 16.71 | 30.81 |
| Chrome editable content, insert | 20 | 16.70 | 32.17 |
| VS Code, insert | 10 | 32.21 | 158.40 |
| VS Code, save | 10 | 24.05 | 72.36 |
| TextEdit, signed driver first observation | 20 | 240.3 | 318.6 |
| TextEdit, experimental backing image | 20 | 66.2 | 78.7 |
| Finder, signed driver first observation | 20 | 301.8 | 462.8 |
| Finder, experimental backing image | 20 | 114.4 | 125.5 |
| Scripted 150 ms per request, two requests to completion | 10 | 606.0 | 625.3 |
| Same delay, one request with first observation | 10 | 443.9 | 456.5 |
| Prerecorded speech, first partial | 5 | 27.05 | 29.15 |
| Prerecorded speech, end of audio to final transcript | 5 | 52.66 | 54.61 |
| Warm system voice, first non-silent audio samples | 5 | 6.44 | 196.83 |
| Warm Kokoro, first sentence | 5 | 131.13 | 132.52 |
| Warm Kokoro, full passage | 5 | 397.69 | 411.67 |

The local button and form tests use the prepared execution tool. Four of 60 forms and four of 20 new-document edits missed 50 ms. No result above establishes a faster complete cold launch. Frame acquisition still uses the signed driver by default. The experimental driver uses private macOS facilities and needs more than static image comparisons before general use.

The live ChatGPT test sent a synthetic form description with one tool available. The model issued the call at 5,949.445 ms and the verified result returned at 6,068.039 ms. This is one sample. There is no measurement of final assistant speech, the 1,500-token/s endpoint or Skydive. Cold system voice took 409 ms and cold Kokoro took 7,389 ms to produce the first non-silent samples in one run each. The speech benchmark excludes user microphone latency and the physical output device.

## Reproduction

Run each command separately from the project root. Use a dedicated mini desktop. The live provider test uses the signed-in account and synthetic data.

```sh
scripts/test-on-mini.sh
scripts/test-on-mini.sh python3 scripts/lab/test_latency_report.py
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --text
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --cross-app
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --observe
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_VOICE_BENCH=1 TEST_RUNNER_PERRY_VOICE_BENCH_RUNS=5 xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug -derivedDataPath build/debug-p1 -destination platform=macOS,arch=arm64 -only-testing:PerryTests/VoiceLatencyBenchTests
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_TEST_CODEX_PROFILE=1 TEST_RUNNER_PERRY_LIVE_CHATGPT_TESTS=1 scripts/lab/verified-plan-bench.sh
```

The driver comparison additionally requires a prebuilt experimental binary and matching baseline. See `scripts/lab/cua-cold-bench.sh`. Source logs for the table are `forms2.log`, `before-text.log`, `text3.log`, `cross.log`, `backing.log`, `observe.log`, `live.log` and `voice.log`. The accessibility cache experiment in `forms.log` showed 33.62/57.58 ms median/p95 versus 33.35/49.40 ms in `fullreads.log`. This small comparison gave no reason to keep the more complex cache.

## Moving targets and final verification

The experimental reaction path detected a known color pattern on a prepared window. Two initial attempts stopped before dispatch because a display-sized Notification Center window covered the fixture. Perry now checks the Apple signature and expected shell identity, verifies the surface geometry and layer, and requires Accessibility to identify the exact intended window and owner at the click point. Unrecognized covers still block the click. Signature verification starts alongside capture.

```sh
scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh --reaction --label overlap --gaps 2,8 --primer-ms 0 --runs 4 --seconds 10 --seed 86539 --decoys 3 --decoy-set hard
```

In `moving5.log`, four 10-second runs recorded 1,113 correct warm hits with no misses, duplicates or stray clicks. At a 2 ms gap, 564 hits took 17.4/34.4 ms median/p95. At 8 ms, 549 hits took 17.3/34.0 ms. The slowest took 50.6 ms. First targets took 51, 17, 17 and 17 ms versus 51, 34, 34 and 34 ms before overlap in `moving4.log`. Four first targets cannot establish a cold-start improvement. Display timing is uncertain by about one refresh (16.7 ms). This short zero-primer experiment does not satisfy the endurance protocol or measure model reasoning. Default timing settings remain unchanged.

The full mini run in `full5.log` recorded 2,510 tests, 82 skipped and zero failures. The run included the Stop and Pause model checks and performance self-test. After the last local model, Guide and reaction changes, the incremental Debug build succeeded and 85 focused mini tests passed, including live reaction safety checks (`build15.log` and `lastcheck2.log`). The two suites overlap. Ten latency parser tests passed. Some delegates also ran isolated Swift and JavaScript probes locally, contrary to the mini-only testing rule.

## Three remaining priorities

1. **Time the model decision separately.** After the local readiness gate, replay the same synthetic tasks against the fast endpoint, with and without the initial observation. Track request start, first usable command, app acceptance and verified effect. Count wrong actions and retries. Output token rate alone cannot predict the delay before the first command.
2. **Shorten first observation on the signed driver.** Measure window enumeration, first usable pixels and the first Accessibility response separately. Overlap independent work and reject stale results whenever the window changes. Compare dynamic windows, app switches and covered targets before promoting a capture path.
3. **Find the long waits hidden by medians.** Trace VS Code edits through document mutation and saved bytes, and voice through first non-silent output. Separate startup, scheduling and actual work. Check cold and warm p95, idle CPU and memory before keeping an editor or speech engine resident.

## All 135 proposals

37 implemented, 71 partial, 10 existing, 16 open and 1 removed. These are engineering judgments about scope, not measured speedups. Implemented means the mechanism exists for the proposed path. Partial marks a narrower scope or missing evidence. Existing means Perry already supported the behavior. Open marks a missing experiment or feature. Removed marks a tested change that did not earn its cost.

## Startup

### 1. Perry launch

Perry registers the shortcut earlier and defers optional work. Startup still constructs some shared services. Measure first accepted command on a signed build.

- **1a · Partial** Make the first usable shortcut the launch milestone. Construct only its dependencies before it can accept input.
- **1b · Partial** Start optional connectors, suggestions and task recovery on bounded queues. Give an arriving command priority over warmup.
- **1c · Partial** Initialize only the chosen voice and model route. Demand-load other catalogs, while preserving configured automations.

**Verification target** Compare a minimal signed shortcut host and full Perry. Count missed first commands, main-thread stalls and time to actual effect.

### 2. First UI frame

Warm one display and attach content on demand. Home, Ask, Talk and foreground text show the first delta immediately and combine later updates. No display-link measurement yet.

- **2a · Implemented** Warm the panel on the invoking display first. Build secondary overlays when a target enters that display.
- **2b · Implemented** Prepare lightweight geometry before the first frame. Defer expensive content until it becomes visible.
- **2c · Partial** Coalesce model deltas to one visible update per frame. Deliver Stop and the first useful feedback immediately.

**Verification target** Compare a bare AppKit panel to Perry on one and multiple displays. Measure actual presentation, not a view callback.

### 3. Target app launch

Direct file tools exist. Window resolution overlaps driver start. Cold app launch still waits for the target process. A general readiness subscription is open.

- **3a · Partial** Where the goal allows, use a verified file operation. Skip launching an editor only if the user did not ask to see or edit in it.
- **3b · Partial** When a UI is required, start opening the approved target alongside independent model preparation and workspace setup.
- **3c · Open** Subscribe to window and focused-control changes, then check editability directly. Avoid blocking a known field on the whole tree.

**Verification target** Time a tiny launcher against the same app and document. Report process start, window, first accepted input and first visible effect.

### 4. Local model boot

Local inference uses short, bounded health retries and shares compatible starts. Explicit session intent warms installed weights. No server-ready event or model-size sweep yet.

- **4a · Partial** Replace periodic readiness checks with a server-ready signal followed by an authenticated health check.
- **4b · Partial** Resolve model metadata and trusted binary identity once per installation revision. Share the existing in-flight start.
- **4c · Partial** Load the chosen weights on explicit session intent. Compare a smaller validated model under memory pressure before keeping multiple engines live.

**Verification target** Compare direct server launch with first correct Perry command. Split process start, weight faults, first inference and hot reuse.

## Cold screen

### 5. Driver admission

Driver discovery caches validated identities and skips unchanged manifests. Local target matching overlaps startup. A fresh session still performs the handshake.

- **5a · Partial** Resolve an exact hinted window through local identity checks before opening a general driver session. Open only the route needed.
- **5b · Partial** Combine driver health and first operation under the same scoped worker where the protocol permits, preserving host attribution and permission checks.
- **5c · Implemented** Separate installed-app catalog discovery from per-target capability grants. Refresh the inventory on changes. Revalidate binary identity and policy before granting access.

**Verification target** Count processes, signature checks, app scans and handshakes per command. Compare with a direct signed, equally scoped driver request.

### 6. First pixels

The experimental backing image passed static checks. Zoom uses source pixels. Protected content, occlusion and stale frames need broader tests before replacing the signed driver.

- **6a · Partial** If the answer is a label, selection or exact field, request only that evidence. Don’t start a camera path for a nonvisual task.
- **6b · Partial** For visual tasks, compare the experimental backing image to the signed reference on the same window. Reject stale, occluded, blank, wrong-scale or protected frames.
- **6c · Partial** Provide the smallest sufficient crop from a single capture buffer. Let the first usable image and optional semantic enrichment arrive separately.

**Verification target** Benchmark first valid pixels with a native capture-only harness, driver and full client. Keep secure-content checks. The newest experimental path still lacks live parity.

### 7. Accessibility discovery

Native paths batch focused attributes. Finder still spends substantial time discovering controls. There is no persistent cross-app index with proven invalidation.

- **7a · Partial** Read the focused branch or selection first. Ask for only the attributes required by the action.
- **7b · Partial** Group attribute reads per element. Skip offscreen subtrees only when scope and uniqueness remain provable.
- **7c · Open** Index relevant controls by window revision. Invalidate on structural changes and test with missing events. A partial tree cannot certify uniqueness.

**Verification target** Count cross-process calls, nodes and complete proofs against one direct native query. Track partial-tree refusals and ambiguous matches.

### 8. True cold versus re-entry

Discovery starts at admission. Leases stay scoped to the run. Cross-run transport reuse and demand-based capture shutdown need further work.

- **8a · Implemented** On true cold starts, overlap independent discovery and handshake work with model setup. Do not serialize full preflight twice.
- **8b · Partial** On re-entry, reuse only transport and process state under a revocable lease. Issue fresh grants and view IDs. Reset on process replacement, cancellation or policy changes.
- **8c · Partial** Prewarm the chosen live route instead of starting a general client that may never act. Suspend capture and expire unused sessions.

**Verification target** Label fresh process, cold OS cache, warm worker and warm target separately. A retained process earns no credit in a true cold-start comparison.

## Memory

### 9. Personal memory retrieval

Rank once per eligible record and stop at the result limit. Disabled memory skips profile work. No persistent per-scope index.

- **9a · Implemented** Score each eligible record once for the query. Cache record vectors only if parity holds. Keep the top eligible results within the remaining slots, up to eight with the same recency tie-break.
- **9b · Implemented** Skip profile reads when memory is off. Skip ranking entirely when standing records already fill the limit.
- **9c · Partial** Build per-scope indexes as records change. Version profile files, invalidate on edits, and enforce expiry, category and deletion before retrieval.

**Verification target** At 0, 100 and 10,000 records, compare CPU, allocations and selected IDs against the original. Require zero retrieval of deleted or out-of-scope memory.

### 10. Thread storage and drafts

Existing drafts coalesce. Thread validation skips decoding only when the previous bytes match exactly. Lazy conversation loading and journal migration remain open.

- **10a · Open** Keep a compact list of titles and timestamps. Decode conversation bodies on access. Bound the number kept live.
- **10b · Implemented** Coalesce existing-thread draft updates like the new-draft path. Flush on send, switch, close and interruption, with crash recovery.
- **10c · Open** Move edits to a per-thread append journal plus atomic snapshots if full rewrites dominate. Keep migration backups, revision checks and corruption detection.

**Verification target** Measure bytes read and written per edit, cold open and crash recovery. Compare short threads with long histories and thousands of conversations.

### 11. Resident memory and bandwidth

Local requests hold the server through idle and warning pressure. Critical pressure can still stop it. No unified budget across helpers. Fitted images can coexist with source data.

- **11a · Partial** Set one memory budget across Perry, the driver, local model and voice helper. Evict the least valuable idle allocation first under pressure.
- **11b · Partial** Own one immutable capture per revision. Share crops or buffers, release decoded variants after use and cap outstanding frame count.
- **11c · Open** Sweep context, checkpoint and retention settings by workload. Avoid reloading weights to save a small amount of idle memory.

**Verification target** Record physical footprint per process, shared allocations, faults, compression, swap and p95 on re-entry. Measure the 180 MB app RSS budget separately from total memory use.

### 12. Model context and reuse

Codex separates reference data from stable policy and invalidates reuse on removal. The model still sees the authorized surface catalog. Image retention has functional tests only.

- **12a · Implemented** Keep policy and tool order stable within an authorization scope. Move changing retrieved facts into marked reference data with equivalent privacy boundaries.
- **12b · Partial** Choose a small, stable tool set per task. Expand deliberately when the task changes. Never preserve an obsolete privilege for reuse.
- **12c · Partial** Compare bounded append-only history against replacing older images each step. Compact only when needed and reset on deletion or trust changes.

**Verification target** Measure thread reuse, cache-read tokens where exposed, payload bytes and time to a correct command. New memory must be visible immediately.

## Before tool

### 13. Task admission and prompt

One keychain account listing narrows follow-up probes. Profile, capability and image work overlap in eligible paths. Input staging still gates model actions.

- **13a · Partial** Maintain connection-status metadata on connect, revoke or change. Avoid reading eight credentials just to describe available apps. Recheck actual access before use.
- **13b · Partial** Run independent profile, capability and image work concurrently with routing. Skip image fitting when the chosen route cannot take an image.
- **13c · Partial** Start safe local preparation alongside durable input staging. Merge redundant writes only if pending-turn recovery remains exact.

**Verification target** Trace permission, Keychain, prompt, disk and tool-schema intervals separately. Compare connectors off, empty and fully configured.

### 14. First model request

Eligible foreground tasks include a scoped observation on the first request. A fast-tier accuracy comparison and a shorter single-action protocol remain open.

- **14a · Implemented** Include scoped first evidence in the initial request when a screen is needed. Avoid spending one model turn requesting screen.observe.
- **14b · Open** Route a constrained, reversible control decision to the fast tier. Escalate uncertain intent before acting. Compare first-pass success with deep reasoning.
- **14c · Partial** Let the model return one complete action immediately. Supply a small control ID and typed arguments. Make longer plans optional.

**Verification target** Interleave identical tasks with and without first evidence on the same model. Count observation-only turns and total correct completion time.

### 15. Provider decision

Provider timings and connection reuse are in place. Read-only work can overlap. The 1,500-token/s endpoint stays disconnected pending the earlier latency gate.

- **15a · Open** Run the 1,500-token/s endpoint on the same held-out prompts. Select by time to first correct command, including mistakes and retries.
- **15b · Implemented** Reuse a scoped connection and thread when safe. Measure connection, request acceptance, first byte, first token and final arguments separately.
- **15c · Partial** Push independent read-only preparation into the generation window. Require a complete provider commitment, policy check and current target before a write.

**Verification target** At 1,500 tokens/s, 24 generated tokens consume 16 ms. Record the other costs. Acceptance to call took 2.07–4.23 s in the old traces, with no internal breakdown.

### 16. Encoding and streaming

Fitting passes compatible data through. Codex JPEG remains experimental. Streaming handles split UTF-8, line endings and cancellation.

- **16a · Implemented** Fit and encode once per requested image size. Pass through an already-compatible payload and preserve exact point-to-pixel mapping.
- **16b · Partial** Test JPEG support end to end before changing the PNG path. Avoid base64 copies where the chosen provider supports scoped file input.
- **16c · Implemented** Decode incoming chunks incrementally instead of rescheduling work per byte. Preserve split UTF-8, fragmented calls, cancellation and stream ordering.

**Verification target** Use identical screenshots and fragmented replies. Compare transferred bytes, CPU, first usable command and correct target rate, including fine print.

## Execution

### 17. Tool dispatch and consent

Ordered, authorized reads overlap with write barriers. Host validation remains in place. Approval preview preparation has no new fast path.

- **17a · Existing** Resolve the tool and its capabilities once per request. Reject invalid arguments and stale view IDs before a worker starts.
- **17b · Implemented** Run independent authorized reads together with explicit write barriers. Reassemble results in provider order and cap concurrency.
- **17c · Open** Prepare an approval preview while validating read-only context. Recheck target, permission and Stop at dispatch. Never shorten a human decision.

**Verification target** Compare direct tool-host dispatch and each provider adapter with the same calls. Separate approval presentation, user time and the resumption path.

### 18. Click, key and focus

Existing native targeting and geometry checks remain. Verified forms arm an observer and check exact state when signalled. Other tools still use broader waits.

- **18a · Existing** For an authorized visible control, resolve its stable identity and use the fastest action that preserves actual app behavior. Compare targeted input and accessibility press.
- **18b · Existing** Reuse stable target geometry only within one verified generation. Refresh focus, sheet, occlusion and target checks immediately before posting.
- **18c · Partial** Arm the exact expected control change before posting. Read it back on the first signal instead of waiting for generic quiet.

**Verification target** Use app-handler timestamps and a separate state probe. Include menus, modal dialogs, focus theft and custom controls. Check that the intended app received the click.

### 19. Multistep forms

Readback feeds the next preflight. Removed the incremental control map after the full-read comparison. The plan tool still takes a complete sequence.

- **19a · Implemented** Reuse the previous step’s verified read for the next lookup when it covers the next field and is still current. Recheck the specific target before writing.
- **19b · Removed** Keep a scoped control map. Re-read affected attributes and ancestors rather than walking up to 2,500 nodes on every poll. Rebuild on structural changes.
- **19c · Open** Execute complete authorized operations as they arrive. Never wait for a full sequence to perform an independent first step, and never batch away focus checks.

**Verification target** The last interval after field five was under 25 ms at p95. Compare per-step AX calls, app-observed values and complete time against the same six direct operations.

### 20. Moving targets and newly appearing results

Existing selection checks bind unique results. Moving-target frames reject invalid geometry. Only the fixture can support a controlled timing sweep.

- **20a · Existing** Bind the model’s decision to a unique future result ID or scoped predicate. Evaluate it locally on an event. Refuse provisional matches and duplicate rows.
- **20b · Partial** Process only the latest relevant frame and changed area. Recheck evidence and coordinate transforms before injection. Do not queue stale frames.
- **20c · Partial** Sweep the 12 ms primer and 8 ms down/up defaults separately by control class, with real effect checks. Some controls require the full gesture.

**Verification target** Randomize speed, occlusion, distractors and refresh phase. Time event to accepted action and to visible effect separately. Include misses, not just successful hits.

### 21. Visual grounding

Eligible complete snapshots supply window-local control IDs. The driver checks the token before dispatch. Ambiguity falls back to vision. No batched image scoring.

- **21a · Implemented** Resolve reliable native or page controls first. Reserve a full vision call for ambiguity or pixel-only surfaces.
- **21b · Partial** Use the intended region and surrounding labels to build one candidate set, then let the model choose a candidate ID or abstain. Expand if context is insufficient.
- **21c · Partial** Keep the existing accepted-first-point shortcut. For doubts, test shared image features or batched candidate scoring against up to four sequential local calls.

**Verification target** Re-run hard and ordinary targets on the current build. Require at least baseline accuracy and compare confidence-calibrated refusals, p95, memory and total task time.

## Text & save

### 22. Native insertion

Use focused attributes and one eligible text transaction. Observe changes before insertion and verify the full value. Long-document range proofs remain open.

- **22a · Partial** Resolve selection, editable role and target identity together. Avoid copying a long document when an exact range and version can prove the edit.
- **22b · Existing** Use one supported text transaction for the whole eligible insertion. Preserve composition, undo, selection and actual app events.
- **22c · Partial** Subscribe before writing. Confirm the edited range plus document revision, or read the full value when range proof is unavailable. Keep a bounded fallback for silent editors.

**Verification target** Verify Unicode, emoji, marked text, mid-string edits, undo and concurrent user changes. Never blindly resubmit on an uncertain result.

### 23. New document through saved bytes

Save can reuse the exact field, window, session and previously verified text for ten seconds. File events wake exact byte checks. Document-class discovery still runs on a cache miss.

- **23a · Partial** Resolve document identity, supported save mechanism and expected bytes during insertion. Arm the file and directory observer before sending Save.
- **23b · Implemented** Carry the verified edit revision into Save. Avoid a second full discovery and text read if the revision still matches. Save only after the editor accepted the edit.
- **23c · Implemented** Use a write or replacement event to wake one exact byte check. Handle atomic file replacement, symlinks, encoding and silent editors with a bounded fallback.

**Verification target** Benchmark fresh and reused files separately. Save compatibility requires the editor’s state and bytes on the correct path. Readback alone is not a power-loss durability test.

### 24. Custom editors and rich text

Plain fields, editable pages and eligible editors have separate checks. VS Code still has slow outliers. No general rich-document or format-on-save proof.

- **24a · Existing** Select by capability. Prefer a trusted editor transaction, editable browser node or verified native text control. Detect unsupported editors before paying a failed write.
- **24b · Open** For virtualized editors, verify the document revision or editor model. A hidden input or visible line can be an incomplete proxy.
- **24c · Open** For buffered formats and format-on-save, verify the requested semantics and the editor’s dirty state. Fall back when exact outcome cannot be proven.

**Verification target** Test native, Electron, WebKit, Chromium and a virtualized editor with IME, autosave, delayed formatters and document switches. Include unsupported cases.

### 25. Dictation delivery

Dictation moves bookkeeping away from delivery. No general proof of placement after uncertain input. Preserve the recovery path.

- **25a · Partial** Pin the intended field at invocation and prepare its worker during recognition. Cancel on target or selection changes.
- **25b · Implemented** Keep same-field inserts strictly ordered. Move backup formatting, performance logging and edit learning off the next insertion’s dependency chain where safe.
- **25c · Partial** When delivery is uncertain, keep an explicitly unsent recovery record and inspect the field before trying again. Avoid waiting on an unrelated editor.

**Verification target** Compare final transcript to actual field state across back-to-back utterances. Count duplicates, dropped words and clipboard changes as failures.

## Web & files

### 26. Browser commands and typing

Browser commands bind to tab and document generations, pipeline ordered input and distinguish uncertain delivery from a command never sent. Browser protocol tests do not measure live site latency. Reattachment alone cannot prove a prior write failed.

- **26a · Implemented** Bind a tab, page generation and navigation observer. Keep the protected-page check at every mutation boundary. Only coalesce redundant metadata reads when equivalent checks are guaranteed.
- **26b · Implemented** Keep bulk insertion for ordinary fields. When real key events are required, send the ordered event sequence with bounded in-flight requests and stop on navigation.
- **26c · Partial** On session loss, distinguish never sent from possibly applied. Reattach and verify the original tab before any retry.

**Verification target** Count browser protocol messages per character and verify the page model, keyboard events and target origin. Test navigation into a protected page mid-command.

### 27. Browser readiness, scrolling and drag

Readiness listens to page events. Scroll coalescing is conservative. Drag pacing needs broader site coverage.

- **27a · Implemented** Install a scoped DOM observer plus an immediate read. For the existing page-complete contract, preserve the load requirement. Add a separate target-ready predicate for earlier action.
- **27b · Partial** Coalesce adjacent wheel deltas only when the page behavior is equivalent. Stop on the first verified target rather than overscrolling or taking repeated screenshots.
- **27c · Implemented** Test the smallest drag that crosses the target’s threshold. Pace using actual drag events, preserving enter, over, drop and release.

**Verification target** Compare target-ready to first accepted event. Include nested scrolling, custom canvases, rejected drops and delayed content. The 192 ms is configured pacing.

### 28. Files, undo and replay

File overwrite uses a bounded descriptor read and avoids rewriting identical bytes. Replay indexes candidate roles and checks the current state. Direct file routing still depends on intent.

- **28a · Partial** Perform authorized file operations directly for file goals. Prefer editor operations whenever open buffers or user-visible history are part of the goal.
- **28b · Partial** Prepare rollback data once per affected revision. Read unchanged data once and use safe native copy mechanisms only where restore semantics match.
- **28c · Implemented** For replay, resolve selectors against current state. Use exact value or object proofs where possible. Ask the model only on divergence.

**Verification target** Compare with a direct transactional file operation. Check actual restore after cancellation, file replacement, permission loss and external modification.

### 29. Integrations and external tools

Integrations share authorized credential refreshes and check for revocation. General read deduplication, service-specific receipts and idempotency remain open.

- **29a · Partial** Start only the required connector eagerly. Keep authenticated transports alive within a scoped idle budget and retire them on revoke.
- **29b · Partial** Combine identical in-flight authorized reads and credential refreshes for the same account. Request narrow fields. Respect rate limits and service backoff.
- **29c · Open** Prefer a service receipt or revision over a second UI query. Use idempotency support for writes and reconcile uncertain results before retry.

**Verification target** Compare direct authenticated service latency to Perry. Split startup, refresh, server time, transformation and verification. Preserve account isolation and explicit approval.

## After result

### 30. Wait for the application

Native edits, saves and forms wake on changes and use bounded repair reads. An event alone cannot confirm success. Some UI operations still wait for general quiet.

- **30a · Partial** Before acting, arm a listener for the exact expected change. Check immediately after the action to cover events arriving before the waiter starts.
- **30b · Partial** Use the earliest authoritative read of the requested state. An unrelated animation or an accessibility event alone is insufficient.
- **30c · Partial** Keep a bounded, adaptive repair read for missing signals. Drop generic quiet waits only when the direct proof is as reliable.

**Verification target** Compare app mutation time with Perry’s verification time. Inject unrelated events, transient states and silent apps. These time budgets apply only when waiting.

### 31. Return useful evidence

Live results describe certainty, steps and changed controls. The image path still does work when the provider cannot consume the original format.

- **31a · Implemented** Return a typed outcome with target, revision, changed fields, uncertainty and remaining work. Reuse it as the next observation when current.
- **31b · Implemented** For intermediate steps, send only changed controls or a relevant crop. Send a fresh full view when scope or layout changes.
- **31c · Partial** Keep verification close to the app. Return compact evidence without decoding and re-encoding the same screenshot for every layer.

**Verification target** Compare result bytes, image conversions, subsequent model time and errors on ambiguous changes. A sent-but-unconfirmed result can never count as success.

### 32. Finish the task

A verified exact selection can end a single-action turn before another request starts. Complex goals still require the provider to resolve remaining work.

- **32a · Partial** Give the executor an explicit full-goal check. When every requested outcome is proven and no explanation is required, issue a local completion receipt.
- **32b · Open** For open-ended work, stream factual progress immediately. Ask for further reasoning only for unresolved parts. Do not imply the task has finished.
- **32c · Partial** Avoid a second full-context answer when a concise summary of verified outcomes suffices. Respect provider tool-result acknowledgments and preserve failures.

**Verification target** Measure physical effect, verified goal, receipt, final answer and next-turn availability separately. This change cannot move the first click earlier.

### 33. Follow-up readiness

Release the conversation after durable completion. Run summary and learning at utility priority, keep concise titles and check for intervening edits. No interactive preemption or persistent deduplication across restarts.

- **33a · Implemented** After durable completion release the thread for the next command. Run summarization on an immutable snapshot. Publish only if the covered history is still valid.
- **33b · Partial** Budget title generation and optional memory extraction as background work. Cancel or yield when interactive requests arrive. Do not compete for the sole local slot.
- **33c · Partial** Use a deterministic draft title where sufficient. Deduplicate learning by completed turn and check current memory permissions before any extraction or write.

**Verification target** Send a second command on the finish event while summarization is deliberately slow. Require zero busy rejections, stale summaries and lost user corrections.

## Voice in

### 34. Hotkey, wake word and microphone

Prepare an authorized audio route without recording and reuse a valid stopped graph. Callback counters exist. The hardware buffer sweep remains open.

- **34a · Implemented** Decouple preparing the input route from committing a hold. Preserve tap-versus-hold behavior. No unauthorized microphone capture or server transmission.
- **34b · Implemented** Reuse audio graph preparation across nearby turns where allowed. Rebuild only on route changes, interruptions or format mismatch. Stop recording on release.
- **34c · Partial** Sweep actual callback sizes and use preallocated buffers. Keep the audio callback free of avoidable allocation and contention. At 48 kHz, 1,024 frames represent 21.3 ms.

**Verification target** Measure hardware timestamp to first retained sample, lost syllables, false wake rate and battery drain. A requested tap size does not establish real latency.

### 35. Speech endpoint

Hands-free speech has reversible pending and resumed states. A tentative ending can warm the route locally. No partial speech starts a tool.

- **35a · Existing** At explicit release, use captured audio timestamps and input latency to drain only outstanding speech. Reuse the existing quiet-tail shortcut.
- **35b · Implemented** For hands-free speech, predict likely endings from energy, word timing and unfinished syntax. Use a reversible pending state while the user may continue.
- **35c · Partial** Start permitted read-only reasoning during that pending state. Cancel on corrections. Require final intent, persisted input and current approval before any side effect.

**Verification target** Compare against manually labeled acoustic endpoints. Separate hold, click and wake word. Reject extra truncations, interruptions or premature actions.

### 36. Recognition and language

Prepare format conversion earlier and use transcript stability to settle. Language replay uses confidence checks. Multilingual error rates remain unmeasured.

- **36a · Implemented** Prepare the selected recognizer and converter on authorized invocation. Stream audio as it arrives instead of blocking on the final buffer.
- **36b · Partial** Resolve language as early as reliable evidence permits. Avoid whole-buffer recognition replay when the first engine is already confident. Preserve multilingual correction.
- **36c · Implemented** Use recognizer final events and measured stability rather than a universal settling timer. Handle revised names, numbers, punctuation and negations explicitly.

**Verification target** Score word error and exact command slots on live near-field and Bluetooth speech. Log replay frequency, false finals and last word to final transcript.

### 37. Speech to a grounded action

Capture and durable staging overlap. Stale captures are rejected. There is no speculative command with an unbound text slot.

- **37a · Partial** Prepare a scoped view and timestamped pointer context while the user speaks. Reject changed focus, stale images and mismatched references.
- **37b · Open** Let the tentative model request return an inert action with an unresolved text slot. Bind the exact final words only when the operation and target are unchanged.
- **37c · Implemented** Overlap secure input persistence with local preparation. Cancel obsolete work without letting an old transcript reach the tool host or speech output.

**Verification target** Measure last acoustic word to correct application state. Include “no, the other one”, similarly named controls and multiple apps. This tests generalization beyond prepared Finder.

## Voice out

### 38. First speakable answer

Ask streams stable sentences and holds recognized action claims. The language heuristic is incomplete. Changed evidence and a single-session speech comparison are open.

- **38a · Partial** Use the existing chunker in Ask, releasing a stable clause when it is safe to say. Hold claims about actions until they are verified.
- **38b · Partial** Start preparing pronunciation and synthesis for stable text while later words arrive. Invalidate queued speech on Stop, a correction or changed evidence.
- **38c · Open** Compare the current text model plus repeat-only realtime voice with a single tool-capable speech session where available. Keep the same tool policy and text audit trail.

**Verification target** Time first useful audible word, complete response and interruptions. A filler phrase earns no speed credit.

### 39. Cold synthesis

The helper reports preparation phases and adjusts retention to reuse and pressure. The selected voice stays pinned. Cold model initialization remains expensive.

- **39a · Partial** Separate helper launch, pronunciation assets, weight mapping and first inference. Keep versioned immutable preparation across launches when compatible.
- **39b · Implemented** Start the selected voice during an authorized voice session. Retain it according to measured reuse and memory pressure instead of blindly extending the 180 s window.
- **39c · Existing** If automatic voice selection is allowed, choose an available voice once for the utterance. Never silently substitute a pinned voice. Show verified text immediately.

**Verification target** Run genuinely fresh, idle-resumed and active cases. Score first non-silent audio, whole-process memory, quality and energy independently.

### 40. Warm synthesis and playback

Bound long clauses and schedule the next clause with a queue limit. Underrun feedback grows buffers. Per-device calibration remains open.

- **40a · Implemented** Generate bounded clauses with pronunciation context. A shorter header alone cannot stream a synthesizer that computes a complete sentence first.
- **40b · Partial** Send audio frames as soon as generated. Tune first and steady buffer sizes to the output route using observed underruns and scheduling jitter.
- **40c · Implemented** Queue only limited future audio. Overlap the next clause with playback. Keep the audio graph prepared during active back-and-forth without keeping the mic open.

**Verification target** Compare to playing precomputed audio through the same device. Measure speaker onset, gaps, word boundaries and voice consistency under load.

### 41. Barge-in and return to idle

Talk uses completion signals and a failsafe. Audio cancellation retains existing generation checks. There is no new acoustic echo benchmark.

- **41a · Partial** Replace output-drain polling with audio completion events tagged to the utterance. Preserve a failsafe for missing callbacks.
- **41b · Partial** Invalidate queued audio immediately on interruption. Cancel synthesis, flush the local player and reject late network packets from prior generations.
- **41c · Existing** Use one owner for switching between speaking and listening. Distinguish acoustic echo from a real interruption. Refresh on device change.

**Verification target** Measure user interruption to silence and first retained input sample. Test Stop during long synthesis, network loss, headphones and route switching.

## Background

### 42. Parallel tasks and workers

Keep resource conflicts serialized. Defer optional work and drain operations on completion. Claims can still span a wait for model output.

- **42a · Existing** Separate safe reads, background document operations and foreground input. Parallelize disjoint resources only. Keep conflicting app mutations serialized.
- **42b · Partial** Reserve foreground capacity. Yield summary and connector work under contention. Avoid holding exclusive input resources while waiting on remote inference or approval.
- **42c · Partial** Drain operations by completion signals. Separate reusable transport ownership from per-run capabilities. Revoke grants and finish owed input releases before handing off.

**Verification target** Run foreground commands beside 0, 1 and 4 background jobs. Plot p95, completed tasks per minute, resource conflicts and attempts after Stop.

### 43. Pointer, overlays and idle work

Pointer samples use a ring. Motion and periodic checks refresh ownership. Scheduling uses the next due job plus wake and clock changes. No broad idle-power result yet.

- **43a · Implemented** Record movement and timestamps in a bounded ring. Avoid shifting 360 entries and querying the entire window list when the pointer is stationary.
- **43b · Partial** Maintain target geometry from window events. Recheck ownership on pointer transitions, binding and immediately before action. Preserve accurate traces when windows move under the pointer.
- **43c · Partial** Suspend hidden animation and replace unnecessary minute ticks with next-due scheduling plus wake and clock-change recovery.

**Verification target** Compare pointer binding quality, idle wakeups, main-thread work and energy. The project’s 0.5% CPU and 180 MB RSS values are budgets, not results.

### 44. Guide, Ask and routines

Guide overlaps context preparation and capture. Explanation dismissal accounts for speech. Sharing Guide and Talk observations across focus changes remains open.

- **44a · Partial** Paint a first verified marker as soon as the corresponding step is valid. Prepare later guidance concurrently. Do not block user input for the entire guide.
- **44b · Open** Share a scoped observation between eligible guide and speech work. Invalidate on window changes and keep protected content out of all model paths.
- **44c · Partial** Advance guidance on verified user actions. Keep reading time and explanation dismissal separate from engine latency. Replan only when the current target diverges.

**Verification target** Measure goal to first correct visible marker and action to next correct marker. Include stale windows, multiple monitors and interrupted narration.

### 45. Stop, recovery and observability

Stop checks and owed input releases remain. Markers use monotonic time and batch writes separately from durable history. Browser uncertainty is explicit. No general reconciliation engine.

- **45a · Partial** Keep cancellation independent of screenshot, model, audio and I/O queues. Check it at every dispatch. Ensure a posted key-down gets its required release.
- **45b · Implemented** Record monotonic timestamps in a bounded buffer. Flush diagnostics in batches. Keep the durable action and recovery journal separate.
- **45c · Partial** Reconcile uncertain effects with app evidence after interruption. Retry safe reads only. Never double-submit an uncertain write or report Stop as completed.

**Verification target** Compare logging off, signposts and full logs. Inject Stop at each boundary, verify no late effect starts, and run the controls model on the mini.

