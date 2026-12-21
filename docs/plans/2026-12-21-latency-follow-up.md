# Perry latency follow-up, 21 December 2026

**The signed driver can give the model a useful first look sooner on a complex window. The live model still takes seconds to act.** Timings are from the Mac mini running the Debug build. The 50 ms target applies separately to each boundary. All numbers below are milliseconds unless marked otherwise.

## From user request to a verified change

The live test starts at the agent loop with a description of an already observed synthetic form. The signed-in ChatGPT model had one available tool. Each trial required five exact text changes and one button press. Across six trials Perry checked every dispatch, the resulting field values and exactly one submission. The initial screenshot, microphone and physical audio output are outside this clock.

| Median of three live trials | Earlier prompt | Direct tool instruction |
| --- | ---: | ---: |
| Tool arguments received | 4,907 | 4,421 |
| First local action | 4,936 | 4,440 |
| Verified six-action result | 5,037 | 4,555 |
| Reply finished | 6,427 | 6,304 |
| Trials with narration before action | 3 of 3 | 0 of 3 |

The two groups ran sequentially. First-process connection times differed by 293 ms. Provider load, caching and the different alternating field values can affect each trial. The order of narration changed consistently, but this small sample cannot prove a latency improvement. In the second group the provider handed off the command less than 0.03 ms after receiving the arguments in each trial. Verification took 109 to 135 ms from that handoff.

The OpenAI-compatible streaming path separately releases a complete prefix of tool calls while later arguments arrive. The agent can start eligible independent reads early. A write still waits for the tool finish signal. Gaps, malformed arguments and changes to already released calls stop the stream. This change helps batched calls on that protocol. The live ChatGPT test uses the Codex app server and does not measure that optimization.

With a scripted 150 ms delay per request and a real TextEdit window, sending the observation on the first request took 453 ms median versus 629 ms for two requests, ten trials each. This compares two existing routes. The 1,500-token/s endpoint and Skydive were not tested.

## First observation on the signed driver

Perry starts the driver session while identifying the window. When Accessibility and WindowServer confirm the same focused window, Perry can avoid another enumeration. The automatic first observation gives the driver 100 ms for its Accessibility walk. The driver retains the matching screenshot and action snapshot. An explicit `screen.observe` keeps the 3,000 ms walk budget. The walk budget is only one part of total elapsed time.

| Interleaved cold clients, ten per path | Full budget p50 / p95 | First look p50 / p95 |
| --- | ---: | ---: |
| TextEdit | 173 / 178 | 172 / 187 |
| Finder | 2,006 / 2,965 | 212 / 220 |

TextEdit returned all 15 controls in every trial. Finder returned 93 to 103 controls on the first look and 283 to 364 with the full budget. Both Finder results were partial in all ten trials. The earlier baseline for the full Finder read was 1,015 ms median, so the speed ratio varies substantially. This is a fresh client observing a running app. It excludes app launch and model inference. The faster path does less work. UI choices that depend on a complete tree remain unavailable when the tree is partial. No experimental binary was promoted.

## Editors and speech

| Measurement | Baseline p50 / p95 | Follow-up p50 / p95 |
| --- | ---: | ---: |
| VS Code insert, 10 trials | 24.7 / 126.8 | 17.4 / 203.7 |
| VS Code save, 10 trials | 33.4 / 80.0 | 16.0 / 67.3 |
| Chrome input, 20 trials | 17.0 / 31.0 | 16.6 / 33.1 |
| Chrome editable content, 20 trials | 17.5 / 31.3 | 17.2 / 33.0 |
| Warm system voice to first non-silent samples, 10 trials | 6.27 / 138.55 | 6.30 / 42.99 |

**VS Code insertions still have long outliers.** The follow-up cross-app run verified all ten insertions and saves, but only six insertions and seven saves took under 50 ms. A separate instrumented run put insert p95 at 9.5 ms before dispatch and 144.9 ms after dispatch. Save p95 was 6.4 and 68.9 ms respectively. The latter interval includes the editor, notification and verification time. Percentiles of separate intervals do not add up to the total. Perry watches the file and directory before sending Save and compares the resulting bytes. A failed verification never causes a second input.

The system voice now uses the synthesizer it warmed, transferred only when idle. The slowest warm trial still took 72 ms. Prewarming itself took about 202 ms. Neural playback starts engine setup alongside synthesis. Long Kokoro openings can split at a word boundary. On a real cold request the helper skips the dummy utterance. Separate prewarming retains it. Kokoro took 1,138 ms to produce samples on a repeat and 7,233 ms when loading weights alone took 6,193 ms. The baseline was 1,325 ms. Warm first-sentence latency stayed near 131 ms. There is no reliable cold-start win yet.

## Final checks

The incremental Debug build passed. The full mini suite recorded 2,531 tests with 82 skips and zero failures. The Pause, Stop and action-count models each checked 864 states. The latency parser passed ten tests. The final VS Code profile verified ten edits and ten saves. Insert p95 was 80.0 ms and save p95 was 81.0 ms. After dispatch, the waits for verification alone were 75.1 ms and 78.9 ms at p95.

The final TextEdit run verified all 60 saves against exact file bytes. From insertion to saved bytes, fresh documents took 35.9 ms median and 50.7 ms p95, reused foreground documents took 19.5 and 34.9 ms, and background documents took 23.7 and 35.5 ms. In all, 59 of 60 took under 50 ms. These clocks exclude launch and first observation. See `final-lab.log`.

## Reproduction

Run from the project root. The repository suite and live fixtures run on the mini. The last command uses the signed-in model on synthetic form data.

```sh
scripts/test-on-mini.sh
scripts/test-on-mini.sh python3 scripts/lab/test_latency_report.py
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --window
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --observe
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --cross-app
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --editor-profile
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh --text
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_VOICE_BENCH=1 TEST_RUNNER_PERRY_VOICE_BENCH_RUNS=10 xcodebuild test -project Perry.xcodeproj -scheme Perry -configuration Debug -derivedDataPath build/debug-p1 -destination platform=macOS,arch=arm64 -only-testing:PerryTests/VoiceLatencyBenchTests
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_TEST_CODEX_PROFILE=1 TEST_RUNNER_PERRY_LIVE_CHATGPT_TESTS=1 TEST_RUNNER_PERRY_PLAN_MODEL_TRIALS=3 scripts/lab/verified-plan-bench.sh
```

The ignored folder `build/evidence/attack/` contains the baseline in `base.log`, paired cold observations in `try1.log`, the first live series and cross-app tests in `candidate3.log`, and the second live series and voice repeat in `direct.log`. The initial handshake test in `try1.log` assumed a fixed launch order. The corrected test holds both replies until it sees both requests. Build and suite logs are `b2.log` and `full.log`.
