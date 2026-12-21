# Audit C: voice, realtime, home, integrations, shortcuts and settings

Date: 2026-11-12. Scope: E8 (voice controllers and the perry-voice base), E9 (realtime voice), E10 (home, suggestions, scheduler), E13 (integrations and OAuth) and E14 (shortcuts and settings). Rows: `desktop/parity/app-tests.tsv`.

I edited no source and no test. Mutation patches are in my Mac scratchpad and copied under `build/evidence/mutations/audit-c/`. Every mutation ran on the PC with `desktop/scripts/test-on-pc.sh --mutate`. The owner stopped mutation work before round 2 finished, so round 2 is marked "not run" below. No run called a model provider or a third-party service.

## Counts

| Item | E8 | E9 | E10 | E13 | E14 | Total |
|---|---|---|---|---|---|---|
| Swift tests compared with their Rust twin | 74 | 72 | 85 | 81 | 65 | 377 |
| Missing in `test-parity.sh` | 0 | 0 | 0 | 0 | 0 | 0 |
| Weakened or vacuous, material | 1 | 0 | 0 | 0 | 0 | 1 |
| Weakened, minor or substituted without a record | 1 | 0 | 0 | 0 | 1 | 2 |
| Substituted with a DIVERGENCES record | 1 | 0 | 0 | 1 | 0 | 2 |
| Mutations and probes run by this audit | 3 | 4 | 4 | 6 | 3 | 20 |
| Mutations no named test caught | 3 | 0 | 2 | 6 | 3 | 14 (1 of them equivalent) |
| Probes that reproduced a defect | 0 | 1 | 1 | 0 | 0 | 2 of 2 |

How I covered every row: a script paired each Swift test with its Rust twin by name, the same way `test-parity.sh` does (377 pairs, 0 unmatched). For each pair it pulled every assertion line from both bodies with a string-aware brace matcher. I read the assertion lines of all 377 pairs side by side. I read the full bodies of every pair whose assertion count fell, whose Rust body used a `testing::` fake where Swift used a real type, or whose name mentions a live system (41 pairs).

## Findings, most severe first

