# Windows and Linux port: status

As of 2026-11-12. Every number here comes from a run made this day. Evidence folders are under `build/evidence/`.

## Whole-workspace runs

`desktop/scripts/test-on-pc.sh` with no crate argument. It builds, runs clippy with `-D warnings` and runs every test on Windows (native, `win-pc`) and Linux (WSL2 Ubuntu on `win-pc`). Then it runs the live suites.

The last two runs passed on both systems, one after the other, with no code change between them:

| Run | Evidence | Windows | Linux |
|---|---|---|---|
| 13 | `build/evidence/pc-tests/20261112-151326/` | exit 0: 2,424 passed, 0 failed, 75 ignored | exit 0: 2,451 passed, 0 failed, 78 ignored |
| 14 | `build/evidence/pc-tests/20261112-154047/` | exit 0: 2,424 passed, 0 failed, 75 ignored | exit 0: 2,451 passed, 0 failed, 78 ignored |

Clippy with `-D warnings` is clean on both systems in both runs. The totals include the live suites of the same run (10 tests on Windows, 25 on Linux).

Runs 1 to 12 of the day found the failures fixed in this work; `progress.md` lists each one.

## Tests per crate

From run 13, `cargo test --workspace --all-features` only (live suites are listed below). Passed / ignored.

| Crate | Windows | Linux |
|---|---|---|
| perry-app | 0 / 0 | 0 / 0 |
| perry-brain | 530 / 2 | 527 / 2 |
| perry-contract | 10 / 0 | 10 / 0 |
| perry-core | 120 / 0 | 120 / 0 |
| perry-drivers | 187 / 44 | 190 / 44 |
| perry-engine | 744 / 6 | 744 / 6 |
| perry-guide | 346 / 1 | 346 / 1 |
| perry-overlay | 84 / 0 | 84 / 0 |
| perry-platform | 137 / 22 | 149 / 25 |
| perry-runtimes | 146 / 0 | 146 / 0 |
| perry-voice | 110 / 0 | 110 / 0 |
| **Total** | **2,414 / 75** | **2,426 / 78** |

The systems differ where a test exists for one system only (for example Unix process groups, X11 and Secret Service on Linux; Credential Manager and the registry on Windows).

Ignored tests are live tests, tests that need a real third-party service, and four MCP server fixtures that other tests start. Each one says why in its `#[ignore]` text.

## Packages

The 31 packages of `docs/port/phase2-plan.md` section 7.

Done:

| Package | What | Owed |
|---|---|---|
| Phase 1 | perry-core, perry-runtimes, perry-brain, perry-guide, perry-platform secrets, permissions and hotkeys | nothing |
| P0 | Contract types and engine skeleton | nothing |
| E1 | agent-desktop client and the screen worker service | 2 tests that need real Claude Code or ACP agents (see Parity) |
| E2 | cua-driver, capability manifest, executable verifier | the live suites, which need a real desktop and the driver binaries |
| E3 | Agent coordinator, app tools, browser lane | nothing |
| E4 | Foreground tasks and run controls | nothing |
| E7 | Talk | nothing |
| E8 | Voice controllers and perry-voice base | nothing |
| E9 | Realtime voice | nothing |
| E10 | Home, suggestions, scheduler | nothing |
| E12 | Brain and local models | nothing |
| E13 | Integrations and OAuth | nothing |
| E14 | Shortcuts and settings | nothing |
| O1 | perry-overlay display lists | nothing |
| P2 | Windows, displays, capture, accessibility, text | live Windows desktop tests; Wayland capture and activation |
| P4 | OS services | the desktop-window tests listed below |

Not started: E5 (background tasks), E6 (guide session and routines), E11 (onboarding and permissions), E15 (maintenance and app composition), O2 and O3 (overlay surfaces), P1 (input hooks), P3 (audio and speech), P5 (on-device ML), S1 to S5 (Tauri shell and its surfaces), F1 (composition and lab), F2 (parity walk).

## Parity

`desktop/scripts/test-parity.sh` counts each Swift test and looks for its Rust twin under the same name.

| Swift source | Swift tests | With a Rust twin | Missing |
|---|---|---|---|
| PerryCore | 74 | 74 | 0 |
| PerryRuntimes | 101 | 101 | 0 |
| PerryBrain | 440 | 440 | 0 |
| PerryGuide | 277 | 277 | 0 |
| PerryOverlay | 40 | 40 | 0 |
| AppTests, P0 | 53 | 53 | 0 |
| AppTests, E1 | 130 | 128 | 2 |
| AppTests, E2 | 100 | 100 | 0 |
| AppTests, E3 | 40 | 40 | 0 |
| AppTests, E4 | 47 | 47 | 0 |
| AppTests, E5 | 46 | 0 | 46 |
| AppTests, E6 | 48 | 0 | 48 |
| AppTests, E7 | 43 | 43 | 0 |
| AppTests, E8 | 74 | 74 | 0 |
| AppTests, E9 | 72 | 72 | 0 |
| AppTests, E10 | 85 | 85 | 0 |
| AppTests, E11 | 59 | 0 | 59 |
| AppTests, E12 | 74 | 74 | 0 |
| AppTests, E13 | 81 | 81 | 0 |
| AppTests, E14 | 65 | 65 | 0 |
| AppTests, E15 | 60 | 0 | 60 |
| AppTests, O1 | 10 | 10 | 0 |
| AppTests, S2 | 25 | 0 | 25 |
| AppTests, S3 | 7 | 0 | 7 |
| AppTests, S4 | 7 | 0 | 7 |
| AppTests, S5 | 7 | 0 | 7 |
| **Total** | **2,065** | **1,804** | **261** |

