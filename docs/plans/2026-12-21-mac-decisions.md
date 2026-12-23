# Mac decision latency, 21 December

In the first benchmark, Perry finished 30 explicit click-and-wait commands in a running Mac fixture. All 30 took less than 20 ms. A signed-in Codex request for the same transition took about three seconds to return tool arguments. The shortcut avoids inference. It does not accelerate the model itself.

## First click benchmark

The command alternated between “Click Overview and wait for Details” and the reverse. Timing starts just before AgentCoordinator receives the text. Each trial uses a new thread, the same foreground fixture window and a provider that records any unexpected request. The fixture timestamps button acceptance in its handler. The coordinator returns only after checking that the expected control appeared. The benchmark checks one activation, one receipt and zero model requests.

| Cumulative time from text input | Median | p95 | Max |
| --- | ---: | ---: | ---: |
| Verified tool requested | 3.24 ms | 3.83 ms | 3.85 ms |
| Button accepted by app | 9.98 ms | 12.73 ms | 12.77 ms |
| Result returned | 16.01 ms | 19.76 ms | 19.92 ms |

These times exclude launch, speech, provider discovery in a production profile and display scanout. The application is a real AppKit fixture with predictable labels. This is one workload. An earlier 30-trial run had a 22.18 ms p95 and 27.13 ms max. The separate 60-trial prebuilt button benchmark starts later and measures a different path.

## When Perry can skip inference

A foreground task needs a specific app, process and window, an explicit button label and an expected new label. Multiword labels use double quotes. Perry checks the foreground owner, title and window geometry, applies TrustGuard, then checks the live accessibility tree for one enabled button. The optional first traversal has a 20 ms budget checked between nodes. An individual macOS call can take longer. Missing or unsafe evidence returns to normal observation before any press.

The normal agent loop checks availability, pause, stop and budgets. The verified plan checks the focused window and control again, refuses an already-visible outcome and requires evidence of the requested transition. An uncertain press ends in failure without automatic replay. A request for an ordinary click can use the selected Codex provider’s fast tier. Conditional, sensitive and multistep requests keep the usual tier.

Perry can also skip inference for up to eight plain text fields. Try `Set City to Oslo` or `Set "First name" to "Ada Lovelace", Region from West to East`. An optional final clause can click a button and name the expected change, as in `, then click Overview and wait for Details`. Each label or value must be a single word or a double-quoted phrase. Extra conditions, sensitive words and ambiguous targets keep the normal model path.

The first accessibility read must find every requested field once, enabled and readable. The local plan keeps the initial values out of the model transcript and checks them again before writing. The model cannot use the local shorthand to omit old values. Perry reads each value back, rechecks the next control and stops on a mismatch. Earlier steps can already have changed the window. Perry never automatically replays an uncertain edit.

The foreground verified-plan tool is now available by default. Set PERRY_PREPARED_ACT=0 to disable it. Prepared Finder search remains opt-in. Unattended sessions cannot run the verified-plan tool.

## What the model cost

The live benchmark used the signed-in Codex fast tier with synthetic text and a pre-observed form. The clock starts at agent loop entry. Three single-button requests followed three six-step requests. The samples are too small to infer a causal improvement over prior runs.

| Task | Median to arguments | Median to verified tool result | Median to final reply |
| --- | ---: | ---: | ---: |
| One button | 2,968 ms | 2,992 ms | 4,293 ms |
| Five fields and one button | 4,253 ms | 4,362 ms | 5,772 ms |

The first form run spent 1,688 ms connecting and 2,164 ms reaching turn acceptance. Even on the warm button runs, turn acceptance took about 46 ms and the provider needed nearly three more seconds to produce the call. Codex now prepares images while the connection and thread start. These text-only trials do not measure that improvement. OpenAI-compatible streams release complete, ordered calls early. Only eligible reads can overlap generation. Writes still wait for completion.

## After verification

Six signed-in Codex requests ran with normal narration, followed by six with early connection setup and local replies. Each group contained three five-field forms and three single-button transitions on the same disposable AppKit fixture. The benchmark supplies the starting field values and requests one verified plan. It deliberately uses the model even for buttons that the coordinator can handle locally. Each trial checks the action count and the resulting form values.

| Elapsed milliseconds | Normal reply | Local reply |
| --- | ---: | ---: |
| First trial to turn acceptance | 826 | 81 |
| Median to complete tool arguments | 3,520 | 3,542 |
| Median to verified result | 3,597 | 3,598 |
| Median from verified result to finish | 1,499 | 0.26 |
| Median from request to finish | 5,072 | 3,598 |

The six local replies took 0.22 to 0.49 ms after verification. This interval ends at the agent loop. It excludes display, speech and server cleanup. The times to arguments still include remote generation. The local path skips the final explanation when the first tool proves the entire foreground request. Extra instructions, uncertainty and failed steps keep the normal path. A stopped run cannot report a receipt. After local completion, the next Codex turn starts a fresh server thread with Perry’s conversation history.

The first trial in each group used a fresh process. The second group began connecting during fixture startup. Setup took 75 ms outside the request timer. Launch order, caches and remote conditions differ, so the two first trials cannot establish a typical cold-start speedup. The previous 2,164 ms observation came from a separate run.