| # | Sev | Finding | Swift | Rust | Evidence | What a fix must prove |
|---|---|---|---|---|---|---|
| 1 | High | A device change, a default-input change or an unmute opens the microphone with no turn. This happens after Talk warm-up, or after a turn is discarded. Audio then streams to the realtime provider unasked. This breaks the port's recorded claim that "the mic now opens only in begin_input". | `App/Realtime/RealtimeVoiceSession.swift:901-914` (same rule, but Swift's mic was already open from `start()`) | `perry-voice/src/realtime/session.rs:1494-1522`, `:1016-1028`; claim in `perry-voice/tests/realtime_divergences_tests.rs:4-5` | Probe P1 (warm up, wait for Listening, send `DevicesChanged`) fails at `realtime_provider_tests.rs:347`, "a device change opened the microphone with no turn", on Windows and Linux | A test warms up, sends each route event (devices changed, default input changed, unmute), and asserts `audio.input.started` stays empty. A second test does the same after `discard_input`. A third shows a route change during a real turn still reopens the mic. |
| 2 | Medium | On the normal path, a Stop during the answer leaves the thread with no pending question but still marked stopping, across the awaited refresh. The section 4.5 fix covers only the early path. | `App/Home/HomeController.swift:571-577` (the `defer` at 549 runs last) | `perry-engine/src/home/controller.rs:1274-1280` | Probe P2 (gate the provider, stop during the answer, release, count bad states in `on_change`) fails at `home_stop_safety_tests.rs:82` on Windows | The P2 test passes: no published state has the thread stopping with its pending question cleared. |
| 3 | Medium | E9's K2 survivor is still open. No test reaches the API-key redaction of socket and handshake errors. E9 has no progress.md entry and no row in status.md's mutation table. | n/a | `perry-voice/src/realtime/transport.rs:115-120` | `build/evidence/mutations/e9/E9-round2.log:5-6`: "K2 ... MISSED: every test passed" | A socket test makes the scripted server fail the handshake with the key echoed in the body or URL, and asserts the error text has `[redacted]` and not the key. |
| 4 | Medium | Clipboard text with no recognized key prefix is sent to a provider as a voice key. The `provider_for_key` gate in the clipboard watch has no test. | `App/Settings/VoiceKeyCapture.swift:55` | `perry-engine/src/settings/voice_key_capture.rs:163` | C3 MISSED in round 1 (Windows) | A test copies a non-key string while waiting and asserts `verify` is never called. |
| 5 | Medium | The checks that stop dictation learning from reading a secure field or a field in another app have no test. | `App/Voice/DictationInsertion.swift:181-190` | `perry-engine/src/voice/insertion.rs:245-255` | B1 and B2 MISSED in round 1 (Windows) | Two tests move focus after insertion, one to a secure field and one to another process, and assert `focused_value` is never read and nothing is learned. |
| 6 | Medium | The check that drops a dictation when its task changed has no test in the named targets. | `App/Voice/DictationInsertion.swift:19` | `perry-engine/src/voice/insertion.rs:69-75` | B3 MISSED in round 1 (Windows) | A test changes `executing_task_id` mid-dictation and asserts no insertion and the "task changed" status. |
| 7 | Medium | Cancelling a spatial circle cancels its spoken description. No test anywhere calls `cancel_selection`. | `App/SpatialSelectionController.swift:68` | `perry-engine/src/shortcuts/spatial_selection.rs:126` | C1 MISSED in round 1 (Windows). `grep cancel_selection` over every crate's tests: no hits | A test starts a description, cancels the selection, and asserts the description task is cancelled and nothing is spoken. |
| 8 | Medium | Three OAuth safety checks have no test in the named targets: the device-flow verification URL must be safe (A2), the device code's lifetime must end polling (A5), and `&` and `=` in authorization-URL values are encoded (A4). | `App/OAuthCoordinator.swift:236`, `:242`, `:212` | `perry-engine/src/integrations/oauth.rs:333`, `:338`, `:455` | A2, A5 and A4 MISSED in round 1 (Windows). Round 2 would have added `custom_connectors_sign_in_tests`, which mentions the device flow. It was not run. | Tests for an `http://` or foreign verification URL (rejected, nothing opened), a short `expires_in` (returns `DeviceCodeExpired`), and a value containing `&`, `=` and `+` (exact encoded query). |
| 9 | Medium | Two scheduler and suggestion fixes have no test: an unsaved run record keeps a pause made during the run (D3), and suggestions turned off mid-research stop before the next service (D2). | `App/PerrySchedulerController.swift:81-92`; `App/SuggestionController.swift` | `perry-engine/src/home/scheduler.rs:155`; `perry-engine/src/home/suggestions.rs:243` | D3 and D2 MISSED in round 1 (Windows) | A test fails the save, pauses, then ticks, and asserts the helper stays paused. Another turns suggestions off after the first service and asserts no second research call. |
| 10 | Medium | `AnalyzerRecognitionTests` are vacuous. Swift ran the real SpeechAnalyzer on `say` audio. Rust feeds a `ScriptedSpeechToText` that returns the expected words, so the transcript assertions cannot fail. Neither DIVERGENCES list records this, and no `live_` twin exists. | `AppTests/AnalyzerRecognitionTests.swift:8`, `:49` | `perry-voice/tests/analyzer_recognition_tests.rs:42`, `:89` | Read: lines 44 and 92 build `ScriptedSpeechToText` | Record the substitution in `stt::DIVERGENCES` and add a `live_` test that runs the platform recognizer on recorded audio, or assert only what the tap path itself computes. |
| 11 | Low | Saving a voice key clears the clipboard only if it still holds the key. That check has no test. | `App/Settings/VoiceKeyCapture.swift:67` | `perry-engine/src/settings/voice_key_capture.rs:181` | C2 MISSED in round 1 (Windows) | A test copies a key, changes the clipboard before verification finishes, and asserts the new text survives. |
| 12 | Low | Two checks have no test: refresh refuses an empty client ID (A6), and allowed paths refuse a backslash (A1). For A1, the path is percent-decoded before the check (`catalog.rs:312`), so `%5C` reaches it. The `..` check limits the harm. | `App/RemoteIntegrationClient.swift`; `App/RemoteIntegrationCatalog.swift` | `perry-engine/src/integrations/client.rs:170`; `catalog.rs:225` | A6 and A1 MISSED in round 1 (Windows) | A refresh test with `clientID: ""` (the legacy-token case) expects `AuthenticationRequired` and no request. A policy test with `/allowed/x%5Cy` expects refusal. |
| 13 | Low | Talk replaces a failed realtime session without calling `stop()`, so its transport close and pipeline stop are skipped. The mic is already closed on that path. | `App/Talk/RealtimeTalkVoice.swift:90-97` (same in Swift) | `perry-voice/src/realtime/talk_voice.rs:167-176` | Read | A test fails the receive loop, triggers `ensure_session`, and asserts the old transport saw `close`. |
| 14 | Low | `record` keeps a stale `unsaved_records` entry when the helper's schedule was removed during the run. | n/a (Rust addition) | `perry-engine/src/home/scheduler.rs:225` | Read: the `else { return }` skips the removal at 222 | A test fails a save, removes the schedule, re-adds one, and asserts the old record is not applied. |
| 15 | Low | `MicCaptureTests.testATapAVAudioEngineRefuses...` tests permission denial instead of a refused second tap. This is not recorded. | `AppTests/MicCaptureTests.swift:6` | `perry-voice/tests/mic_capture_tests.rs:9` | Read | Record it in `stt::DIVERGENCES`, or test that a second capture on a busy device returns an error. |
| 16 | Low | `SettingsPageTests.testRecoveryLinksNameTheNewPage` tests `SettingsPage::recovery_title`, not the failure-recovery links. | `AppTests/SettingsPageTests.swift:37` | `perry-engine/tests/settings_page_tests.rs:53` | Read | Assert on the recovery link a failure produces. |
| 17 | Low | progress.md says `perry_engine::voice::DIVERGENCES` has 14 entries. It has 15. | n/a | `perry-engine/src/voice/mod.rs` (`[(&str, &str); 15]`); `progress.md:281` | Read | Update the count. |
| 18 | Low | The `+` encoding divergence states "`&` and `=` are encoded as in Swift" as fact. No Swift run supports that. | `App/OAuthCoordinator.swift:212` | `perry-engine/src/integrations/mod.rs:40` | See the claims table | A Swift run of `URLComponents.queryItems` on `a+b&c=d e`, with its output quoted. |
| 19 | Info | A3 is an equivalent mutant. `exchange` is private, and its only caller, `sign_in`, runs `require_safe_endpoints` at `oauth.rs:159` on the same definition. | n/a | `perry-engine/src/integrations/oauth.rs:387`, `:159`, `:266` | Read | Nothing. |