Every missing test belongs to a package that has not started, except two E1 tests. `ScreenWorkerProcessTests.testClaudeCodeCallsAPerryToolThroughTheEmbeddedHelper` and its ACP twin drive a real Claude Code or ACP agent through the embedded helper. They are live tests in Swift too. The port brief forbids real third-party agents in tests, so they stay missing until a live suite for them exists.

This run moved 21 `ScreenWorkerProcessTests` into perry-engine (`crates/perry-engine/tests/screen_worker_process_tests.rs`). 20 are E1 rows. `testGuideReaderCannotCaptureAfterItsWorkerScopeEnds` needs `ScreenGuideTreeReader`, so its row is now E6.

## Live tests waiting for a real desktop

These are `#[ignore]`d. The shared run cannot reach them.

Windows, logged-in desktop (the PC's desktop is off limits to agents unless the owner frees a window):

- `perry-platform/tests/live_desktop_windows.rs`: all 10 tests (Notepad capture, UI Automation reads, clipboard, paste insertion, password box refusal, protected apps, displays, app change events, workspace activation).
- `perry-platform/tests/live_services_windows.rs`: `live_desktop_toast_shows_with_approve_and_deny`, `live_desktop_update_applies_on_restart` (also needs a Velopack install), `live_desktop_url_opener_opens_the_browser_and_microphone_settings`.
- `perry-drivers`: the 41 tests in `agent_desktop_live_tests.rs`, `driver_torture_live_tests.rs` and `hybrid_driver_live_tests.rs`, run by `crates/perry-drivers/live/run.sh windows`, plus `agent_desktop_smoke_tests.rs::live_agent_desktop_reads_a_real_window`.
- `perry-guide/tests/hardware_and_keys_tests.rs::live_keychain_round_trip_credential_manager`.

Linux:

- The same 41 drivers tests and the smoke test. `crates/perry-drivers/live/run.sh linux` cannot run: WSL has no `cua-driver` or `agent-desktop` binary, and agent-desktop has no Linux pin (a decision below).
- `perry-platform/tests/live_services_linux.rs::live_desktop_url_opener_opens_the_browser_through_the_portal` (opens a browser).
- `perry-guide/tests/hardware_and_keys_tests.rs::live_keychain_round_trip_secret_service`.

Wayland: no live test exists yet. These paths are unit-tested only: the GlobalShortcuts portal for hotkeys and the talk chord, the AT-SPI poll for app changes, `visible_frame` equal to `frame`, and the refusals for capture and activation. Capture over the ScreenCast portal needs the unapproved `pipewire` crate. The plan asks for one real GNOME and one real KDE session (risk 8).

Live suites that do run, in runs 13 and 14 on both systems. Every suite passed:

- Windows, in the logged-in session through a scheduled task: perry-platform `live_windows` 3 of 3; `live_services_windows` 6 of 6 (code identity, deep links, login item, machine probe, PDF text with pdfium, session monitor); perry-guide 1 of 1.
- Linux, in a private D-Bus session: `live_linux` 4 of 4, including `live_linux_permissions_match_the_session`, now hermetic (no portal backend: an empty `XDG_DESKTOP_PORTAL_DIR` for WSL's portal 1.14 and `portals.conf` for 1.17 and later); the locked keyring 1 of 1; `live_services_linux` 6 of 6 (EDS calendar, focus mode, machine probe, notifications, PDF text, session monitor; the calendar run pins `TZ=Europe/Berlin`); perry-guide 1 of 1; P2's X11 suite under Xvfb 13 of 13.
- E4's `run_control_properties` ran 10 times on Linux through `--private`: 10 of 10 passed.

## Mutation runs

Each patch removes or weakens one check that guards the user. A run first proves every named test passes on the real code, then applies each patch, runs the tests and restores the file. Runs go through `test-on-pc.sh --mutate`. Results are under `build/evidence/mutations/`.

| Package | System | Patches | Caught at first | Survivors and what closed them |
|---|---|---|---|---|
| E7 Talk | Windows | 22 | 20 | C2 and M4: two new tests, both caught on rerun |
| E10 Home, suggestions, scheduler | Windows | 21 | 18 | 06, 09, 14: one new test, one new test, one strengthened test; all caught on rerun |
| P4 OS services | Linux | 16 | 16 | none |
| E1 drivers D18 to D20 | Linux | 3 | 3 | D18 was caught only by a hang; the workspace-claims test now asserts after the operation returns, and D18 fails two assertions in 0.53 s |
| Worker panic guard (new, D29) | Linux | 1 | 1 | none (`build/evidence/mutations/drivers/panic/`) |

Total of the existing patches: 62, of which 57 were caught on the first run. The 5 survivors each got a test, and all 5 are caught on rerun. D29 is new. Survivors, in plain words:

- C2: a question the person dismissed could still speak its answer.
- M4: a cancel that arrived in the same turn as the microphone permission answer could still open the microphone.
- E10 06: nothing checked that a thread file from a newer Mac keeps its bytes when the port loads it.
- E10 09: no test had Perry busy outside quiet hours, so suggestions generated while busy went unseen.
- E10 14: a helper still running could be started again; the second start was refused further down, but it recorded a result early.

D18 also showed a real defect: a worker operation that panicked never told the service it had finished, so its caller waited forever and its slot was never freed. `ScreenWorkerService::with_worker` now marks the operation finished on drop. `an_operation_that_panics_returns_to_its_caller_and_frees_its_claims` checks it, and D29 restores the old code to prove that test fails without the fix.

## Deliberate differences a user can see

From the `DIVERGENCES` lists. Internal differences (types, threading, test seams) are left out. Each line names the Swift code it differs from.

Text and naming:

- "this Mac" stays in the copy on every system until the owner decides the PC wording: `App/Brain/LocalEngineProvider.swift:12`, "Calendar (this Mac)" at `App/Tools/IntegrationBackendAdapter.swift:40`.
- Failure copy keeps the Mac's ⌃⌥ key names until PC key naming is decided (`App/Talk/TalkSession.swift:146`).
- Copyable sign-in commands are PowerShell on Windows (`App/RuntimeSetup.swift:62`).
- A dictation refusal before typing says "I couldn’t type that" and gives the system's reason (`App/Voice/DictationInsertion.swift:144`).
- Gigabyte figures use a table of decimal-comma languages, with no grouping separator (`App/Brain/LocalBrainView.swift:115`).
- Dictation language names come from a table of 24 English names (`App/DictationController.swift:102`).
- Short times on Windows follow the user's regional settings through `GetTimeFormatEx` (PerryBrain golden `shortTimes`).

Shortcuts and input:

- Each system has its own default gestures; the Mac's hold fn to dictate cannot be seen on most PC keyboards (`App/Shortcuts/Gesture.swift:80`). Presets drop gestures the system cannot detect (`App/Shortcuts/ShortcutRole.swift:40`).
- On Wayland every shortcut needs a key, the talk hold included, because the GlobalShortcuts portal binds nothing else (`App/Shortcuts/ShortcutRole.swift:88`). A second press ends a hold when the portal reports no release (`App/Talk/ModifierHoldMonitor.swift:51`).
- Reserved shortcuts and app-shortcut modifiers are per system, on Ctrl and Ctrl+Shift on Windows and Linux (`App/Shortcuts/ShortcutRecorder.swift:20`).
- While a shortcut row records, it takes keys from every app, not only the settings window (`App/Shortcuts/ShortcutRecorder.swift:270`).

Screen, capture and typing:

- No pointer glide or synthetic click before an action: the screen driver does every click and key (`App/Tools/UITools.swift:402`). Bringing a target forward activates its app, not one window (`App/Tools/UITools.swift:395`).
- Windows can refuse to bring an app forward (foreground lock). Wayland cannot bring another app forward at all (`App/GuideSessionCoordinator.swift:587`).
- Wayland has no window capture, so Talk and the guide get no screenshot there (`App/Talk/LocalTalkObserver.swift:239`).
- Windows lists only apps with a visible top-level window, so a tray-only app is not "running" (`App/EnvironmentProbe.swift:223`).
- Win32 menus show only the bar and an open menu's children (`App/MenuBarReader.swift:8`). Windows never knows the focused document's path (`App/Tools/DocumentTools.swift:78`).
- Dictated text is never typed into a password field, a protected app or a protected window title; the Mac typed into secure fields through cua (`App/AgentDesktopClient.swift:269`, `:424`).
- Dictation refuses when focus moved to another app since it began (`App/Voice/DictationInsertion.swift:64`). A paste restores the person's clipboard only if it still holds Perry's text; on Windows the text stays out of clipboard history (`:144`).
- No Finder-style rename through Apple Events; renames go through agent-desktop's set-value (`App/AgentDesktopClient.swift:433`).
- PDF text comes from pdfium in a helper process, killed after 20 s and capped at 8 MiB; whitespace and order can differ from PDFKit, and there are no "[Page N]" markers (`App/Tools/DocumentTools.swift:79`).
- `app.launch` does not scan an applications folder; it asks the system launcher (`App/Tools/AppTools.swift:54`).

Voice:

- Custom words do not reach on-device recognition (`App/Voice/RecognitionSession.swift:184`).
- Voices are Premium or Default; there is no Enhanced (`App/Voice/SpeechOutput.swift:49`). Stop at a word boundary stops at once (`App/VoiceController.swift:236`).
- Realtime voice opens the microphone only when a turn begins, not when the socket connects (`App/Talk/RealtimeTalkVoice.swift:81`). No echo-cancellation request (`App/Realtime/RealtimeVoiceSession.swift:537`).
- Built-in microphone names are per system (`App/Voice/MicrophoneDevices.swift:45`).

Privacy and names:

- Names are hidden from the provider by bundled name lists, not NLTagger. A name on neither list is not hidden. This is listed as a release blocker in PerryBrain's golden file (`names` rows).

Brain and runtimes:

- Claude Code verifies on Windows by its Authenticode signer "Anthropic, PBC" (not yet checked against a signed `claude.exe`). Linux binaries carry no signature, so Claude Code never verifies on Linux (`App/RuntimeExecutableVerifier.swift:70`, `:73`).
- A PC reports chip generation 0, no GPU core count and no low-power mode. Windows reports no thermal state. Without a GPU memory figure, the working set is three quarters of RAM (`App/Brain/MachineProfile.swift:14`, `:41`).
- Memory pressure is sampled, not pushed by the kernel (`App/Brain/MachineProfile.swift:52`). Free space counts no purgeable space (`App/Brain/ModelDownloader.swift:27`).

OS services:

- Login item: a Run value on Windows, an XDG autostart entry on Linux; no "requires approval" state (`App/LoginItem.swift:4`).
- A toast clicked after Perry quit is lost on Windows. Linux needs a notification server with actions for buttons (`App/SystemNotifier.swift:16`).
- Quiet hours: Windows 11 Do Not Disturb has no public API and is not seen (`App/SoundPlayer.swift:71`). Suggestions read quiet hours on every check instead of caching for 30 s (`App/SoundPlayer.swift:65-70`).
- Windows has no system calendar (plan decision 7). Linux reads Evolution Data Server only after Perry's own consent; rare recurrence rules show their first event only (`App/SystemCalendar.swift:45`, `:51`).
- The URL opener opens only https, http and mailto (`App/Brain/BrainController.swift:105`).
- Windows asks no permission for accessibility or input monitoring, and KDE has no microphone page (`App/Permissions/PrivacyPane.swift:19`).
- Updates come through Velopack with an Ed25519-signed package digest; deltas, downgrades and odd feed names are refused (`App/UpdateNoticeController.swift:76`).

Run controls:

- Pause during Starting is kept and applied once the run starts; the Mac refused it (`App/ForegroundTaskController.swift:431`).
- A run that only looked (`screen.*`, `*.read`) reports no changed steps (`App/ForegroundTaskController.swift:345`, `App/Tools/ScreenTools.swift:29`).
- Stop during an approval withdraws the card and never runs the tool (`App/Tools/ToolApprovalPresenter.swift:14`).
- Stop ends the whole process tree of Claude Code, ACP agents, the Codex app server and stdio MCP servers (PerryBrain golden, `process_tree_tests.rs`).

Overlay:

- No camera housing off the Mac: the notch zone is 120 points wide (`App/Notch/NotchGeometry.swift:9`).
- Overlapping items inside a group blend; continuous corners are approximated (`Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift:388`, `:447`).

## Port defects fixed in this work

Found by the runs and mutation runs of this day, fixed at their cause, each with a test that fails without the fix:

- `perry-engine/src/tasks/screen_workers.rs`: retiring a leased screen worker waited on a future that never ended, so the MCP socket tests failed with `OperationDidNotStop` on Windows. The lease now ends on a release signal or on cancellation.
- `perry-drivers/src/worker.rs`: a panicking worker operation never marked itself finished; its caller waited forever and its slot stayed taken (drop guard, D29).
- `perry-drivers/src/worker.rs`: maintenance operations ran under their own token, so the caller's cancel reached them only when the caller's task was next polled (it failed in Linux run 12, and once under a mutation run). They now run under a child of the caller's token.
- `perry-platform/src/accessibility/atspi.rs`: hit testing stopped at GTK 3 containers whose children have no extents (a notebook with hidden tabs), so Talk on a GTK 3 app found no text element. It now falls back to the smallest descendant that holds the point.
- `perry-platform/src/displays/linux.rs`: the X11 display watcher subscribed to root changes after `start` returned, so an early change was lost. It subscribes inside `start` now.
- Wiring that was missing: the brain's free space, memory pressure, processor name and thermal state now come from perry-platform's machine probe; the production runtimes verify Codex against its pin and Claude Code by its signer; `ScreenWorkerService::bundled` finds the bundled agent-desktop with the real workspace, displays and code identity, and falls back to cua-driver.

Test harness fixes: fake drivers are placed with `place_fake`, which avoids ETXTBSY when the Linux temp folder is a separate file system; the Linux live portal runs with no backend; the EDS calendar run pins its time zone; the workspace-claims test asserts after the operation returns.

## Mac defects found

Each was found while porting. The port fixes it unless the line says otherwise. None is fixed on the Mac; `App/` and `Packages/` are not this work's to edit.

- Likely, not reproduced on a Mac: `App/GuideVoiceCommands.swift:69` matches a whole transcript and restarts on `isFinal`, which suits `SystemRecognitionSession` (an `SFSpeechRecognitionTask` ends at a pause). On macOS 26, `DictationController.makeSession` (`App/DictationController.swift:212`) uses `AnalyzerRecognitionSession`, which keeps every utterance in one transcript until the audio ends (`App/Voice/RecognitionSession.swift:164-176`), so a guide's second command ("next", then "stop") reads "Next. Stop." and matches nothing. The port ends the guide listener's pass at the first pause (`RecognitionRequest.ends_at_pause`), as `WakeWordListener` gets from `SFSpeechRecognizer` (`App/WakeWordListener.swift:81-149`).

Crashes:

- `Packages/PerryBrain/Sources/PerryBrain/Prompt/MemoryExtraction.swift:42` and `:122`: slicing from the first `{` to the last `}` traps when a `}` comes first, so a model reply can crash the app.
- `Packages/PerryBrain/Sources/PerryBrain/Tools/PerryTools.swift:115`: `Int(Double)` traps outside `Int`'s range, so a model sending hour 1e300 crashes the app.
- `App/Tools/DocumentTools.swift:42`: a negative `maxChars` traps in `prefix`.

Privacy and safety:

- `App/Talk/LocalTalkObserver.swift:47`: a protected window is screenshotted, then refused. The port refuses before capture.
- `App/Talk/ModifierHoldMonitor.swift:162`: a performance mark names the key typed during a hold. The port logs no typed keys.
- `App/Tools/PerryMCPSocket.swift:44`: the server unlinks the socket path before binding, taking over a listener that is still running.
- `perry-mcp` (`main.swift`) sends its token to whatever socket it finds, with no owner check.
- `App/Realtime/RealtimeVoiceSession.swift:810`: the microphone keeps running after the socket drops.
- `App/IntentCardView.swift:172`: the red-tier typed phrase is checked only in the view. The port's engine refuses a plain Approve.

Stop and Pause:

- `Packages/PerryBrain/Sources/PerryBrain/Tools/AgentLoop.swift:48` (`interrupt()`): the pause flag clears before the cancel lands, so a paused waiter can report resumed or admit a tool.
- `AgentLoop.swift:260-285`: `Task.isCancelled` is checked without a lock, so a tool can start after Stop.
- `Packages/PerryBrain/Sources/PerryBrain/Tools/ToolHost.swift:134` and `:141`: approval is awaited without cancellation, so Stop leaves the card waiting.
- `App/RunHandle.swift:42`: each press spawns a task, so presses can be lost or reordered.
- `App/ForegroundTaskController.swift:191`: a routine that fails after it is shown blocks every later start.
- `App/Tools/ScreenTools.swift:29`: a stopped run that only looked reports "I finished 1 of 1 steps" with a changed-steps line.
- `App/Home/HomeController.swift:549-555`: a stop before dispatch leaves the thread marked stopping across an await (plan section 4.5; `HomeRecoveryTests.swift:443` fails on the Mac).

Other behavior:

- `App/PerrySchedulerController.swift:89-91`: a scheduled run writes back the copy it read before the run, losing a pause made meanwhile. At `:91` a failed save is dropped and the helper reruns every minute.
- `App/Shortcuts/ShortcutRecorder.swift:199`: Pick another sets the recording state but no key monitor, so the next keys go nowhere.
- `App/SpatialSelectionController.swift:57`: a cancelled selection is still described aloud.
- `Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:107`: the selection label is offset by the rect's origin twice.
- `Packages/PerryBrain` `PerryNameGenerator.swift`: names hash with a per-process seed, so a helper's name changes between launches.
- `App/ScreenGuideTreeReader.swift:77`: when the window's accessibility snapshot does not finish within agent-desktop's 3 s (`AgentDesktopClient.swift:196`; the client's 6 s read timeout, `:28`), the capture has no tree and the guide says “I couldn’t tell which window to use. Click the window, then try again.”, though the window was found. Reproduced on Linux under load (0 of 10 guide starts, 2026-11-15). The port keeps the Mac wording and the 6 s limit (owner, 2026-11-15) and logs the real cause to the diagnostics log (`guide/tree_reader.rs`).

## Open problems

- perry-brain test race, Windows (run 11): `codex_app_server_provider_tests::test_launch_sweep_removes_only_dead_owners_image_directories` creates a dead owner's image folder in the shared temp folder, and another test's `CodexAppServerProvider` sweeps it at launch before the test writes into it (`NotFound` at line 133). The product behavior is right; the test needs its own folder or must run alone. perry-brain belongs to the agent fixing it, so this work did not edit it. Seen once in the runs of this day.
- Windows live PDF stall (runs 8 and 10 of runs 7 to 14): `live_pdf_text_reads_with_bundled_pdfium_and_survives_hostile_files` hit its 30 s limit on a three-page document, both times while Linux ran its tests on the same PC. Not explained. A freshly built helper starts in 0.4 to 1.6 s under load, with a new file hash, as a default-priority scheduled task, and with pdfium on C: or D:. The product's own limit is 20 s, so the same stall would make a real first read fail.

## Decisions waiting for the owner

1. Talk observation order: Swift reads with the local observer first, the port reads with the screen worker first, because only the worker's tree carries the element IDs the screen tools act on (`App/Talk/TalkObservationCapture.swift:29`). Keep the port's order?
2. Plan section 8, decisions 1 to 10 and 12 (notch position, resting presence, hold-to-talk chord, Wayland at launch, dictate default, tray icon, Windows calendar, onboarding demo, the two failing Swift tests, Windows memory budget, speech models). Decision 11 (dependencies) is decided.
3. Copy: the "this Mac" strings and PC key names.
4. Claude Code on Linux has no signature to verify, so it never verifies. Accept, or pin a hash per version? Separately, confirm that a signed `claude.exe` names "Anthropic, PBC".
5. The drivers' Linux binaries: agent-desktop has no Linux pin and WSL has neither driver. Adding a pin is a new third-party binary.
6. `sha2` and `tokio-util` in perry-drivers are not on the approved list.
7. `ReportCountsEveryAction`: the port counts every action admitted before Pause or Stop in the report (`App/SessionController.swift:494`). Confirm.
8. The Ubuntu image grew from 63 to 93 GB today against the guard's 110 GB. The next compaction needs WSL down for about 40 minutes.
9. Names on neither bundled list reach the provider (release blocker in PerryBrain's golden file).
10. Decided 2026-11-16, reversed for Windows and Linux: the packages ship Perry only, with no `llama-server` ("llama-server too let it install seperately"). The Mac app still bundles it (`App/Resources/LocalEngine`, commit `a8fdfe3e`, llama.cpp b11927). On Windows and Linux, setting up the on-device brain downloads the pinned b11927 Vulkan build for this system (`perry-engine/src/brain/local/engine.rs` `LLAMA_SERVER_PINS`), checks the archive SHA-256, refuses entries or links that leave the folder, and unpacks it into `<data>/Engine/b11927` beside the models (`brain/runtime_install.rs`). People who never set up the local brain download nothing. Lookup: that folder, then `resources/LocalEngine`, never PATH. `ui/lab/fetch-resources.sh` no longer stages the engine. Proof (Linux, 2026-11-16): the `.deb` from `package.sh` has no `LocalEngine`; the `local-brain` flow from it, in a container with no Vulkan loader, downloaded the engine and model in one setup and answered "Paris" (`build/evidence/parity-fix/run15/evidence-noble-scaffold54/`). Windows: unit tests only so far; the Windows walk stays with the Windows builder. Windows prerequisites, from an import listing of every PE file in the b11927 Windows Vulkan build (2026-11-16): the engine needs Microsoft's Visual C++ 2015-2022 x64 runtime (`msvcp140.dll` from 29 of its libraries, `vcruntime140.dll` from all of them and the server, `vcruntime140_1.dll` from `ggml-vulkan`, `llama`, `llama-common` and `llama-server-impl`); everything else it imports ships with Windows (kernel32, advapi32, crypt32, psapi, shell32, ws2_32 and the `api-ms-win-crt-*` set), and nothing is delay-loaded. `ggml-vulkan.dll` also needs `vulkan-1.dll`, the Vulkan loader that GPU drivers install; ggml loads each backend with `LoadLibraryW` and skips one that fails, so without the loader the engine runs on the CPU (read from ggml's code and proven on Linux, not yet observed on Windows). Perry itself imports only Windows' own libraries. When the runtime is missing, Windows stops the server with `STATUS_DLL_NOT_FOUND` (0xC0000135) and Perry says "The on-device brain needs Microsoft’s Visual C++ runtime. Install it from https://aka.ms/vc14/vc_redist.x64.exe, then ask again." (`engine.rs` `MISSING_RUNTIME`).

## What the owner must supply

Rows that no lab can prove without something only the owner has:

- INT-01, INT-02: OAuth client IDs built in at compile time, and real accounts.
- BRAIN-01: a ChatGPT account for the Codex sign-in.
- BRAIN-02: decision 4 above, then an installed Claude Code and account.
- VOICE-02: a Realtime endpoint (an OpenAI or xAI account).
- ASK-09: an HTTPS model endpoint with a publicly trusted certificate.
- UPD-01: an update feed and the `PERRY_UPDATE_URL` and `PERRY_UPDATE_PUBLIC_KEY` build settings.
- BRAIN-05 on Windows: nothing to supply; it needs a walk on the Windows desktop, which now also proves the engine download (`local-brain` flow, a 1.9 GB download). Proven on Linux.
- BRAIN-06: not built on either system, by plan.

## Engine parity, feature by feature (2026-11-12; re-checked 2026-11-13 after the Linux lab)

Each row of `docs/port/parity.md` against `desktop/crates/perry-engine`. Connected: the engine code exists and runs from `Engine::new`, `Engine::start` or `Engine::handle`. Not connected: the code exists but something outside the engine is missing. Blocked on Linux: the engine path is wired, but the running app on Linux cannot finish it because of another crate or the environment. Missing: no code. Shell or UI: not engine work.

Totals: 92 connected, 29 connected in the engine but blocked on Linux by drivers or the environment, 1 not connected, 0 missing, 3 shell or UI. "Connected" means the running app reaches the engine code; most rows are proven by engine tests on doubles, not yet by the running app.

| ID | Feature | Engine | Where, or what is missing |
|---|---|---|---|
| NOTCH-01 | Notch panel| Connected | `notch::panel`, `app/notch_glue.rs`: layout, expansion, screen choice, show/peek/hide, focus return |
| NOTCH-02 | Resting eyes| Connected | `notch::presence` writes `notch.resting_eyes`; the eyes are drawn by the shell's `OverlayHost` |
| NOTCH-03 | Hover peek| Connected | `NotchPresence` + `HomeHoverIntent` deadline timer; test `test_hovering_the_notch_peeks_and_moving_away_ends_the_peek` |
| NOTCH-04 | Click to open workspace| Connected | `GlobalClick` in the click rect opens; `ToggleNotch` and Control-Command-Space toggle Home |
| NOTCH-05 | Presentation queue| Connected | `notch::presentation`; `set_on_present` opens the panel for approvals and routines |
| NOTCH-06 | Listening view| Connected | Talk slice and the panel's Voice mode |
| NOTCH-07 | Status strip| Connected | `notch::status_pill` |
| NOTCH-08 | No-notch fallback| Connected | `perry_overlay::notch_geometry` in `notch::panel::layout` |
| NOTCH-09 | Multi-display| Connected | panel on the pointer's display; `DisplaysChanged` relayouts and resets hover |
| NOTCH-10 | Commands menu| Connected | `app::menu`, with “Update Perry” when an updater exists |
| NOTCH-11 | Session state machine| Connected | `session::controller` |
| NOTCH-12 | Companion and overlay| Connected | `overlay_cell::SharedOverlay` publishes the `overlay` slice on every change; eye mood filled; perry-app must forward the mood (progress.md) |
| NOTCH-13 | Click clears marks| Connected | `GlobalClick` calls `dismiss_marks` |
| NOTCH-14 | Failure notice| Connected | `notch::failure_notice`; Settings recovery opens the named page |
| NOTCH-15 | Dark appearance, accessory app| Shell or UI | perry-app window and tray |
| INPUT-01 | Hold to talk| Connected | `app/shortcuts_glue.rs`: `ModifierHoldMonitor` over `InputMonitor`, Swift's callbacks; Wayland portal chord |
| INPUT-02 | Tap for hands-free talk| Connected | hold tap starts click-to-talk |
| INPUT-03 | Send now and barge-in| Connected | hold while listening sends now; Talk `BargeIn` |
| INPUT-04 | Typed input and composer modes| Connected | Home composer and `wire_composer` |
| INPUT-05 | Open Perry hotkey| Connected | wake chord registered through `GlobalHotkeys`, toggles the session; test `test_the_wake_hotkey_wakes_shows_the_overlay_and_dismiss_clears_it` |
| INPUT-06 | Dictate anywhere| Connected | push-to-talk started at launch; gesture changes reach it |
| INPUT-07 | Steer by voice| Connected | hold while a task runs steers; `command_router` |
| INPUT-08 | Wake word| Connected | `WakeWordListener` over the dictation input and speech engine |
| INPUT-09 | Shortcut settings| Connected | recorders, presets, conflicts, `UpdateGesture`, shortcut check |
| INPUT-10 | In-app shortcuts| Shell or UI | workspace key handling in the UI |
| INPUT-11 | Intent phrases| Connected | `GuideIntentParser`, `command_router` |
| INPUT-12 | Ask to do it as a task| Connected | `offer_task` |
| ASK-01 | Ask about the screen| Blocked on Linux | `TalkSession` ask path. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| ASK-02 | Window observation| Blocked on Linux | capture through the worker + `LocalTalkObserver`; target and app now from the guide bridge as in Swift (was Home's target and the hint's bundle id until 2026-11-13). Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| ASK-03 | Pointing words| Connected | `PointerTraceRecorder::live`, now told Perry's own windows |
| ASK-04 | Marks in answers| Blocked on Linux | `TalkMarks` and draw edits reach the overlay slice. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| ASK-05 | Conversations| Connected | shared `Threads` store for Home and the agent |
| ASK-06 | Target app chooser| Connected | Home's capture target is the probe's presentation target |
| ASK-07 | Screen tools| Blocked on Linux | `agent::tool_host::make`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| ASK-08 | Click grounding| Blocked on Linux | the local brain's `ClickGrounder` is `ui.*`'s `locate`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| ASK-09 | Hide personal details| Connected | redaction vaults from the profile name and pronunciations |
| CIRCLE-01 | Circle to ask| Blocked on Linux | `SpatialSelectionController` monitored on wake; shell `Circle*` events feed it too. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-01 | Start a guide| Blocked on Linux | `GuideSessionCoordinator` with the full `GuideSessionBridge` output. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-02 | Point at the control| Blocked on Linux | guide presentation reaches the overlay. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-03 | Step advance on your click| Blocked on Linux | click observation over `InputMonitor`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-04 | Guide controls| Blocked on Linux | `guide_controls` slice and `Guide*` events. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-05 | Guide voice commands| Blocked on Linux | dictation audio and microphone check passed to the guide. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-06 | Show me everything| Blocked on Linux | full path drawn and cleared. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-07 | Do it for me| Blocked on Linux | take-over starts a foreground task. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| GUIDE-08 | App skills| Blocked on Linux | `AppSkillLibrary` in tools and probe; guide planner requests prepared by the agent. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-01 | Start a task| Blocked on Linux | `ForegroundTaskController`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-02 | Agent loop| Blocked on Linux | `AgentCoordinator`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-03 | Activity strip and step log| Blocked on Linux | `activity` slice; `ToggleStripExpanded`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-04 | Pause and resume| Blocked on Linux | `TaskPause`, `TaskResume`; flow test. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-05 | Take over| Blocked on Linux | `TaskTakeOver`; sleep also takes over. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-06 | Stop| Blocked on Linux | `TaskStop`, `Dismiss`; flow test. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-07 | Type to steer| Blocked on Linux | `TaskSteer`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-08 | Retry| Blocked on Linux | `TaskRetry`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-09 | Confirm before irreversible| Blocked on Linux | approval cards and the routine confirmer. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-10 | Blocked windows| Blocked on Linux | trust guard in perry-runtimes. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-11 | UI actions| Blocked on Linux | `ui.*` tools; `app.launch` starts installed apps from Start menu shortcuts or desktop entries (could only activate running apps until 2026-11-13). Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-12 | Sensitive input masking| Blocked on Linux | routine run path. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| TASK-13 | Ask the user mid-task| Works on Linux | default notch question (Swift's `askUser` is a test override only). Linux: walked 2026-11-16 through a routine's manual step (`build/evidence/parity-fix/run15/evidence-noble-scaffold46/flow-routine-replay/`). Windows: not yet run with a window. |
| TASK-14 | Background tasks| Connected | `BackgroundTaskController`, notification replies |
| TASK-15 | Workspace files and undo| Connected | `BgUndo`, `BgApproveWorkspace`; foreground routines with file effects share the background `TaskCoordinator` (was none until 2026-11-13) |
| TASK-16 | Completion report| Connected | `ExecutionFinalizer`, cues |
| TASK-17 | Sleep hands control back| Connected | session monitor `WillSleep` |
| TASK-18 | Typed execution plans| Blocked on Linux | `DoSupervisor`. Linux: blocked outside the engine (driver window ids differ from the workspace's XIDs, perry-drivers/perry-platform; agent-desktop 1.2.0 snapshot aborts GTK3 apps on Ubuntu 22.04, environment). Windows: not yet run with a window. |
| ROUT-01 | Record a routine| Connected | `RoutineToggleRecording`, tray item; recognized-control ring drawn (was a no-op until 2026-11-13) |
| ROUT-02 | Review and save| Connected | `Routine*` events; review polished by the brain (the completer returned none until 2026-11-13) |
| ROUT-03 | Routine offer| Connected | offered once after the first screen task (foreground hook) |
| ROUT-04 | Run a routine| Works on Linux | `routine_run` through the foreground controller. Linux: walked 2026-11-16 on Ubuntu 24.04 (`build/evidence/parity-fix/run15/evidence-noble-scaffold46/flow-routine-replay/`). Windows: not yet run with a window. |
| ROUT-05 | Routines page| Connected | Home routine list, run and remove |
| HELP-01 | Helpers| Connected | `PerryStore` in Home and tools |
| HELP-02 | Schedules| Connected | `PerrySchedulerController`; stopped and joined on quit and erase |
| HELP-03 | Suggestions| Connected | `SuggestionController`; cards reload after erase |
| HELP-04 | Files page| Connected | `home.file_piles` (work folder, then each helper's folder, newest first); `ListFiles` and selecting Files list them; `OpenFile`, `RevealFile`, `OpenFilesFolder` through `Shell::open_path` and `Shell::reveal_path`, only for listed files (`app/files_glue.rs`) |
| INT-01 | OAuth sign-in| Connected | `IntegrationSignIn`, `IntegrationDisconnect`; Perry's own OAuth clients come from `PERRY_OAUTH_*` at build time (the engine passed none until 2026-11-13; a release build without them has no own-client sign-in). Own-client entry and write toggles: not in the contract |
| INT-02 | Integration tools| Connected | integration tools; routines with integration steps get the action runtime (was none until 2026-11-13) |
| INT-03 | Custom MCP connectors| Connected | `CustomConnectors` built, connected at launch and after maintenance, forgotten on erase; `Connector*` events |
| INT-04 | Mac Calendar| Connected | `SystemCalendar` over the platform calendar |
| BRAIN-01 | ChatGPT| Connected | brain controller sign-in |
| BRAIN-02 | Claude Code| Connected | brain controller |
| BRAIN-03 | API key providers| Connected | profiles events |
| BRAIN-04 | Local servers| Connected | `CheckLocalModel`, `CancelLocalCheck` |
| BRAIN-05 | On this Mac| Connected | `LocalBrain` built from `LocalBrain::find_engine` (downloaded engine in `<data>/Engine`, else `resources/LocalEngine`, else download at setup); `set_bundled_local`; offers, `ChooseLocalOffer`, `SetUpLocalBrain`, phase in the slice |
| BRAIN-06 | Apple on-device model| Connected | stands in as `LocalBrainModel` (divergence `AppSubsystems.swift:31`) |
| BRAIN-07 | ACP agents| Connected | arguments and environment now in `AcpAgentRow` |
| BRAIN-08 | Routing and profiles| Connected | brain controller |
| BRAIN-09 | Text-only without a brain| Connected | brain controller |
| BRAIN-10 | Memory| Connected | memory context, learner, `ForgetMemory`; recall ranked by the MiniLM embedder, loaded on first use (keyword order only until 2026-11-13) |
| VOICE-01 | Speech recognition| Connected | dictation over the platform speech engine. Fixed 2026-11-13: the engine passed no supported languages, so no recognizer was ever made and dictation never started (found in the Linux lab); now from `SpeechToText::supported_languages` |
| VOICE-02 | Realtime voice| Connected | dictation through the voice controller's realtime session; Talk through `perry_voice::realtime::talk_voice::RealtimeTalkVoice` (built on first use from the saved provider and key, dictation fallback, `TalkSpeechOutputRouter`, warmed at launch for per-token providers); `realtime_talk_tests.rs` |
| VOICE-03 | Speech output| Connected | system and cloud voices; Kokoro through the audio builder's `perry_voice::tts::kokoro` (`KokoroSetup` in the voice controller, `InstallKokoro` runs `kokoro::install`, started at launch when Kokoro is the chosen engine) |
| VOICE-04 | Muted output fallback| Connected | speech output copies replies when muted |
| VOICE-05 | Voice dictionary and pronunciation| Connected | `PronunciationStore` in tools and redaction |
| VOICE-06 | Spoken text shaping| Connected | `SentenceChunker` in Home answers |
| BROW-01 | Browser lane| Connected | `BrowserLane` in the tool host |
| BROW-02 | Connect a browser| Works on Linux | walked 2026-11-16 with Chrome 157 (`build/evidence/parity-fix/run15/evidence-noble-scaffold49/flow-browser-connect/`): opens `chrome://inspect/#remote-debugging`, falls back to pasting it into the address bar when Chrome drops the command-line URL, ticks the switch, waits for the user's Allow, then the browser tools work. Windows: the Windows builder's walk |
| DOC-01 | Read a document| Connected | document tools |
| DOC-02 | File tools| Connected | workspace file tools |
| ONB-01 | First run| Connected | onboarding at launch. Fixed 2026-11-13: it ran in state only (`set_home_onboarding` a no-op, notch shown around the panel model); now `show_panel`, `collapse_notch` and `home.onboarding_active` (found in the Linux lab) |
| ONB-02 | Brain setup beat| Connected | onboarding brain events |
| ONB-03 | Interview| Connected | interview. Fixed 2026-11-13: it could not hear (listener had no audio), never spoke the name, and saved nothing (save, save_notes, say_name, say and import_memory were no-ops); all now wired as `OnboardingBeats.swift:35` |
| PERM-01 | Permission guide| Connected | docks to the system Settings window on its display's visible frame |
| PERM-02 | Typed path without permissions| Connected | worker lease and probe |
| HOME-01 | Workspace| Connected | `HomeController` |
| HOME-02 | History| Connected | transcripts and activity log |
| HOME-03 | What's new| Connected | `ShowWhatsNew`, `WhatsNewDone`, update notice |
| SET-01 | General| Connected | `SetPreference` |
| SET-02 | Memory| Connected | `settings.memory` page (switch, categories, notes, profile fields, import request); `SetMemoryEnabled`, `SetMemoryCategory`, `SetProfileField`, `ImportMemoryNotes`, `EraseMemory`, `DismissMemoryError`, `ForgetMemory` (`app/memory_glue.rs`) |
| SET-03 | Voice| Connected | voice key capture; cloud voice previews on save |
| SET-04 | Dictation| Connected | microphone meter |
| SET-05 | Shortcuts| Connected | see INPUT-09 |
| SET-06 | Brain| Connected | see BRAIN rows |
| SET-07 | Apps| Connected | connectors and integrations |
| SET-08 | Privacy| Connected | erase and diagnostics |
| SET-09 | Settings navigation| Connected | `OpenSettings { page }` and recovery open the named page |
| PREF-01 | Preferences| Connected | `preferences` module |
| SEC-01 | Secrets| Connected | `KeychainStore` over the platform secret store |
| LOGIN-01 | Launch at login| Connected | `Platform.login_item` set when onboarding first completes (release builds) |
| NOTIF-01 | Notifications| Connected | `SystemNotifier` with Approve and Deny replies |
| UPD-01 | Auto update| Connected | `Platform.updater`; `CheckForUpdates` checks, downloads and stages |
| SND-01 | Sounds| Connected | `SoundPlayer` cues |
| PERF-01 | Perf marks| Connected | `perf_log::mark` in panel, wake and guide paths |
| DATA-01 | Erase| Connected | maintenance erase, every store |
| DATA-02 | Diagnostics and reports| Connected | report with build, OS, bundled Codex and its log tail (both were left out until 2026-11-13) |
| DATA-03 | Data folder| Connected | support directory and `workspace` folder at launch |
| DATA-04 | Copy rules| Shell or UI | a test over UI copy |
| DBG-01 | Debug seams| Connected | `LaunchOverrides`, state fixtures |