## Observation and voice

For “Observe this window” on TextEdit, median time to the first image fell from 288 ms to 137 ms across ten runs per version. The coordinator uses a scripted provider with a 150 ms delay and sends the first image with the request. The preview combines a window capture with a separate accessibility read and requires a fresh observation before input. Requests for actions still use Cua’s live view. The later on-demand control took 435 ms to the image, including the first provider wait.

Talk and dictation share preparation of the same speech locale. The voice catalog loads off the main thread. Eligible speech paths can warm synthesis while the user speaks. In the local audio probe the system voice took 495 ms to the first non-silent buffer cold and 7.5 ms at the warm median. Warm-up took 274 ms. Prerecorded speech took 54 ms at the median to finalize after input ended. Kokoro took 9.52 seconds cold. These are component measurements. They exclude microphone capture and speaker playback.

## Long input in VS Code

Perry requested 10 ms of pacing per character on the Cua typing fallback. Removing that override lets the bundled driver batch key events. In a disposable VS Code text file, five 90-character insertions took 2,150 ms at the median with pacing and 263 ms without it, about 8.2 times faster. The clock includes the driver response and a check of the full editor value. Each trial then saved the file and compared the exact bytes on disk. Launch and saving are excluded from the insertion time. These trials used ASCII. Custom controls that depend on per-key events may behave differently.

A separate experiment overlapped accessibility subscription with validation of short native edits. Its 30 trials had a median of 27.5 ms to insert and 21.3 ms to save, with spikes up to 268 ms and 86 ms. The extra concurrency showed no reliable gain and was removed. The short native path still subscribes before input and checks the exact value after delivery. In the final 30-cycle run, median insert and save times were 17.4 and 15.9 ms respectively. Both still had outliers. 28 inserts and 26 saves finished under 50 ms. See repeat.log.

## Follow-up measurements on the Mac mini

The table uses the latest complete runs in `build/evidence/accelerate`. Local commands start when the coordinator receives the text and end after verification. Each trial used a new thread and a running AppKit fixture. The recording provider received zero requests. The VS Code clock starts at driver execution. Save measurements are separate. Percentiles use nearest rank.

| Operation | Median | p95 | Under 50 ms |
| --- | ---: | ---: | ---: |
| Click and wait for a named change | 18.06 ms | 28.89 ms | 30/30 |
| Set one field | 29.55 ms | 55.54 ms | 27/30 |
| Set two fields, click and verify | 49.53 ms | 65.56 ms | 19/30 |
| Set five fields, click and verify | 58.88 ms | 123.17 ms | 4/10 |
| Insert 90 UTF-16 units in VS Code | 28.70 ms | 36.32 ms | 15/15 |
| Save in VS Code and verify bytes | 20.57 ms | 26.23 ms | 59/60 |

The five-field test uses the same labels and values as the earlier signed-in benchmark. The local command has a strict grammar. A free-form request can still spend seconds waiting for the provider. See `realFinal.log` for FIELDONLY, FIELDPRESS, FIVEFIELD and COMMANDPRESS. The last number on each line is elapsed milliseconds. An earlier run stopped before the first write on a failed accessibility read. All ten final five-field trials passed, including four over 90 ms.

The first bulk prototype split edits into 64-unit chunks. It stopped after verifying the first 64 units of a 90-unit edit. The current path checks that one Unicode key event carries the entire string before posting it and verifies the exact bytes afterward. It handles up to 1,024 UTF-16 units on eligible targets. Set `PERRY_NATIVE_INPUT_BULK=0` to restore the 64-unit limit. A failed save preflight now rechecks the same document and content for up to 150 ms before dispatch. No save is replayed. See `checkSave.log` for 15 trials at each of 63, 64, 65 and 90 units.

During a scripted 150 ms model wait, Perry can start Cua for an identified process without requesting an image. TextEdit dispatch to first actionable image took 270.6 ms with the hint and 292.3 ms without it, ten trials each. The separate inspection preview took 137 ms from turn start and cannot authorize input. See `screen.log`. A live view still requires a driver sample.

The bundled Codex runtime read random digits from JPEGs in both the initial request and a tool result. Perry now passes those JPEGs through by default. Set `PERRY_CODEX_JPEG=0` to convert them to PNG. Standalone first-turn inspections and simple clicks send fewer tool schemas. Steering restores the full set. A change of tool set can require a fresh Codex thread on the next turn. These changes have no measured effect on provider inference time.

With 160 ms of delivered silence and a 20 ms input path, the release policy now waits 45 ms. It keeps the full wait for stale or slow input. The system voice produced its first non-silent buffer in 452 ms cold and 7.18 ms at the warm median. Prerecorded recognition took 57.16 ms at the median after audio ended. See `voice.log`. These probes exclude live microphones, Bluetooth and speaker playback.

## On-device model check

Apple Foundation Models picked a letter from three buttons or X for an ambiguous or missing match. It returned 19 correct answers across 24 trials of eight synthetic prompts. Median response time was 351 ms. The fastest answer took 257 ms. It failed all three duplicate-label cases. No answer was sent to an app.