### Notes on the findings

- Finding 1 is worse than the Mac defect it replaced only in one way: the Mac opened the mic at launch on purpose, while the port claims it does not. The person has no visible turn when it happens.
- Mutation survivors in findings 4 to 9, 11 and 12 count against the 15 named test targets of round 1. Round 2 added 14 more related targets and was cancelled, so a few may be caught by files I did not run. I grepped those files: only `custom_connectors_sign_in_tests` (device flow) and `talk_safety_tests` (`is_secure`) touch the same code, so A2, A5 and B1 are the ones most likely to change.
- The Linux half of round 1's perry-engine run never reported. Its log stops while waiting on the WSL compaction lock. So the perry-engine verdicts are Windows only. perry-voice ran on both.
- Swift has no test for most of these checks either (A2, A4, A5, B1-B3, C1-C3). The port copied the gap.

## Mutations

Patches target safety checks that the existing E8, E9, E10, E13 and E14 runs did not mutate. E10's 21 patches in `build/evidence/mutations/E10-patches` cover different lines. Two probes (P1, P2) add a test that asserts the correct behavior. For a probe, "caught" means the new test fails, so the defect is real.

Round 1: perry-engine (16 patches, Windows only), run `build/evidence/pc-tests/20261112-155634-perry-engine-mutate`. perry-voice (4 patches, Windows and Linux), run `build/evidence/pc-tests/20261112-162623-perry-voice-mutate`. Copies, patches and logs: `build/evidence/mutations/audit-c/`.

| ID | Pkg | File:line | Mutation | Windows | Linux | Round 2 (wider targets) |
|---|---|---|---|---|---|---|
| A1 | E13 | `integrations/catalog.rs:225` | Allow a backslash in read paths | MISSED | not run | not run |
| A2 | E13 | `integrations/oauth.rs:333` | Open an unsafe device-flow verification URL | MISSED | not run | not run |
| A3 | E13 | `integrations/oauth.rs:387` | Drop the safe-endpoint check in `exchange` | MISSED (equivalent) | not run | not run |
| A4 | E13 | `integrations/oauth.rs:455` | Leave `&` and `=` bare in authorization URLs | MISSED | not run | not run |
| A5 | E13 | `integrations/oauth.rs:338` | Ignore the device code's expiry | MISSED | not run | not run |
| A6 | E13 | `integrations/client.rs:170` | Refresh with an empty client ID | MISSED | not run | not run |
| B1 | E8 | `voice/insertion.rs:248` | Learning reads a secure field | MISSED | not run | not run |
| B2 | E8 | `voice/insertion.rs:247` | Learning reads another app's field | MISSED | not run | not run |
| B3 | E8 | `voice/insertion.rs:70` | Deliver dictation after the task changed | MISSED | not run | not run |
| C1 | E14 | `shortcuts/spatial_selection.rs:126` | A cancelled circle is still described | MISSED | not run | not run |
| C2 | E14 | `settings/voice_key_capture.rs:181` | Always clear the clipboard after saving a key | MISSED | not run | not run |
| C3 | E14 | `settings/voice_key_capture.rs:163` | Treat any copied text as an OpenAI key | MISSED | not run | not run |
| D1 | E10 | `home/suggestions.rs` | Ignore quiet hours | caught (`suggestion_controller_tests`) | not run | not needed |
| D2 | E10 | `home/suggestions.rs:243` | Drop the enabled re-check mid-research | MISSED | not run | not run |
| D3 | E10 | `home/scheduler.rs:155` | An unsaved record drops a pause | MISSED | not run | not run |
| P2 | E10 | probe in `home_stop_safety_tests.rs` | Stop during the answer leaves "stopping" with no pending question | caught: defect reproduced (`:82`) | not run | not run |
| E1 | E9 | `realtime/provider.rs` | A pre-provider key moves to an explicitly chosen provider | caught | caught | not needed |
| E2 | E9 | `realtime/session.rs` | Route change reopens the mic after a turn ended | caught | caught | not needed |
| E3 | E9 | `realtime/provider.rs` | Another family's stored model is sent | caught | caught | not needed |
| P1 | E9 | probe in `realtime_provider_tests.rs` | A device change opens the mic with no turn | caught: defect reproduced (`:347`) | caught: defect reproduced | not needed |

Totals: 20 patches run (18 mutations, 2 probes). Mutations: 4 caught, 14 missed, of which 1 is equivalent (A3), so 13 real survivors on the named targets. Probes: 2 of 2 reproduced their defect. The baseline passed on every named target before mutation. The cancelled round 2 log is `build/evidence/mutations/audit-c/run-engine2-cancelled.log`.

## Claims