The first request took 4.62 seconds. Seven further sessions without an explicit prewarm had a 262 ms median. Sixteen fresh sessions with an explicit prewarm and a 300 ms head start had a 355 ms median measured after the head start. This small fixed-order probe cannot establish that prewarming hurts performance. It gives no evidence for letting this model authorize presses. See apple.log.

## Driver scope

Perry uses Cua 0.82.1 with direct, process-scoped MCP. It can wait for changes in live sessions. It does not consume the [daemon’s shared-memory frame ring](https://github.com/trycua/cua/pull/9829). The explicit command runs through macOS accessibility. Neither the Cua transport benchmark nor these results measure general visual reaction time.

## Reproduce on the mini

Run one command at a time from the repository root. The last command uses the signed-in test profile and a disposable form. Add TEST_RUNNER_PERRY_PLAN_BASELINE=1 after env to run the normal-reply control first.

```sh
scripts/test-on-mini.sh scripts/lab/verified-plan-bench.sh -only-testing:PerryTests/CuaLiveTests -only-testing:PerryTests/AgentCoordinatorGroundingTests
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_FIELD_TRIALS=30 scripts/lab/verified-plan-bench.sh --fields
scripts/test-on-mini.sh swift scripts/lab/local-decision.swift
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_REAL_PLAN_REPEATS=10 scripts/lab/verified-plan-bench.sh --observe
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_VOICE_BENCH=1 TEST_RUNNER_PERRY_VOICE_BENCH_RUNS=10 scripts/lab/verified-plan-bench.sh --observe -only-testing:PerryTests/VoiceLatencyBenchTests
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_EDITOR_INPUT_LENGTHS=63,64,65,90 TEST_RUNNER_PERRY_EDITOR_REPEATS=15 scripts/lab/verified-plan-bench.sh --editor-profile
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_EDITOR_LONG_INPUT=1 TEST_RUNNER_PERRY_EDITOR_REPEATS=5 scripts/lab/verified-plan-bench.sh --editor-profile
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_TEST_CODEX_PROFILE=1 TEST_RUNNER_PERRY_LIVE_CHATGPT_TESTS=1 TEST_RUNNER_PERRY_PLAN_MODEL_TRIALS=3 TEST_RUNNER_PERRY_PLAN_BUTTON_TRIALS=3 scripts/lab/verified-plan-bench.sh
```

COMMANDPRESS records the trial index and cumulative milliseconds to tool request, acceptance and return. MODELSTAGE and BUTTONSTAGE record cumulative seconds for the live calls. Local evidence is under build/evidence/decide in final.log, focus6.log and live.log.

The follow-up evidence is under build/evidence/overlap. See paired.log for the model runs, base.log and lastBench.log for screen and short editor trials, longBefore.log and longAfter.log for the typing fallback, after.log for voice components and brain2.log for the interrupted turn and follow-up checks.

## Hold to Talk on the Mac

Perry can prepare a click with a named outcome or a plain field edit as speech arrives. Preparation only parses text. To run locally, the on-device recognizer must confirm the words after release. The transcript must still match the saved request and the observed window must match the pinned process and window. The coordinator discards a mismatched candidate and parses the final request. It checks the focused window while resolving the provider. A successful check avoids fitting a screenshot for the model. The existing agent loop runs the tool on the Talk surface with the usual approval and interruption checks.

Spoken control labels may differ in case. Duplicate labels still block the action, and field values keep their original case. Timeout text, provisional transcripts, alternate microphones and language retries do not qualify for this shortcut. Those turns keep their existing handling. A failed verification after dispatch never triggers an automatic replay.

### Reproduce the audio and UI measurements

Run on the mini from the project root.

```sh
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_TALK_TRIALS=30 TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=10 scripts/lab/verified-plan-bench.sh
```

The audio test generates English speech with macOS say and feeds 1,024-frame buffers at 48 kHz in real time. It releases Talk on delivery of the last buffer above the voice threshold. The start marker is the **start of that buffer**, roughly 21 ms before its end. Device latency is zero in the replay. SpeechAnalyzer, TalkSession, the conversation store, accessibility checks and a disposable AppKit window run on the mini. The test checks one dispatch, one accepted action, the expected label and zero model calls. A scripted provider records any fallback. This excludes physical microphone input, the shortcut gesture, speaker playback and display presentation.

| Interval | Trials | Median | p95 |
| --- | ---: | ---: | ---: |
| Last voiced buffer to app acceptance | 10 | 145.8 ms | 206.8 ms |
| Last voiced buffer to verified result | 10 | 154.4 ms | 214.9 ms |
| Final transcript to verified result, same replays | 10 | 35.8 ms | 51.0 ms |
| Coordinator entry to return, separate prepared text runs | 30 | 24.6 ms | 35.2 ms |

The median release wait was 48.0 ms. Final recognition took another 47.6 ms at the median. Each row uses paired timestamps within a request and interpolated percentiles. The test host lacked microphone permission, so physical microphone latency is unknown. The sample covers two alternating button commands in one app. See build/evidence/voice-plan/wide.log for the runs and loop.log for the permission check.

### Speech finalization on release

Hold to Talk now starts finishing a short recording while the microphone drains. The recognizer can return early, but Perry keeps the result pending. If the tail contains more sound, Perry discards that result and sends the complete recording through a fresh on-device session. The repeated work is speech recognition only. The app action still runs once. A late callback from the old session cannot claim the new session.

Overlap needs a fresh voice sample, a low-latency input, a mono floating-point recording and a complete replay buffer. The six-second cap bounds the work a correction can trigger. If the partial is missing or ends in a risky word such as a negation or a number, the decoder can work during the full wait but cannot shorten it. Continued sound, including background noise, can make a turn slower. Perry refuses to replay an incomplete prefix.

To run the button fixture and six additional speech-only prompts together on the mini, use

```sh
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=10 TEST_RUNNER_PERRY_SPEECH_RELEASE_BENCH=1 \
  scripts/lab/verified-plan-bench.sh -only-testing:PerryTests/AnalyzerRecognitionTests/testPacedReleaseAcrossUtterances
```

The main interval is `voice.released` to `voice.transcript`. The fixture checks that speech was confirmed and the app verified the requested change without a model. The timing report also retains speech samples if a later UI check fails. The historical `voice.audio_end` marker records the end of the microphone drain. With overlap, time from this marker to the transcript measures the remaining wait only. The separate `SPEECHFINAL` lines cover speech alone. None of these replays measure physical microphone delivery.

In the final fixture run, release to confirmed text fell from 95.8 to 71.1 ms median and from 145.9 to 89.5 ms p95. One of 15 final samples came in under 50 ms. The 10 baseline samples and 15 final samples used the same two commands and release rule. The final run took 129.5 ms median from the start of the last voiced buffer through verification. All 15 app changes verified. Two earlier runs each stopped after a single press when the accessibility read failed. The failure did not recur after adding a typed diagnostic, so the cause remains unknown.

See build/evidence/finalize/baseline.log, diagnostic.log and focused.log. The mini skipped the hardware loopback test because the host lacked microphone permission. The six speech-only examples are individual samples. They include a number and a negation and support no conclusions about other accents, languages or noise levels.

## Streaming Hold to Talk on Mac

Perry can now confirm a short English command while Apple is still transcribing. Install the 320 ms [Parakeet Realtime EOU Core ML model](https://huggingface.co/FluidInference/parakeet-realtime-eou-120m-coreml) once, then launch the rebuilt app. The installer downloads 214 MiB of compiled files and vocabulary from a pinned revision and verifies each file. Perry never fetches the model on its own.

```sh
python3 scripts/lab/fetch-streaming-speech.py 320ms --root "$HOME/Library/Application Support/Perry/Speech"
```

Perry starts loading the model in the background. The load took 6.1 seconds on the M4 mini in the measured run. Apple can finish a turn during that time. Keeping two recognizers active costs memory and compute. This experiment did not measure energy use.

On macOS 26 or later, Hold to Talk shares the same converted audio with Apple SpeechAnalyzer and Parakeet. The model advances every 320 ms while you speak. At key release it can immediately process the remaining audio with one shift of silent lookahead. That silence reaches only the model. The microphone must still deliver actual quiet. Skipping the shift clipped “fifty”, “document” and the correction after “click save, no”.

Perry accepts a Parakeet final only if the complete words match Apple's current text, allowing case and a trailing period. The Apple text must match the version that passed the risk check, except for the narrow click-label completion described below. Perry keeps Apple's capitalization. Continued speech discards the early result and triggers a replay of the complete recording. A stale session, dropped audio, another active decoder or a mismatch cannot produce a streaming confirmation. Commands beginning with “set ”, custom vocabulary, long utterances, risky endings and other languages keep the existing Apple path.

### What crossed 50 ms

The same two synthesized English commands alternated 15 times per run in the Mac mini Debug build. Each release followed delivery of the last voiced buffer. The app had already loaded the model before the first click trial.

| Interval | Apple median / p95 | Streaming run 1 | Streaming final |
|---|---:|---:|---:|
| Key release to confirmed text | 71.1 / 89.5 ms | 46.6 / 49.5 ms | 45.6 / 48.9 ms |
| Start of last voiced buffer to confirmed text | 94.2 / 112.6 ms | 69.2 / 72.7 ms | 68.7 / 72.1 ms |
| Confirmed text to verified change | 33.0 / 49.1 ms | 40.2 / 68.1 ms | 45.9 / 68.2 ms |
| Start of last voiced buffer to verified change | 129.5 / 153.9 ms | 110.8 / 139.2 ms | 113.6 / 140.3 ms |

Each column reports median / p95. The final build also checks for an Apple revision after the risk check. Perry accepted Parakeet on all 30 streaming trials. Fourteen per run cleared 50 ms from release, up from one with Apple alone. The two misses took 52.8 and 51.1 ms. Every command caused one verified press without a planner request. The verification stage took longer in the newer run. Separate runs cannot establish why. The earlier aborted run in race.log hit a truncated screen read before audio trials began.

Only two of six additional speech examples cleared 50 ms. The first calendar request took 280 ms while the model loaded. The number and negation took 151 ms each. All six passed their content checks. The test host lacked microphone permission, so these results exclude physical mic and Bluetooth delivery.

### Reproduce on the mini

```sh
scripts/test-on-mini.sh python3 scripts/lab/fetch-streaming-speech.py 320ms
scripts/test-on-mini.sh bash -c 'export TEST_RUNNER_PERRY_STREAMING_SPEECH_DIR="$PWD/build/speech/320ms" TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=15; scripts/lab/verified-plan-bench.sh'
```

The benchmark fails if the requested streaming run accepts no streaming finals. Compare build/evidence/finalize/diagnostic.log with build/evidence/streaming/verified.log and build/evidence/streaming/final.log. The separate phrase checks are in focused.log.

### Model selection

In variants.log, the 160 ms Parakeet variant misheard “Click overview” even with extra context. The 320 ms version preserved the expected words on 12 clips, including repeats. The [publisher's M2 evaluation](https://huggingface.co/FluidInference/parakeet-realtime-eou-120m-coreml) also favors 320 ms on LibriSpeech test-clean. Neither test predicts accuracy for an individual speaker.

The following candidates were researched only. [Parakeet Unified](https://huggingface.co/FluidInference/parakeet-unified-en-0.6b-coreml) offers capitalization and punctuation at 0.6B parameters. [Nemotron 3.5 multilingual](https://huggingface.co/FluidInference/Nemotron-3.5-ASR-Streaming-Multilingual-0.6b-CoreML) is the next language coverage candidate. Its smallest listed streaming tier is 560 ms. [Moonshine Streaming Tiny](https://huggingface.co/moonshine-ai/moonshine-streaming-tiny) and [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) merit a memory comparison if a new runtime is acceptable.

For controls that macOS Accessibility cannot identify, compare [UGround V1 2B](https://huggingface.co/osunlp/UGround-V1-2B) and [Offstage macOS Ground v2](https://huggingface.co/exla-ai/offstage-macos-ground-v2-4b-mlx-8bit) on cropped screenshots. Offstage reports 879 ms on 73 native controls on an M5 Max. Keep that inference off the path for clearly labeled controls. Measure correct targets, abstentions and latency before using predictions for any clicks.

## Execution and verification after speech

The main measurement starts when Hold to Talk has confirmed the transcript. It ends when the plan has read the application again and verified the requested change. The fixture independently records the press inside the AppKit handler. It requires exactly one press, the correct resulting button title and zero planner requests. Speech finalization, key release and the last voiced buffer have separate clocks.

### What moved off the critical path

In seven diagnostic trials, the initial check for a local command took 10.0 ms median of the 13.8 ms from routing to plan entry. Waiting for a complete command at key release saved no work on four attempts. The fourth also hit an incomplete Accessibility read after a single press. See build/evidence/execution/profile.log and overlap.log.

When a partial starts with “click” or “tap”, Perry can now scan the pinned window while speech finishes. This scan reads labels without requesting text field values. It cannot authorize a press. Perry discards the result if it arrives too late. The final command must independently compile as a click with a named outcome. The app, window, title and target must match, and the scan must be less than 200 ms old. Perry still checks the live window, button, expected outcome, consent and run controls before dispatch.

After posting a window click, Perry waits for an Accessibility event for up to 12 ms. A notification only wakes the reader. The full read still has to prove the expected change. A disappearing node can restart the read once within its original deadline. An ambiguous or changed window, depth limit or node limit still fails. A read failure never repeats the action.

| Maximum wait for a notification | First reads still pending | Median | p95 |
|---|---:|---:|---:|
| None | 9 of 10 | 35.1 ms | 42.5 ms |
| 5 ms | 6 of 10 | 37.4 ms | 40.6 ms |
| 12 ms | 0 of 10 | 30.5 ms | 37.2 ms |

These sequential trials in scan.log, event.log and event12.log compare the same two spoken commands. Scheduling varied between runs. Apps that emit no useful notification can pay the full wait. Immediate read-only checks now subscribe only when the first read is pending, then read again to catch a change during registration.

### Other workloads

The mini ran the wait tool on disposable Finder and TextEdit windows. The first check starts after window discovery. It excludes app launch. Each app had three first checks and 45 warm checks. In lazy.log, Finder first and warm p95 were 42.8 and 27.6 ms. TextEdit measured 16.4 and 49.3 ms. In apps.log, before deferring subscriptions, those pairs were 57.7 / 23.2 ms and 18.8 / 48.7 ms. Three first checks give little evidence about the long tail.

Separate form trials time the coordinator through return. The 30 single edits took 30.0 ms median and 44.5 ms p95. Two edits followed by a press took 56.2 ms median and 74.0 ms p95 over 30 trials. Ten five-field trials took 75.6 ms median and 115.3 ms p95. Each mutation needs its own readback. These workloads still need work.

### Reproduce the speech check

Install the 320 ms model on the mini using the command above. The optional check requires a complete transcript-to-verification pair in every recorded speech run and an interpolated p95 strictly below 50 ms.

```sh
scripts/test-on-mini.sh bash -c 'export PERRY_GATE_EXECUTION=1 TEST_RUNNER_PERRY_STREAMING_SPEECH_DIR="$PWD/build/speech/320ms" TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=30; scripts/lab/verified-plan-bench.sh'
```

### Completed runs and interruptions

Both completed runs used 30 paced replays of two alternating commands on an M4 mini. The baseline used 15. All 30 trials in the latest build reused the early scan, made exactly one press and verified the resulting title without a model request.

| Interval | Baseline median / p95 | First run median / p95 | Latest median / p95 |
|---|---:|---:|---:|
| Routing to plan entry | 14.2 / 19.1 ms | 3.5 / 10.8 ms | 3.7 / 4.3 ms |
| Confirmed text to verification | 45.9 / 68.2 ms | 32.4 / 44.9 ms | 31.1 / 42.7 ms |
| Last voiced buffer to verification | 113.6 / 140.3 ms | 99.7 / 112.3 ms | 99.4 / 112.4 ms |

The first complete run in build/evidence/execution/final.log had a single 889.9 ms outlier, including 830.9 ms before routing. Its cause remains unknown. In checked.log, after adding finer timing markers and handling stale nodes during preparation, the longest pre-routing interval was 2.8 ms and the slowest text-to-verification interval was 47.6 ms. From key release, verification took 76.4 ms median and 89.4 ms p95. Physical microphones, speech from other speakers and model-led actions remain unmeasured here.

Two intervening runs stopped early. In confirm.log the mini ran out of space saving input after 12 successful trials. In rerun.log the local route declined the twentieth command. The test planner received a request and no press occurred. Those runs remain separate from the two completed samples. The test now reports whether the window check failed, a node could not be read or the button did not meet the plan preconditions. See build/evidence/streaming/final.log for the baseline.

## Hold to Talk through a verified click

The replay clock now starts at the end of the final active millisecond in the 48 kHz clip. It scans the same samples in 48-frame blocks with RMS above 0.001, independent of tap boundaries. The test releases the key as soon as the callback containing that sample arrives. The earlier `voice.last_buffer` measure starts at the beginning of an entire active buffer and changes with buffer size. The report keeps both clocks.

The two inputs alternate between “Click Overview and wait for Details” and the reverse. The test plays synthesized speech at real speed through the conversion, Apple recognition and optional Parakeet paths. It uses a separate AppKit fixture, checks the application's own acceptance timestamp and requires the expected new label. Every turn must confirm the speech, complete with one press, and make zero requests to the test planner. This isolates local voice commands. Hardware delivery, user reaction, remote planning, arbitrary app behavior and audible feedback are outside the test.

### Fixed-clock comparison on the M4 mini

Both runs used the same Debug host with FluidAudio compiled with `-O`. The control used the original capture and verification code. These are separate samples. Percentiles describe elapsed times from the same audio boundary.

| Milestone | Control, 10 trials, median / p95 | Updated, 15 trials, median / p95 |
|---|---:|---:|
| Key release | 17.0 / 21.7 ms | 1.3 / 2.3 ms |
| Confirmed words | 60.8 / 65.4 ms | 43.1 / 47.4 ms |
| App accepted press | 88.4 / 99.8 ms | 70.5 / 77.2 ms |
| Perry verified result | 97.3 / 106.0 ms | 77.7 / 89.6 ms |

The median fell 19.6 ms. The largest measured change was delivery of the last buffer. No complete turn cleared 50 ms. Confirmation to verification was 34.3 ms median and 45.1 ms p95 in the updated run. See `build/evidence/voice-action/control10.log` and `proof.log`.

- Hold to Talk requests 192 frames for mono Float32 capture eligible for overlapping recognition. That is 4 ms at 48 kHz. Other consumers keep 1024. A refused small tap retries the default. The actual device can deliver a different size. Smaller callbacks mean more frequent work and less time in the decoder's 64-buffer queue.
- The 40 ms quiet check compares against an absolute deadline. Subtracting two uptime values at 300,000 seconds produced 0.039999999979 seconds for exactly 40 ms of audio and could cost another callback.
- The AX scan requests children together with attributes when the previous read had to fetch a small child list separately. The hint only changes the query. Perry checks the live controls before dispatch and reads the app again after the press. The before and after timings do not isolate a reliable speedup for this change alone.
- The guard still overlaps both decoder passes. A standalone model flush near 14 ms increased to about 39 ms after a 100 ms gap. CPU-only execution and Core ML fast-prediction specialization lost on these runs. Shortening the quiet interval provided little benefit. Skipping the second pass lost “cancel” in the correction clip. None of these experiments shipped.

The first combined runs lost foreground during non-speech tests in `early.log` and `control.log`. The voice gate isolates speech turns from the unrelated form and button loops. In `checked.log` one turn had no accepted click. Confirmation lagged 320.6 ms after audio collection, and persistence took 396.7 ms. The cause remains unknown. That run failed and is separate from the successful correctness runs.

### Reproduce the full-path gate

With the model installed on the mini, run the command below. The performance check exits nonzero for missing turns, missing verification or p95 at or above 50 ms, even if XCTest passes. The normal build uses Debug defaults.

```sh
scripts/test-on-mini.sh bash -c 'export PERRY_GATE_VOICE_ACTION=1 TEST_RUNNER_PERRY_STREAMING_SPEECH_DIR="$PWD/build/speech/320ms" TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=30; scripts/lab/verified-plan-bench.sh'
```

### Normal Debug validation

In `build/evidence/voice-action/full.log` the 30 paced turns measured 46.0 ms median / 48.8 ms p95 to confirmation, 72.0 / 81.3 ms to app acceptance, and 79.6 / 90.6 ms to verification. All 30 verified one press, reused the read-only preflight and avoided planner calls. Zero were under 50 ms end to end. After confirmation all 30 cleared 50 ms, with a median of 33.5 ms and p95 of 42.6 ms.

The local Debug build passed. The mini passed 136 focused XCTest cases and 12 reporter checks. The microphone loopback test skipped because the host lacks permission. Six additional phrases all transcribed with their required words, including “Do not send that message.” Three took 151 to 153 ms from release to confirmation. These were recognition checks only.

At the current 33.5 ms median for execution, a 50 ms turn would leave about 16.5 ms for speech. Shortening the decoder alone cannot get there while the 40 ms quiet check remains on the critical path. A future endpoint must demonstrate that it preserves corrections and trailing words across live microphones before it can replace that check.

The separate non-speech stress run stopped on button trial 55 with a screen-read failure after a 230 ms verification in `regression.log`. The rerun with markers enabled passed all 46 cases, including 60 forms, 60 direct buttons and 30 command presses in `regression-check.log`. Foreground loss and intermittent stalls still need investigation. The repeat does not establish that they are fixed.


## Decoding during a held pause

A short English command such as “Click Overview and wait for Details” can use the pause before key release. The local streaming model must be installed. The software sees only the audio delivered so far. It cannot know when the speaker has finished.

1. After 16 ms of delivered quiet and a complete click with an explicit expected label, let Parakeet run both remaining decoder passes. Apple keeps listening. A new sound, a discontinuity, an incompatible revision or lost audio invalidates the early result. If the user starts speaking again, Apple's live path can take longer because the second decoder has already finished.
2. Release still requires the usual audio checks. This baseline used a 40 ms quiet requirement. The adaptive endpoint below narrows it for eligible commands. When Apple and Parakeet agree on the complete command, Apple may have added a period or completed the last word of the expected label since the check. The button must remain identical. A new word, number or negation cannot take this shortcut. A correction after release goes through the existing retained-audio checks.
3. A recognizable click can start a label-only Accessibility scan of the pinned, unprotected window. The snapshot expires after 200 ms. For a confirmed plan that needs preparation, Perry can read the target while the message saves if the observation and thread policy allow it. Dispatch still waits for persistence, policy and a fresh read. A single Accessibility request now rechecks window membership and control attributes together. Perry verifies the resulting state separately.

### Reproduce the two clocks

Run each command separately. The first releases on the callback containing the final active millisecond. The second keeps the key down for 80 ms longer. Both gate on speech end to verified action. Neither gate subtracts the hold or the time spent decoding.

```sh
scripts/test-on-mini.sh bash -c 'export PERRY_GATE_VOICE_ACTION=1 TEST_RUNNER_PERRY_STREAMING_SPEECH_DIR="$PWD/build/speech/320ms" TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=30; scripts/lab/verified-plan-bench.sh'
scripts/test-on-mini.sh bash -c 'export PERRY_GATE_VOICE_ACTION=1 TEST_RUNNER_PERRY_STREAMING_SPEECH_DIR="$PWD/build/speech/320ms" TEST_RUNNER_PERRY_TALK_AUDIO_TRIALS=30 TEST_RUNNER_PERRY_TALK_RELEASE_LAG_MS=80; scripts/lab/verified-plan-bench.sh'
```

Read `fixture.speech -> plan.verified` for the full path. Read `voice.released -> plan.verified` for the time after key-up. The fixture records its own acceptance time and requires exactly one press after release, the expected label and zero planner requests. The extra delay is synthetic. It is not an estimate of typical human timing. Unscoped decoder intervals reset at each analyzer start so a flush that precedes release cannot pair with the previous turn's release.

### Mac mini results

Debug build, local English recognition, synthesized 48 kHz clips, one AppKit fixture. All times below are milliseconds, median / p95. The baseline and updated trials ran separately under variable system load.

| Release | Trials | Speech end to proof | Release to words | Release to proof | Proof under 50 ms after release |
|---|---:|---:|---:|---:|---:|
| Immediate, before | 30 | 79.6 / 90.6 | 44.6 / 46.6 | 77.8 / 88.3 | 0 |
| Immediate, updated | 30 | 81.5 / 95.2 | 45.7 / 48.3 | 80.2 / 93.6 | 0 |
| 80 ms hold, before | 6 | 184.3 / 223.7 | 72.0 / 106.2 | 102.9 / 143.1 | 0 |
| 80 ms hold, updated | 30 | 137.9 / 146.0 | 11.2 / 20.8 | 55.9 / 64.3 | 7 |

Both updated runs failed the 50 ms speech-to-proof gate. Each verified 30 single presses with no planner request. After an 80 ms hold the decoder started its final passes a median 64.3 ms before release and the app accepted 20 of 30 clicks within 50 ms of release. Only seven had verified by then. Do not introduce a hold to get these numbers. Immediate release remains faster overall. The six-trial delayed baseline is small.

Immediate release showed no improvement. In that run, audio drain took 40.1 ms from release at the median, and words were confirmed 47.6 ms after speech ended. From confirmed words to proof took another 35.3 / 47.6 ms. These are separate distributions. Their percentiles do not add. Label scans were reused in 29 of 30 immediate and 25 of 30 held trials. These runs do not isolate the impact of batching AX reads or of preparing fields during a save.

Evidence lives under `build/evidence/overlap/` in `baseline80.log`, `held.log`, `immediate.log`, `release-check.log` and `regression-ax.log`. The earlier immediate baseline is `build/evidence/voice-action/full.log`. The final immediate run passed 147 XCTest cases and 13 timing-report tests. The microphone drill skipped because the test host lacks permission. The correction after a pause invalidated the early result. All 46 non-voice regression tests passed. Neither physical microphone latency nor general remote model latency was measured.


## Adaptive quiet time for spoken clicks

The microphone and both decoders work in parallel. Reducing the quiet requirement only helps when the complete words are already available. For a local click with a named result, Perry now listens for a completed streaming decode as well as incoming audio. The decoder can wake the check between taps. It cannot trigger a click.

The early exit requires all of the following.

- The current Apple transcript and the completed Parakeet result agree on the whole click and expected label. No field edits, risky endings, pending Apple final or failure, stale stream, invalidated prediction or missing replay audio qualify.
- The input reports at most 12 ms of latency. At least four quiet callbacks followed the last voiced buffer without a gap above 8.1 ms. The newest buffer is at most 12 ms old. Buffer timestamps must cover at least 24 ms from the last voiced buffer and at least 20 ms after key release.
- The caller still checks the retained tail before accepting the result. The usual 40 ms check or longer fallback covers other turns. If no first partial was available at release, a late, agreed click can now avoid the full fallback.

A finite quiet interval cannot predict future words. Resuming after the microphone stops can still miss a correction. A small burst of background noise can also discard a click. Test with the intended device before relying on the shorter interval. The mini's test host lacks microphone permission.

### Correction after release

The fixture appends 20 ms of quiet followed by a synthesized “No, cancel that” after key release. Both the prior build and the first prototype returned the original click as a confirmed command. The 150 ms fallback had captured only the onset of the correction. When a click is pending and captured sound resumes after at least 12 ms of post-release quiet, Perry now stops the turn. It returns neither the old command nor a local plan. The test requires an empty transcript so no planner can act on it either. Ordinary dictation still has the retained-audio replay path.

### What the timing experiments ruled out

In lab-only trials a fixed 12 ms wait still left median decoder times of 42.1 ms on CPU, 39.5 ms on CPU and Neural Engine, and 52.9 ms on CPU and GPU. The runs had 6, 8 and 6 turns with optimized FluidAudio and a short latency-critical activity. No trial passed the full-path target. The 320 ms model advances 5,120 samples through a 10,080-sample window. A single pass can leave speech outside the valid output. Both passes remain enabled.

A fresh Accessibility scan now reads the root node and window geometry in the same query. The final window checks, control identity, hit test, and fresh proof of the changed label remain in place. We did not isolate an independent speedup for this change.

### Results on the Mac mini

Each standard Debug run replayed 30 paced synthetic commands with immediate key release. The two commands alternated the Overview and Details labels. The AppKit fixture recorded each press and Perry read the changed label. All 30 adaptive trials produced exactly one correct press after release without a remote planner. None reached verified completion in under 50 ms.

| Interval in ms | Prior median | Adaptive median | Prior p95 | Adaptive p95 |
| --- | ---: | ---: | ---: | ---: |
| Speech end to confirmed words | 47.6 | 43.0 | 50.0 | 45.9 |
| Speech end to app acceptance | 72.7 | 68.3 | 82.0 | 77.0 |
| Speech end to verified change | 81.5 | 77.0 | 95.2 | 87.5 |
| Key release to last audio | 40.1 | 39.9 | 40.8 | 40.6 |
| Confirmed words to verified change | 35.3 | 33.6 | 47.6 | 45.5 |

Audio collection and decoding overlap. The median audio interval moved by just 0.2 ms. These two runs cannot attribute the 4.5 ms difference in overall medians to the shorter guard. Agreement may arrive too late to shorten the wait. The agreement marker alone does not prove an early exit. Three of six extra recognition probes still took about 151 ms, including the number and negation cases.

A separate 15-turn run with the app and FluidAudio compiled with optimization reached 67.4 ms median and 82.5 ms p95. None finished below 50 ms. The ad-hoc test host required Debug's runtime settings to load Sparkle. No signing or runtime changes shipped. The next experiment should move more decoder work before release and measure how often the final audio invalidates it. Keep the corrected-command trials and the independent acceptance and verification timestamps.

Use the immediate-release command above with the 320 ms model. Compare local logs under `build/evidence/overlap/immediate.log`, `build/evidence/endpoint/final.log` and `build/evidence/endpoint/app-opt-check.log`. The benchmark returns nonzero when the voice p95 misses 50 ms even if the correctness suite passed.