| Claim | Verdict | Evidence |
|---|---|---|
| E13: authorization URLs percent-encode `+`, and `&` and `=` are encoded as in Swift (`integrations/mod.rs:40`) | `+`: confirmed. `&` and `=`: unverified | Rust `query_encode` (`oauth.rs:454-465`) gives `a%2Bb%26c%3Dd%20e` for `a+b&c=d e`. Swift sets `components.queryItems` (`OAuthCoordinator.swift:212`). Apple documents `+` as a valid query character that `queryItems` leaves bare (developer.apple.com/documentation/foundation/nsurlcomponents/queryitems; zenn.dev/kntk/scraps/abb9d6bc62fd80; Stack Overflow 31577188). I ran no Swift, so the `&` and `=` half rests on documentation alone. No catalog value contains `+` today. The claim is in DIVERGENCES, not in progress.md (`progress.md:684` is about form bodies). |
| Realtime mic opens and closes correctly on every path | Refuted | Open: `start()` (dictation, `voice/controller.rs:386`) and `begin_input`. Also, wrongly, route recovery after warm-up or discard (finding 1, probe P1). Close: `stop_input_audio` on receive error, shutdown, discard and mute. A failed Talk session is swapped without `stop()` (finding 13). |
| Mac defect at `RealtimeTalkVoice.swift:81` (warm-up streams audio before a turn) | Confirmed, and worse than stated | `warmUp()` (`RealtimeTalkVoice.swift:77-80`) runs at launch from `AppController.swift:211`. `start()` opens the mic at `RealtimeVoiceSession.swift:166-167`. So the Mac streams mic audio from launch for per-token providers. |
| Mac defect at `RealtimeVoiceSession.swift:810` (receive error leaves audio running) | Confirmed for Talk; dictation recovers | The catch at 806-813 sets `.failed` with no `shutdown`. `RealtimeTalkInput.handle(.error)` (`RealtimeTalkVoice.swift:131-132`) does not stop the session, and `ensureSession` (90-97) swaps it without stopping. `VoiceController.swift:363-366` does stop it. |
| Scheduler defect at `PerrySchedulerController.swift:89-91` | Confirmed, with one more harm | `var updated = perry` is the copy from before the run, and `PerryStore.update` writes it unconditionally (`PerryStore.swift:96-98`). A pause or job edit made during the run is lost, and a helper removed during the run comes back. A failed save leaves `lastRun` unset, so the helper reruns every 60 s tick. The Rust fix (`home/scheduler.rs:218-233`) reads the current helper; finding 9 (D3 untested) and finding 14 remain. |
| Recorder defect at `ShortcutRecorder.swift:199` | Confirmed | "Pick another" at line 199 calls `capture.pickAnother()`, which sets the state back to recording. The key monitor was already removed (272-273) and `Self.recording` is false, so keys go nowhere and Perry's hotkeys are not suppressed. |
| `HomeController.swift:549-555` defect | Confirmed, and also on the normal path | The early path is as the plan reads it and is fixed in Rust. The same window exists at `HomeController.swift:571-577` and is not fixed (finding 2, probe P2). |
| E14: each system can detect its default shortcuts, and none collides with a common system shortcut | Mostly confirmed | See the per-system table. Exceptions: Wayland's Type default cannot be detected, and double-tap Ctrl overlaps PowerToys Find My Mouse and JetBrains Run Anything. |

## Code rules

| Rule | Result | Evidence |
|---|---|---|
| No `unsafe` outside perry-platform | Pass | `grep -rn unsafe` over `perry-engine/src/{voice,home,integrations,shortcuts,settings}`, `perry-engine/src/talk/speech.rs` and `perry-voice/src`: no hits. |
| No unapproved dependencies | Pass | perry-voice and perry-engine add nothing that perry-brain (Phase 1) did not already use. `tokio-tungstenite` is on the approved list (`docs/port/package-brief.md:28`). |
| No single-implementation traits | Pass | Four traits in scope. `NeuralVoice`, `TalkSpeechInput` and `TalkSpeechOutput` have 3 to 4 source implementations. `RealtimeVoiceTransport` has one source implementation (`transport.rs:323`) and four test fixtures. It mirrors Swift's `RealtimeVoiceTransport` protocol (`RealtimeVoicePipeline.swift:5`) and is the test seam. |
| No secrets in logs or perf marks | Pass, with one untested path | No `println!`, `eprintln!`, `log::` or `tracing::` calls, and no perf marks in scope (perf marks are not ported, `home/mod.rs:31`). The OAuth types redact secrets in `Debug` (`oauth_credentials.rs:127-136`). Error text is the remaining channel: the realtime transport redacts the API key from socket errors (`transport.rs:115-120`), but no test reaches that line (finding 2). |

## Stored formats

| Store | Result | Evidence |
|---|---|---|
| OAuth credential (keychain `dev.perry.integrations`) | Compatible | Keys `token`, `clientID`, `clientSecret`, `grantedScopes`, and inside `token`: `accessToken`, `refreshToken`, `tokenType`, `expiresAt`, `scopes` (`oauth_credentials.rs:49-61`, `117-125`; Swift `OAuthCredentials.swift:52-58`, `94-99`). `expiresAt` is a Double of seconds since 2001, as JSONEncoder's default (`perry-core/src/date.rs:93-103`). `grantedScopes` defaults to `token.scopes` (`oauth_credentials.rs:145`; Swift `:99`). A legacy bare token loads with an empty client ID (`oauth_credentials.rs:223-225`; Swift `:154-155`). Bytes differ in one way: Rust writes scope sets sorted, Swift in hash order. Both read either. |
| Home threads | Compatible | Owned by perry-brain's `ThreadStore`, golden-tested in Phase 1. E10's `home_mac_files_tests` reads Mac-written files. |
| Scheduler records | Compatible | Stored on the helper through perry-brain's `PerryStore` (Phase 1 goldens). The scheduler writes the same `schedule` field. |
| Settings and shortcut presets | Compatible | Through `preferences` (P0) and `shortcuts::gesture`. E14's settings and gesture tests decode Mac-shaped values. |

## Per-system default shortcuts (E14)

Defaults are in `perry-engine/src/shortcuts/gesture.rs:277-339`. Detection is `gesture.rs` `detects`.

| Gesture | Windows | X11 | Wayland | Collisions and limits |
|---|---|---|---|---|
| Talk | Hold Ctrl+Alt | Hold Ctrl+Alt | Hold Ctrl+Alt+Space through the GlobalShortcuts portal | Windows: Ctrl+Alt is how many layouts produce AltGr; the hook must treat the right-Alt (0x40) flag as AltGr, not as Talk. X11: Ctrl+Alt is the prefix of Ctrl+Alt+T (GNOME terminal), Ctrl+Alt+L (lock), Ctrl+Alt+Del and Ctrl+Alt+F-keys; a typed key cancels the hold, so it does not misfire, but the user's chord goes through. Wayland: the portal reports press and release only on KDE 5.27+ and GNOME 48+; the user or compositor may rebind it. |
| Type | Double-tap Ctrl | Double-tap Ctrl | None that works (`detects` is false for a double-tap) | Windows: PowerToys Find My Mouse (double-tap Ctrl, opt-in) and JetBrains Run Anything use the same gesture. Wayland: the default is kept but cannot fire. The person must pick a chord. |
| Dictate | Alt+Win+Space | Alt+Super+Space | Alt+Super+Space | No known system default. Windows: Alt+Space is the window menu and the Copilot and PowerToys Run trigger, so Alt+Win+Space is close. Win-key chords need Start-menu suppression on Win release. X11: Super+Space switches input source in GNOME. |
| Wake | Alt+Win+P | Alt+Super+P | Alt+Super+P | Windows: Win+P is Project; Alt+Win+P is not a default but sits in Game Bar's Win+Alt range. |

Every default except Wayland Type can be detected by its system's backend. I checked collisions from knowledge of each system's published shortcuts. I did not press them on a real desktop.

## Not checked

- Round 2 of mutation (13 survivors and P2 against 29 targets) and the Linux half of round 1's perry-engine run. The owner stopped mutation work to free the PC. I stopped my own Windows and Linux processes for run `20261112-165118-perry-engine-mutate-65578` and removed its inbox. The Linux mutate tree may still hold one patch until the next sync, which restores files by content.
- Swift's behavior for `&` and `=` in `queryItems`: no Swift was run.
- Live audio, live speech recognition and live realtime providers: out of bounds for this audit.
- Real Wayland portal behavior and the real Windows hook: the shortcut analysis is from code and published system shortcuts, not from key presses.
- Byte-for-byte comparison of new Mac-written OAuth keychain items: no Mac app run. The comparison is from the Codable definitions.
