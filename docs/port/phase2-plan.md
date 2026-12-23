# Phase 2 plan: the app layer on Windows and Linux

Date: 2026-11-11. Revision: `bf4e7ce` plus the uncommitted working tree.

Scope: everything in `App/` (221 Swift files, 46,511 lines) and `AppTests/` (120 test files, 1,133 tests), plus the unported `Packages/PerryOverlay` (40 tests). The Mac app stays in Swift. This plan says where each piece goes in `desktop/`, how the engine talks to the shell, and how the work splits into packages that one agent can finish in one session.

Read with: `docs/port/macos-coupling.md` (file classes), `docs/port/platform-services.md` (OS research), `docs/port/ui-spec.md` (surfaces), `docs/port/spike/shell/report.md` (measured Tauri costs), `desktop/AGENTS.md` (rules and commands).

Conventions:

- `path:line` points into this repository at the revision above.
- "Engine" means Rust code that owns state and decisions. "Shell" means webviews plus the native overlay plus the Tauri host. The shell renders and forwards input. It decides nothing.
- A Swift test keeps its name in Rust, as `desktop/AGENTS.md` requires.

---

## 1. Crate layout

Six new crates join the five that exist. Each matches a real boundary: a process or language edge, a heavy dependency that other crates must not pull in, or a group of tests with their own fakes.

| Crate | Owns | Why it is its own crate |
|---|---|---|
| `perry-contract` | Every type that crosses the engine-to-shell edge: state slices, shell events, ask answers, shell commands, fixture states. Generates `desktop/ui/src/contract.ts`. | It is the wire format between Rust and TypeScript. The shell crate, the UI build and the engine all depend on it; none of them should depend on each other to get types. |
| `perry-engine` | The controllers from `App/`: session, notch presentation, foreground and background tasks, agent coordinator and app tools, guide, talk, home, onboarding, permissions, brain, integrations, browser lane, routines, shortcuts logic, voice controllers, maintenance, preferences, the composition of subsystems. One main-actor executor. | It is the product. It has no Tauri, no window system, no `unsafe`. Every test in it runs headless on Windows and Linux against `perry_platform::testing` fakes. |
| `perry-drivers` | The two screen driver clients and the worker service: `AgentDesktopClient`, `AgentDesktopCommand`, `AgentDesktopSnapshot`, `CuaDriverClient`, `CuaWindowState`, `CuaCapabilityManifest`, both configurations, `ScreenDriverModels`, `ComputerAction`, `ScreenWorkerService`, `RuntimeExecutableVerifier`. | External process protocols (CLI JSON and MCP over stdio) with 237 tests and their own fake binaries. The engine sees only the `ScreenWorker` trait. |
| `perry-voice` | Audio and speech engines with no product state: recognition sessions, cloud and Kokoro TTS, the `perry-voice` helper protocol, mic capture and level math, language detection, the realtime voice session and its transport. | Heavy dependencies (ONNX Runtime, audio I/O, WebSocket) that must not reach the engine's test build. 89 tests. |
| `perry-overlay` | The port of `Packages/PerryOverlay` (character rig, ink strokes, caption placement, guidance marks, companion follower springs) plus the notch geometry, layout, shape and eye models from `App/Notch`. Produces display lists. | The native drawing path the spike requires (resting eyes and pointing overlay drawn without a webview). Pure, testable geometry and animation. It renders through a perry-platform surface, so it stays free of `unsafe`. |
| `perry-app` | The Tauri 2 binary: composition root that wires the engine to real platform impls, the Tauri command and event bridge, webview windows, overlay host thread, tray, single instance, deep links, updater hook, packaging. | The only crate that depends on Tauri. Everything below it is testable without a window system. |

Plus one non-Rust tree: `desktop/ui/`, the TypeScript web front end for the notch webview (peek, workspace, focused mode, settings, onboarding) and the permission helper window. It renders `perry-contract` state and sends `ShellEvent`s. No business logic.

Dependency edges (arrow means "depends on"):

```
perry-app ──► perry-engine ──► perry-drivers ──► perry-guide, perry-runtimes, perry-core, perry-platform
    │              │      └──► perry-voice ────► perry-brain, perry-core, perry-platform
    │              ├──► perry-contract ──► perry-overlay (state types only), perry-brain, perry-guide, perry-core
    │              └──► perry-brain, perry-guide, perry-runtimes, perry-core, perry-platform
    ├──► perry-overlay ──► perry-platform (overlay surface and display list types)
    └──► perry-contract, perry-platform
desktop/ui ──► contract.ts (generated from perry-contract)
```

Rules for the edges:

- `perry-contract` holds data only: serde types, no behavior beyond constructors and derived fields that are pure functions of the data. It reuses ported types (`PerryThread`, `TaskRecord`, `LearnedRoutine`, `MemoryRecord`, `TrustTier`) rather than copying them; those gain `serde` derives where missing.
- `perry-overlay` defines the overlay state types (`OverlayState`, `GuidanceOverlay`, `EyeMood`). `perry-contract` re-exports them, so the overlay never depends on the engine.
- `perry-platform` stays the only crate with `unsafe` (`desktop/AGENTS.md`, Rules). The Win32 DirectComposition and X11 or layer-shell surfaces live there as `overlay::OverlaySurface`. `perry-overlay` hands it display lists.
- No crate except `perry-app` depends on `tauri`.

Rejected splits, and why:

- One crate per controller. The controllers call each other synchronously on one actor (for example `ForegroundTaskController.cancel` reads `SessionController` and calls `AgentCoordinator` in one step, `App/ForegroundTaskController.swift:488-493`). Splitting them would force async edges where Swift has none, and that would break the atomic steps the TLA+ model relies on (section 5).
- Talk as its own crate. `TalkSession` calls into home, coordinator and guide through closures (`App/Talk/TalkSession.swift:35-60`); it is one module of the engine.

---

## 2. The engine-to-shell contract

### 2.1 The problem in the Swift code

The Mac controllers write straight into SwiftUI observable objects and present SwiftUI views:

- `TalkSession` sets `overlayState.voiceState` and `overlayState.buddyState` 18 times (`App/Talk/TalkSession.swift`, grep `overlayState.`). `VoiceController` does it 33 times, `SpeechOutput` 11 times.
- `NotchPresentation` stores `AnyView` content and closures (`App/NotchPresentation.swift:10-18`). Controllers put views in it: `AgentActivityStripView` (`App/ForegroundTaskController.swift:420`), `GuideControlsView` (`App/GuideSessionCoordinator.swift:241`), `RoutineReviewView` (`App/RoutineLibraryController.swift:215`), `RoutineOfferView` (`App/AppSubsystems.swift:579`), intent cards (`App/IntentCardPresenter.swift:28`), dialogs (`App/NotchDialog.swift:45`), confirmations (`App/NotchConfirmation.swift:24`), task questions (`App/TaskQuestionView.swift:5-12`), background approvals (`App/Home/BackgroundTasksView.swift:153`), voice (`App/SessionPanelPresenter.swift:184`).
- `ask` suspends a controller until a view closure answers (`App/NotchPresentation.swift:58-89`).
- Views hold logic too: 109 `.task`, `.onAppear`, `.onChange`, `.onReceive` and `.onDisappear` modifiers in `App/` view files (most in `App/CompactConversationView.swift` 12, `App/Onboarding/InterviewBeat.swift` 10, `App/Settings/VoiceSettingsPage.swift` 8).

In the port the engine owns all of that state. Views become pure functions of a state slice.

### 2.2 Threading model: one main actor

The engine runs every controller on one OS thread with a current-thread tokio runtime and a `LocalSet`. That is the port of `@MainActor`.

- Controller state lives in `RefCell`s owned by the main actor. A `RefCell` borrow must never live across an `.await`. Clippy's `await_holding_refcell_ref` is in the `suspicious` group, which the workspace already denies (`desktop/Cargo.toml`, `[workspace.lints.clippy] all = "deny"`).
- A Swift `@MainActor` method with no `await` becomes a Rust method with no `.await`. It runs to completion with no interleaving. This is what keeps the TLA+ model's atomic steps atomic (section 5).
- A Swift `await` stays an `.await` at the same point. Other main-actor work may run there, as in Swift.
- A Swift `Task { @MainActor in ... }` becomes `spawn_local`. A Swift detached or actor-isolated task becomes a `tokio` task on the shared multi-thread runtime, reporting back by message.
- Inputs from other threads (input hooks, audio callbacks, driver readers, Tauri command handlers) never touch engine state. They post an `EngineMsg` into the main actor's unbounded mailbox. Pointer-move messages coalesce: the mailbox keeps only the latest unprocessed one.
- The engine never blocks a hook thread. Windows removes a low-level hook that exceeds `LowLevelHooksTimeout` (`docs/port/platform-services.md` section 4).

### 2.3 State slices

The shell renders `AppState`, a set of slices. Each slice is a plain serde struct in `perry-contract::state::<slice>`, one file per slice. Every field below is read by a Mac view today. Derived values the views compute are computed by the engine and sent as fields, so the shell holds no logic.

Observed objects found by `grep -rn '@ObservedObject|@StateObject|@EnvironmentObject' App`: `AgentActivityStripState`, `BrainController`, `LocalBrain`, `AppController`, `HomeModel`, `NotchPresentation`, `NotchExpansion`, `CustomConnectors`, `GuideControlsState`, `BackgroundTaskController`, `NotchEyesModel`, `TalkSession`, `OnboardingDirector`, `InterviewModel`, `InterviewListener`, `KokoroInstaller`, `VoiceKeyCapture`, `PermissionGuideCoordinator`, `RoutineReviewState`, `MicrophoneLevelMeter`, `ShortcutCheck`. Plus `PerryCursorState` and `OverlayPointer` in PerryOverlay, and `@AppStorage` preferences.

| Slice | Field (Rust name: type) | Swift source |
|---|---|---|
| `session` | `state: SessionState` with variants idle, invoking, guiding, asking, talking, executing, reporting, failed | `App/SessionController.swift:257-266` |
| | invoking: `id, started_at` | `:7-16` |
| | guiding: `id, thread_id, goal, started_at, app_bundle_id, planned_steps, steps, presented_step_ids, actionable_step_ids` | `:18-28` |
| | asking: `id, thread_id, pending_guide_request, started_at, question, answer_text, follow_up_prompt, turn_count, is_working` | `:30-40` |
| | talking: `id, thread_id, started_at, transcript, answer_text, turn_count, is_listening, is_working` | `:42-51` |
| | executing: `task_id, goal, started_at, app_bundle_id, provider_route, workspace, lifecycle, step_evidence, verification_evidence, stop_requested, finalization_outcome, total_steps, initial_warnings` plus derived `phase, progress, current_tier, is_finalized, pending_approval_id` | `:130-226` |
| | reporting: `task_id, summary, outcome`; failed: `task_id, goal, message` | `:228-255` |
| | `status_line: String`, `transcript_preview: String` | `App/AppController.swift:60-61` |
| `notch` | `entries: Vec<NotchEntry>` with `id, priority (activity, voice, guide, routine, approval), title, card: NotchCard, preserves_workspace, content_height` | `App/NotchPresentation.swift:6-21` |
| | `shows_interaction: bool`; derived `current: Option<EntryId>` (highest priority, latest on ties) | `:22`, `:28-32` |
| | `open, content_shown, peeking, onboarding_height, peek_height, peek_thread` | `App/Notch/NotchExpansion.swift:5-10` |
| | `layout_mode`, `panel_frame` (engine computes from display info; see 2.6) | `App/Notch/NotchLayout.swift:44-76`, `App/NotchPresentation.swift:26` |
| | `status_pill: Option<StatusPill>` | `App/NotchStatusController.swift:76-118` |
| | `peek_rows: Vec<PeekRow>` with `id, kind (needs_you, setup, task{working}, perry, suggestion), title, status, brand` (P0 correction: derived by `PeekRow.rows(model:presentation:)`, missing from this table) | `App/Notch/NotchPeekView.swift:6-60` |
| `activity` | `phase (idle, starting, working, paused, confirming, verifying, reporting, failed), title, detail, progress, tier, verification, steps[id, summary, tier, reversible, timestamp, verification], started_at, is_expanded, can_retry, handed_to_human` | `App/AgentActivityStripState.swift:5-37` |
| | derived `steering_available, take_over_available, stop_available, retry_available` | `:39-53` |
| `guide_controls` | `step_position, target_label, marker_captions, pending_prompt, pending_choices, has_postcondition, can_go_back`, derived `map_is_presented, input_is_pending` | `App/GuideControlsView.swift:7-16` |
| `routine_review` | `phase, event_count, name, steps, parameterized_steps, parameter_prompts[(name, prompt)], parameter_values` | `App/RoutineReviewView.swift:10-16` |
| `talk` | `click_state (idle, requesting_permission, listening, thinking, speaking, failed), transcript, answer, error, level, end_progress` | `App/Talk/TalkSession.swift:26-33`, `:73-78` |
| `overlay` | `buddy_state, task_bubble_text, voice_state, audio_power_level, detected_element_location, detected_element_frame, agent_task_bubble_text, external_cursors[id, location, caption, accent_hex], guidance_overlays[id, kind, points, rect, style, duration, created_at, nearby_controls], circle_live_points, circle_snapped_rect, circle_snap_label, control_glow_rect, control_glow_label, overlay_visible, panel_screen_frame` | `Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:88-109`, `GuidanceModels.swift:94-102` |
| | `pointer_position, pointer_on_screen` | `Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift:138-139` |
| | `eyes: { mood (resting, listening, working, needs_you, asleep), lid, look, swollen }` | `App/Notch/NotchEyes.swift:5-14`, `:48-51` |
| `home` | `new_conversation_target, conversation_targets, conversation_positions, new_conversation_draft, is_creating_conversation, search, unsaved_inputs, saving_inputs, storage_error, drafts, pending_questions, queued_follow_ups, paused_queues, thread_errors, threads, perrys, sidebar_selection, composer_mode, composer_notice, working_threads, stopping_threads, streaming_answers, suggestions, routines, remembered` | `App/Home/HomeModel.swift:58-153` |
| | `onboarding_active: bool` (the Mac holds the director here) | `:62` |
| | derived per thread: `draft`, `displayed_turns`, `is_busy`, `answer_blocks`; derived list `filtered_threads` | `:124`, `:126-137`, `:179-181`, `:109-115`; answer blocks from the formatting checked in `AppTests/NotchSurfaceRenderTests.swift` (`testAnswerSplitsFencedCodeIntoCopyableBlocks`) |
| | `running_threads` (feeds `working_threads`) | `App/Tools/AgentCoordinator.swift:87`, `App/Home/HomeController.swift:61` |
| `background_tasks` | `records, persistence_error, running_count, undoing_ids` plus per record `is_running, message, undoable_descriptions, is_undoing, can_resume` | `App/BackgroundTaskController.swift:45-48`, `:93-112`, `:385` |
| `brain` | `selected_model, is_signing_in, sign_in_error, account, local_models, local_checks, active_explanation, profiles, active_profile_id, profile_checks, acp_agent, setup_states` | `App/Brain/BrainController.swift:24-48` |
| | `local_phase` | `App/Brain/LocalBrain.swift:72` |
| | `kokoro: { downloading, failure }` | `App/Voice/KokoroVoice.swift:95-96` |
| `onboarding` | `beat, direction, permissions, choosing_brain` | `App/Onboarding/OnboardingDirector.swift:24-27` |
| | `interview: { step, reaction, extracting, thinking, draft, facts, notes, import_failed, summary_lines, question_count }` | `App/Onboarding/InterviewModel.swift:74-81`, `:97`, `:148-152` |
| | `listening` | `App/Onboarding/InterviewListener.swift:9` |
| `permission_guide` | `phase` | `App/Permissions/PermissionGuideCoordinator.swift:17` |
| `connectors` | `connectors, status, sign_in_not_saved` | `App/CustomConnectors.swift:44-46` |
| `settings` | `preferences: Preferences` (every key in `App/PerryPreferences.swift:48-150`) | `App/PerryPreferences.swift` |
| | `mic_meter: { level, is_running, problem }` | `App/Voice/MicrophoneLevelMeter.swift:6-8` |
| | `shortcut_check: result`, `voice_key_capture: state` | `App/Shortcuts/ShortcutCheck.swift:12`, `App/Settings/VoiceKeyCapture.swift:15` |

`NotchCard` replaces `AnyView`. One variant per presenter, each carrying only the data its view reads:

| Variant | Data | Answers | Swift source |
|---|---|---|---|
| `ActivityStrip` | none (reads the `activity` slice) | none; actions are events | `App/ForegroundTaskController.swift:419-430` |
| `GuideControls` | none (reads `guide_controls`) | none | `App/GuideSessionCoordinator.swift:237-252` |
| `IntentCard` | `title, detail, tier, target_summary, required_phrase, approve_label, always_allow_label, reversible` | `Bool`, plus `AlwaysAllow` | `App/Tools/ToolApprovalPresenter.swift:29-42`, `App/IntentCardPresenter.swift:18-38` |
| `Dialog` | `title, message, cancel_title, actions[title, role], confirms_on_return` | action index or cancel | `App/NotchDialog.swift:5-76`, `App/NotchConfirmation.swift:23-35`, `App/FailureNotice.swift:26-46` |
| `TaskQuestion` | `prompt, choices (at most 3)` | chosen or cancelled | `App/TaskQuestionView.swift:4-12` |
| `RoutineReview` | none (reads `routine_review`) | none | `App/RoutineLibraryController.swift:211-230` |
| `RoutineOffer` | none (the copy is fixed text in the view) | show me or not now | `App/AppSubsystems.swift:579-590`, `App/RoutineOffer.swift:30-50` |
| `Voice` | none (reads `talk`) | none | `App/SessionPanelPresenter.swift:172-222` |
| `BackgroundApproval` | record id, revision (the action is read from the record in `background_tasks`) | approve or deny | `App/Home/BackgroundTasksView.swift:150-160`, `App/BackgroundTaskController.swift:315-333` |

### 2.4 Shell events (shell to engine)

One serde enum `ShellEvent`. Every user action a Mac view or global monitor delivers today has a variant. Grouped by surface:

| Group | Variants | Swift entry point |
|---|---|---|
| Global gestures | `TalkKeyDown, TalkHoldCommitted, TalkKeyUp, TalkHoldCancelled, BargeIn` | `App/Talk/TalkSession.swift:122-215`, fed by `App/Talk/ModifierHoldMonitor.swift` |
| | `TypeGesture, DictateBegin{steering}, DictateFinish, DictateCancel` | `App/VoiceController.swift:185-311` |
| | `OpenHotkey, ToggleNotch, Escape` | `App/HotkeyController.swift:107`, `App/Notch/NotchPresence.swift:180-200` |
| | `CircleBegin{point}, CircleMove{point}, CircleEnd{point}` | `App/SpatialInputMonitor.swift:42-99`, `App/SpatialSelectionController.swift:35-41` |
| Pointer | `PointerMoved{screen, point}` (hover peek, companion, marks dismissal), `GlobalClick{point}` (guide click advance) | `App/Notch/NotchPresence.swift:61-76`, `App/ClickAdvanceObserver.swift`, `PerryTypes.swift:126-131` |
| Notch | `PeekOpen{row}, PeekExpand, PeekSettings, PeekApps, PeekBack, ShowInteraction, CollapseNotch, ShowWorkspace, MeasureEntry{id, height}, DismissCurrent` | `App/Notch/NotchPeekView.swift:82-85`, `:131-132`, `App/CompactConversationView.swift:56`, `App/SessionPanelPresenter.swift:223-245`, `App/NotchPresentation.swift:45-56` |
| | `NotchAnswer{entry_id, answer}` for every card in 2.3 | `App/NotchPresentation.swift:58-93` |
| Activity strip | `TaskPause, TaskResume, TaskStop, TaskRetry, TaskSteer{text}, TaskTakeOver, ToggleStripExpanded` | `App/AgentActivityStrip.swift:9-14` → `App/ForegroundTaskController.swift:431-519` |
| Guide controls | `GuideDone, GuideBack, GuideSkip, GuideRepoint, GuideSelectMarker{i}, GuideChooseInput{i}, GuideTakeOver, GuideStop` | `App/GuideControlsView.swift:31-38` → `App/GuideSessionCoordinator.swift:197-252` |
| Routines | `RoutineStopRecording, RoutineDiscard, RoutineSave, RoutineSaveAndTry, RoutineRun, RoutineEdit{name, parameterized, values}, RoutineToggleRecording, RoutineRunLibrary{id}, RoutineRemove{id}` | `App/RoutineReviewView.swift:55-59`, `App/RoutineLibraryController.swift:55-112` |
| Click to talk | `ClickStart{for_reply}, ClickSendNow, ClickFinishListening, ClickReset, ClickCancel` | `App/Talk/TalkSession.swift:465-543` |
| Home | `NewDraftChanged, StartConversation, Send{thread, text}, DraftChanged, Stop{thread}, SendQueuedNow, RemoveQueued, ResolveInterrupted, RestoreWaitingInput, RemoveWaitingInput, RetryInputSave, DiscardUnsavedInput, ForgetMemory, SelectPerry, SuggestionAct, SuggestionAdjust, SuggestionDismiss, SearchChanged, Select{selection}, ComposerMode, Scroll{thread, position}, OpenHome, CloseHome` | `App/Home/HomeModel.swift:75-76`, `:102-107`, `:154-224`, `App/Home/HomeConversationView.swift:307`, `App/Home/HomeController.swift:149-168` |
| Background tasks | `BgQueue, BgPause, BgResume, BgResumeAll, BgCancel, BgDiscard, BgApprove, BgDeny, BgApproveWorkspace, BgUndo` | `App/BackgroundTaskController.swift:112-481` |
| App | `Wake, Dismiss, ToggleSession, ShowWhatsNew, WhatsNewDone, RunOnboarding{force}, OpenOnboardingSettings, OpenSettings{page}, Quit, ExportDiagnostics, RequestCompleteErasure` | `App/AppController.swift:275-361`, `App/MaintenanceCoordinator.swift:76-102`, `App/DiagnosticsExporter.swift` |
| Onboarding | `OnbStart{resume}, OnbSkip, OnbAcceptName, OnbBack, OnbClose, OnbGrant{pane}, OnbIntroduceAccess, OnbRefreshPermissions, OnbBeginFirstTask, OnbChooseBrain` | `App/Onboarding/OnboardingDirector.swift:57-143` |
| Interview | `IvConfirmPronunciation, IvSayName, IvAnswer{text}, IvChooseImport, IvAllowImport, IvCancelImport, IvSuspendImport, IvConfirmSummary, IvCorrect{text}, IvDraft{text}, IvToggleNote{id}` | `App/Onboarding/InterviewModel.swift:108-299` |
| Permissions | `PermDragBegan, PermDragEnded{accepted}, PermReopenSettings, PermRestart, PermClose` | `App/Permissions/PermissionGuideCoordinator.swift:119-145` |
| Brain | `SetModelChoice, SetAcpAgent, AddProfile{profile, key}, RemoveProfile, SetActiveProfile, CheckProfile, CheckLocalModel, CancelLocalCheck, ChooseLocalOffer, SignInChatGPT, CancelSignIn, SignOut, InstallKokoro` | `App/Brain/BrainController.swift:121-602`, `App/Brain/LocalBrain.swift:132`, `App/Voice/KokoroVoice.swift:98` |
| Integrations | `ConnectorAdd, ConnectorReconnect, ConnectorRemove, IntegrationSignIn, IntegrationDisconnect, CancelAuthorization` | `App/CustomConnectors.swift:84-182`, `App/OAuthCoordinator.swift:38-134` |
| Settings | `SetPreference{key, value}` for every key in `App/PerryPreferences.swift:48-150`; `UpdateGesture{role, gesture}`; `ShortcutCheckBegin, ShortcutCheckCancel`; `VoiceKeyGet{service}, VoiceKeySubmit{text}, VoiceKeyStop`; `MicMeterStart, MicMeterStop` | `App/AppController.swift:361`, `App/VoiceController.swift:468-472`, `App/Shortcuts/ShortcutCheck.swift:15-34`, `App/Settings/VoiceKeyCapture.swift:22-42` |
| Windows | `WindowShown{kind}, WindowHidden{kind}, ScaleChanged{device_pixel_ratio}, DisplaysChanged` | `App/SessionPanelPresenter.swift:245`, spike report "Problems hit" 4 |

`SetPreference` goes through the engine's `preferences` module, never straight to disk from the shell. That keeps the Mac rule "Preferences go through `App/PerryPreferences.swift`" (`AGENTS.md`, Rules and their enforcement).

### 2.5 Commands from engine to platform and shell

The engine calls two kinds of interface. Both are traits with a recording test double.

1. Platform services (section 6): `perry_platform` traits the engine calls directly, for example `WindowCapture::capture`, `AudioInput::start`, `Notifier::post`.
2. `Shell`, defined in `perry-engine::shell`, implemented by `perry-app` and by `RecordingShell` in tests:

| Method | Replaces |
|---|---|
| `show_notch(screen, activate: bool, peek: bool)`, `hide_notch()`, `place_notch(frame)`, `focus_notch_without_activating()` | `App/SessionPanelPresenter.swift:26-110`, `:139-170`; `App/AppController.swift:140` |
| `reactivate(app: AppRef)` | `App/IntentCardPresenter.swift:26-36`, `App/SessionPanelPresenter.swift:103-110` |
| `open_window(kind)`, `close_window(kind)` for the permission helper | `App/Permissions/PermissionHelperPanel.swift` |
| `play_cue(Cue)` (wake, send, receive, done, fail) | `App/SoundPlayer.swift:26-75` |
| `set_tray_menu(MenuModel)` | `App/StatusMenuController.swift:4-105`, `App/AppController.swift:245-274` |
| `ui(UiCommand)`: focus composer, focus search, scroll to latest, focus steering field, focus phrase field | `App/Home/WorkspaceComponents.swift:49-53`, `App/IntentCardView.swift:125-128`, `App/AgentActivityStrip.swift:43-48` |
| `quit()`, `relaunch()` | `App/MaintenanceCoordinator.swift:34-76`, `App/Permissions/GrantMonitor.swift:118-128` |
| `publish(StateUpdate)` (P0 addition): the coalescing publisher in `perry-engine::publisher` hands each changed slice to the shell, which emits `perry:state` | 2.6 rule 2, 2.7 |

Overlay drawing is not a command. The engine publishes `OverlayState` on a `tokio::sync::watch` channel. The overlay thread in `perry-app` reads it, runs `perry-overlay` to build display lists, and presents through `perry_platform::overlay::OverlaySurface`.

### 2.6 Ordering rules

1. Every state change happens on the main actor and bumps one global `revision: u64`.
2. The bridge publishes a slice only if it changed, at most once per 16 ms per slice, latest value wins. With no change, nothing is sent and no timer runs. This keeps the idle budget (0.5% CPU, `AGENTS.md`, Lab) on the engine side.
3. A webview on load calls `perry_snapshot` and then applies `perry:state` events with a higher revision. It drops older ones.
4. Each Tauri command handler enqueues its `ShellEvent` into the mailbox before its first `.await`. Events from one window keep their order.
5. Asks: the engine creates the entry id and holds a `oneshot` sender. An answer for an id that is no longer pending is ignored. Dismiss resolves to the ask's `cancelled` value. This is `App/NotchPresentation.swift:69-93`.
6. Run controls (`TaskPause`, `TaskResume`, `TaskStop`) are handled in one main-actor step that changes the session phase and the run's control flags together, with no `.await` between (section 5).
7. Geometry: webviews report `devicePixelRatio`. Window sizes and hit rectangles use the page ratio, not the monitor DPI (spike report, "Problems hit" 4). The engine computes layout in logical points from `Displays` info, as the Mac does in `App/Notch/NotchLayout.swift:44-76`.
8. Idle: nothing in a webview may animate at rest (spike verdict). Animations run only on state change. Resting eyes and their blink are native.

### 2.7 Tauri mapping

| Contract piece | Tauri |
|---|---|
| `ShellEvent` | One command, `perry_dispatch(event: ShellEvent) -> Result<(), DispatchError>`. It returns after the event is queued, not after it is handled. |
| Snapshot | `perry_snapshot(slices: Vec<SliceId>) -> Snapshot { revision, slices }` |
| State | Event `perry:state` with `{ revision, slice, value }`, sent with `emit_to` only to windows that subscribed to that slice |
| `UiCommand` | Event `perry:ui` to the target window |
| Types | `ts-rs` exports every contract type to `desktop/ui/src/contract.ts`. A test fails if the checked-in file differs from a fresh export. |

Windows: one notch webview per screen is not needed. The Mac opens the panel on the screen under the pointer (`App/SessionPanelPresenter.swift:153`). The port keeps one notch webview and moves it. The native eyes plate and overlay exist per screen.

---

## 3. File-by-file map

Targets: `E` perry-engine, `D` perry-drivers, `V` perry-voice, `O` perry-overlay, `A` perry-app, `UI` desktop/ui view code ("shell only"), `P` a perry-platform trait implementation. Line counts and classes come from `docs/port/macos-coupling.md`, Appendix.

### 3.1 App/ (root)

| File | Lines | Class | Target |
|---|---|---|---|
| AXAppChangeMonitor | 133 | UI/OS | P `accessibility::AppChangeMonitor` |
| AXQuery | 43 | UI/OS | P `accessibility` |
| AgentActivityStrip | 379 | UI/OS | UI (focused mode) |
| AgentActivityStripState | 185 | Logic | E `tasks::activity` |
| AgentDesktopClient | 1011 | Mixed | D `agent_desktop::client` (lift list in 3.11) |
| AgentDesktopCommand | 246 | Logic | D `agent_desktop::command` (process groups via `ProcessLauncher`) |
| AgentDesktopConfiguration | 74 | Mixed | D `agent_desktop::configuration` |
| AgentDesktopSnapshot | 294 | Mixed | D `agent_desktop::snapshot` (image work via `ImageCodec`) |
| AppController | 375 | Mixed | E `app::controller` (wake, dismiss, toggle, menu model); A for `NSApplicationDelegate` parts |
| AppSubsystems | 651 | Mixed | E `app::subsystems` (wiring); A `composition` (real impls) |
| AudioRouteMonitor | 207 | UI/OS | P `audio::RouteMonitor` |
| BackgroundTaskContextStore | 224 | Logic | E `background::context_store` |
| BackgroundTaskControlScope | 67 | Logic | E `background::control_scope` |
| BackgroundTaskController | 948 | Mixed | E `background::controller` |
| BackgroundTaskLaunchGate | 52 | Logic | E `background::launch_gate` |
| BackgroundTaskRecoveryNotice | 29 | Logic | E `background::recovery_notice` |
| ClickAdvanceObserver | 37 | UI/OS | E `guide::click_advance` over P `InputMonitor` |
| CommandRouter | 157 | Logic | E `session::command_router` |
| CompactConversationView | 305 | UI/OS | UI (notch root); its 12 lifecycle modifiers move to E `notch` |
| CompleteErasureCoordinator | 307 | Logic | E `maintenance::erasure` |
| CompleteErasurePrompt | 13 | Logic | E `maintenance::erasure` |
| CompositeActionVerifier | 121 | Logic | E `tasks::verifier` |
| ComputerAction | 161 | Logic | D `models::computer_action` |
| CuaCapabilityManifest | 99 | Mixed | D `cua::manifest` |
| CuaDriverClient | 877 | Mixed | D `cua::client` |
| CuaDriverConfiguration | 127 | Mixed | D `cua::configuration` (identity via P `CodeIdentity`) |
| CuaWindowState | 221 | Logic | D `cua::window_state` |
| CustomConnectors | 325 | Mixed | E `integrations::custom_connectors` |
| CustomConnectorsSection | 188 | UI/OS | UI (settings) |
| DebugActivityFixture | 82 | Logic | E `debug` (feature `lab`). P0 correction: the fixture data is `perry-contract::fixtures::activity_fixture`, as 7.2 scopes it; the launch hook that shows it stays in `debug` |
| DebugLaunchSeams | 311 | UI/OS | E `debug` plus A lab control channel (feature `lab`) |
| DebugStateFixtures | 258 | UI/OS | `perry-contract::fixtures` (fixture states for visual tests). P0 correction: the catalog, titles and status text are there; the session states need engine types, so `perry_engine::fixtures::app_state` builds each `AppState` and a drift test writes them to `desktop/ui/fixtures/<raw value>.json` |
| DemonstrationRecorder | 218 | Mixed | E `routines::recorder` over P `InputMonitor` |
| DiagnosticsExporter | 77 | UI/OS | A (save dialog) plus E `maintenance::diagnostics` |
| DiagnosticsReporter | 146 | Logic | E `maintenance::diagnostics` |
| DictationController | 425 | Mixed | E `voice::dictation` over V `stt` |
| EnvironmentProbe | 257 | Mixed | E `tasks::environment` over P `Workspace` |
| ExecutionFinalizer | 142 | Logic | E `tasks::finalizer` |
| FailureDrill | 19 | Logic | E `debug` |
| FailureNotice | 63 | UI/OS | E `notch::failure_notice` (it builds a dialog card) |
| ForegroundTaskController+Routine | 356 | Logic | E `tasks::routine_run` |
| ForegroundTaskController | 681 | Mixed | E `tasks::foreground` |
| GuideControlsView | 163 | UI/OS | UI; `GuideControlsState` (`:6-13`) to E `guide::controls` |
| GuideDrillRecorder | 56 | Logic | E `guide::drill` |
| GuideFinalizer | 56 | Logic | E `guide::finalizer` |
| GuideSessionBridge | 133 | Mixed | E `guide::bridge` |
| GuideSessionCoordinator+FullPath | 119 | Logic | E `guide::coordinator` |
| GuideSessionCoordinator | 644 | Mixed | E `guide::coordinator` (lift list in 3.11) |
| GuideSessionPorts | 53 | Mixed | E `guide::ports` |
| GuideVoiceCommands | 111 | Mixed | E `guide::voice_commands` over V `stt` |
| GuideWorkerSession | 140 | Logic | E `guide::worker_session` |
| HotkeyController | 151 | UI/OS | E `shortcuts::hotkey` over P `GlobalHotkeys` |
| IconViews | 263 | UI/OS | UI; brand table (`:188-197`) to E `integrations::app_icons` per OS |
| InkButtonStyle | 259 | UI/OS | UI |
| IntegrationConnections | 150 | Logic | E `integrations::connections` |
| IntegrationRow | 348 | UI/OS | UI |
| IntentCardPresenter | 89 | UI/OS | E `notch::intent_card` (ask plus focus return through `Shell::reactivate`) |
| IntentCardView | 174 | UI/OS | UI |
| LaunchOverrides | 21 | Logic | E `app::launch_overrides` |
| LoginItem | 14 | UI/OS | P `LoginItem` |
| MaintenanceCoordinator | 304 | Mixed | E `maintenance::coordinator` |
| MenuBarReader | 35 | UI/OS | P `accessibility` (Windows: none; Linux: AT-SPI app menu) |
| NotchConfirmation | 39 | UI/OS | E `notch::confirmation` |
| NotchDialog | 224 | UI/OS | E `notch::dialog` (lines 5-76); UI for the view (`:78-224`) |
| NotchPresentation | 137 | UI/OS | E `notch::presentation` (lines 4-102); the `NSPopUpButton` menu (`:106-137`) to UI |
| NotchStatusController | 199 | UI/OS | E `notch::status_pill` (when to show); UI draws it |
| OAuthCoordinator | 418 | Mixed | E `integrations::oauth` |
| OAuthCredentials | 202 | Logic | E `integrations::oauth_credentials` |
| OAuthSignIn | 122 | UI/OS | E `integrations::sign_in` over P `AuthSession` |
| PerformanceSampleLog | 211 | Logic | E `maintenance::perf_log` |
| PerryApp | 60 | UI/OS | A `main` |
| PerryCursorState+Guide | 67 | Mixed | E `guide::cursor` |
| PerryErasureErasers | 610 | Logic | E `maintenance::erasers` |
| PerryPanel | 33 | UI/OS | A `windows` |
| PerryPreferences | 154 | Logic | E `preferences` over P `Defaults` |
| PerrySchedulerController | 95 | Mixed | E `home::scheduler` over P `SessionMonitor` |
| PerryTheme | 111 | UI/OS | UI tokens; `perry-overlay::theme` for native colors |
| PushToTalkController | 169 | UI/OS | E `shortcuts::push_to_talk` |
| RemoteIntegrationCatalog | 364 | Logic | E `integrations::catalog` |
| RemoteIntegrationClient | 287 | Logic | E `integrations::client` |
| RemoteIntegrationWrites | 212 | Logic | E `integrations::writes` |
| RoutineLibraryController | 239 | Mixed | E `routines::library` |
| RoutineOffer | 59 | UI/OS | E `routines::offer` (copy and state); UI view |
| RoutineReviewView | 187 | UI/OS | E `routines::review` (`RoutineReviewState`, `:7-51`); UI view |
| RoutineRunCopy | 37 | Logic | E `routines::copy` |
| RunHandle | 46 | Logic | E `tasks::run_control` (redesigned, section 5) |
| RuntimeCatalog | 38 | Logic | E `brain::runtimes` |
| RuntimeExecutableVerifier | 124 | Mixed | D `verify` over P `CodeIdentity` |
| RuntimeInventory | 187 | Logic | E `brain::runtimes` |
| RuntimeSetup | 106 | Logic | E `brain::runtimes` |
| ScreenDriverModels | 224 | Mixed | D `models` (`ScreenCodeIdentity` via P `CodeIdentity`) |
| ScreenGuideTreeReader | 99 | Logic | E `guide::tree_reader` |
| ScreenWorkerService | 410 | Logic | D `worker` |
| SessionController | 713 | Logic | E `session::controller` (whole type, as is) |
| SessionPanelPresenter | 282 | UI/OS | E `notch::panel` (lines 130-280: which surface shows when); A `windows::notch` (lines 26-110: window calls) |
| SoundPlayer | 75 | UI/OS | E `app::sound` (cue choice, dedupe `:45-62`); P `AudioOutput`, P `FocusMode` |
| SpatialInputMonitor | 136 | UI/OS | E `shortcuts::spatial_input` over P `InputMonitor` |
| SpatialSelectionController | 101 | Mixed | E `shortcuts::spatial_selection` |
| SpeechLanguageDetector | 20 | UI/OS | V `language` |
| StatusMenuController | 105 | UI/OS | E `app::menu` (model); A tray |
| SuggestionController | 179 | Logic | E `home::suggestions` |
| SystemCalendar | 108 | UI/OS | P `Calendar` |
| SystemCalendarRow | 76 | UI/OS | UI |
| SystemNotifier | 122 | UI/OS | E `app::notifier` (actions), P `Notifier` |
| TaskQuestionView | 45 | UI/OS | E `notch::task_question` (`:4-12`); UI view |
| TypedActionRouter | 64 | Logic | E `tasks::typed_router` |
| UpdateNoticeController | 89 | UI/OS | E `maintenance::update_notice`, P `Updater` |
| VoiceController | 540 | Mixed | E `voice::controller` (lift list in 3.11) |
| WakeWordListener | 240 | Mixed | E `voice::wake_word` over V `kws` |

### 3.2 App/Brain

| File | Lines | Class | Target |
|---|---|---|---|
| AcpAgentSection, BrainChoiceSection, CloudBrainList, LocalBrainView, LocalModelList, ModelProfilesSection | 143, 109, 128, 195, 83, 197 | UI/OS | UI (settings and onboarding) |
| BrainController | 718 | Mixed | E `brain::controller`; vision probe image (`:255-270`) via `ImageCodec`; sign-in URL via P `UrlOpener` (`:105`); `perry-mcp` lookup (`:622`, `:664`) via resource dir |
| ConversationLearner | 72 | Logic | E `brain::learner` |
| LocalBenchmark | 131 | Logic | E `brain::local::benchmark` |
| LocalBrain | 193 | Logic | E `brain::local::brain` |
| LocalEngine | 219 | Mixed | E `brain::local::engine` (port via `LoopbackListener`, process via `ProcessLauncher`) |
| LocalEngineProvider | 49 | Logic | E `brain::local::provider` |
| MachineProfile | 63 | UI/OS | P `MachineProbe` |
| ModelDownloader | 194 | Logic | E `brain::local::downloader` |
| ModelProfiles | 72 | Logic | E `brain::profiles` |

### 3.3 App/Browser

| File | Lines | Target |
|---|---|---|
| BrowserLane | 203 | E `browser::lane` |
| BrowserTools | 464 | E `browser::tools` |
| ChromeDevTools | 285 | E `browser::devtools`; browser table (`:43-58`) per OS (section 6.3) |

### 3.4 App/Home

| File | Lines | Target |
|---|---|---|
| BackgroundTasksView, HistoryView, HomeConversationView, HomeView, NotchWorkspaceView, PerryEditorView, WhatsNewView, WorkspaceComponents | 318, 246, 538, 472, 708, 189, 63, 176 | UI (workspace). Lifecycle modifiers in `HomeConversationView` (5) and `NotchWorkspaceView` (5) move to E `home` |
| HomeController | 616 | E `home::controller` (lift list in 3.11) |
| HomeHoverIntent | 80 | E `home::hover_intent` |
| HomeModel | 258 | E `home::model` (state plus the methods `:174-257`) |

### 3.5 App/Notch

| File | Lines | Target |
|---|---|---|
| NotchExpansion | 11 | E `notch::expansion` |
| NotchEyes | 240 | O `eyes` (model, blink schedule, moods); native draw |
| NotchGeometry | 58 | O `notch_geometry` over P `Displays` |
| NotchLayout | 90 | O `notch_layout` |
| NotchListeningView | 125 | UI |
| NotchPeekView | 255 | UI; peek row choice (`:30-31`) to E `notch::peek` |
| NotchPresence | 305 | E `notch::presence` (hover, escape, toggle, per-screen zones); A windows |
| NotchShape | 54 | O `notch_shape` (native closed tab) plus UI (open shape, CSS) |

### 3.6 App/Onboarding

| File | Lines | Target |
|---|---|---|
| FirstGoalBeat, HelloGreetingView, InterviewBeat, OnboardingBeats, OnboardingNotchView, OnboardingParts, SetupBeat | 183, 215, 425, 353, 75, 316, 442 | UI. Their 25 lifecycle modifiers move to E `onboarding` (InterviewBeat 10, SetupBeat 6, OnboardingBeats 5, FirstGoalBeat 4) |
| InterviewListener | 70 | E `onboarding::listener` over V `stt` |
| InterviewMemory | 65 | E `onboarding::memory` |
| InterviewModel | 368 | E `onboarding::interview` |
| OnboardingCoordinator | 107 | E `onboarding::coordinator` |
| OnboardingDirector | 170 | E `onboarding::director` |

### 3.7 App/Permissions

| File | Lines | Target |
|---|---|---|
| AppBundleDragView | 127 | UI (Mac only drag; Windows and Linux have no TCC list to drag into, so it is dropped there) |
| GrantMonitor | 130 | E `permissions::grant_monitor` over `PermissionProbe` |
| PermissionGuideCoordinator | 211 | E `permissions::guide`; window placement (`:183-188`) via `Shell` |
| PermissionHelperPanel | 195 | UI (permission helper window) |
| PrivacyPane | 36 | E `permissions::pane` with a per-OS URI table (section 6.3) |
| SettingsWindowTracker | 119 | E `permissions::settings_window` over P `Workspace` |

### 3.8 App/Realtime

| File | Lines | Target |
|---|---|---|
| OpenAICompatibleRealtimeVoiceTransport | 344 | V `realtime::transport` |
| RealtimeProvider | 117 | V `realtime::provider` |
| RealtimeTaskLedger | 82 | V `realtime::ledger` |
| RealtimeVoiceAudioIngress | 44 | V `realtime::ingress` over P `AudioInput` |
| RealtimeVoiceModels | 143 | V `realtime::models` |
| RealtimeVoicePipeline | 354 | V `realtime::pipeline` |
| RealtimeVoiceResponses | 378 | V `realtime::responses` |
| RealtimeVoiceSection | 123 | UI (settings) |
| RealtimeVoiceSession | 1015 | V `realtime::session` |

### 3.9 App/Settings and App/Shortcuts

| File | Lines | Target |
|---|---|---|
| AppsSettingsPage, BrainSettingsPage, DictationSettingsPage, GeneralSettingsPage, PrivacySettingsPage, SettingsPage, ShortcutsSettingsPage, VoiceSettingsPage, YouSettingsPage | 89, 97, 160, 79, 148, 405, 105, 320, 228 | UI (settings). Their 18 lifecycle modifiers move to E `settings`. `PrivacySettingsPage.swift:136-144` blocked-app names go to the per-OS table (6.3) |
| VoiceKeyCapture | 78 | E `settings::voice_key_capture`; clipboard via P `Clipboard` |
| Gesture | 162 | E `shortcuts::gesture` (key codes stay macOS codes, translated by `perry_platform::hotkeys::keymap`) |
| KeyEventSource | 157 | P `InputMonitor` |
| ShortcutCheck | 77 | E `shortcuts::check`; UI view |
| ShortcutRecorder | 344 | E `shortcuts::recorder` (capture logic); UI view |
| ShortcutRole | 102 | E `shortcuts::role` |

### 3.10 App/Talk, App/Tools, App/Voice

| File | Lines | Target |
|---|---|---|
| Talk/InkAccentSampler | 48 | E `talk::ink_accent` via `ImageCodec` |
| Talk/LocalTalkObserver | 292 | E `talk::observer` over P `Accessibility`, `Workspace`, `WindowCapture` |
| Talk/ModifierHoldMonitor | 181 | E `shortcuts::modifier_hold` (pure state machine on `KeyEvent`) |
| Talk/PointerTraceRecorder | 116 | E `talk::pointer_trace` over P `InputMonitor::pointer_location`, `Workspace::window_at` |
| Talk/RealtimeTalkVoice | 322 | V `realtime::talk_voice` |
| Talk/TalkContext | 50 | E `talk::context` |
| Talk/TalkMarks | 147 | E `talk::marks` (writes `overlay` slice) |
| Talk/TalkObservationCapture | 63 | E `talk::capture` over `PermissionProbe` |
| Talk/TalkSession+Ask | 165 | E `talk::session` |
| Talk/TalkSession | 741 | E `talk::session` (lift list in 3.11) |
| Talk/TalkSpeech | 252 | E `talk::speech` (protocols `:9-23`) over V `stt`, `tts` |
| Tools/AgentCoordinator | 618 | E `agent::coordinator` (lift list in 3.11) |
| Tools/AgentObservationStore | 143 | E `agent::observations` |
| Tools/AppToolHost | 88 | E `agent::tool_host` |
| Tools/AppTools | 67 | E `agent::tools::app` over P `Workspace` |
| Tools/DocumentTools | 86 | E `agent::tools::document` over P `Accessibility::focused_document`, P `PdfText` |
| Tools/DrawTools | 198 | E `agent::tools::draw` (writes `overlay` slice) |
| Tools/ForegroundWorkerLease | 74 | E `agent::worker_lease` over `PermissionProbe` |
| Tools/IntegrationBackendAdapter | 115 | E `agent::integration_adapter` |
| Tools/MCPSocketLifecycle | 90 | E `agent::mcp_socket` |
| Tools/PerryMCPSocket | 308 | E `agent::mcp_socket` over P `LocalSocket` (named pipe or Unix socket; the client side exists as `perry-mcp`) |
| Tools/ScreenTools | 278 | E `agent::tools::screen`; crop (`:159-170`) via `ImageCodec` |
| Tools/ToolApprovalPresenter | 77 | E `agent::approval` |
| Tools/ToolWorkerContext | 16 | E `agent::worker_context` |
| Tools/UITools | 718 | E `agent::tools::ui`; synthetic key flags (`:446-449`) via keymap |
| Voice/DictationInsertion | 220 | E `voice::insertion` over P `TextInsertion`, `Clipboard` |
| Voice/KokoroVoice | 220 | V `tts::kokoro` (helper protocol `:60-215` unchanged) |
| Voice/MicCapture | 76 | V `mic` over P `AudioInput` |
| Voice/MicrophoneDevices | 85 | P `AudioInput::devices` |
| Voice/MicrophoneLevelMeter | 55 | V `mic::meter` |
| Voice/NeuralSpeech | 342 | V `tts::neural` (cloud voices) and playback via P `AudioOutput` |
| Voice/RecognitionSession | 264 | V `stt::session` |
| Voice/SpeechOutput | 379 | E `voice::speech_output` (writes `overlay` slice) over V `tts` |

`Helpers/perry-voice/main.swift` (60 lines) becomes the `perry-voice-helper` bin in `perry-voice`, same stdin JSON and PCM protocol (`App/Voice/KokoroVoice.swift:60-215`), Kokoro on ONNX Runtime.

`Packages/PerryOverlay` (10 files, 2,567 lines, 40 tests) goes to `perry-overlay`. `OverlayHost.swift` and the `NSEvent` parts of `CompanionFollower.swift:62-81` go to P `OverlaySurface` and P `InputMonitor`.

### 3.11 What to lift from the hardest mixed files

`SessionController` (`App/SessionController.swift`): move the whole file. It has no AppKit (`docs/port/macos-coupling.md`, Large App types). `@Published state` becomes the `session` slice.

`AgentCoordinator` (`App/Tools/AgentCoordinator.swift`):
- Lift as is: `promptMode` `:56`, `run` `:158`, `runToEnd` `:185`, `runGuide` `:199`, `start` `:212`, `prepareGuideRequest` `:234`, admission `:250-262`, `waitForCompletion` `:263`, `steer` `:267`, `pause` `:272`, `resume` `:278`, `stop` `:284`, `toolTier`/`toolIsReadOnly` `:290-296`, `execute` `:298`, `agentTurn` `:348`, `consume` `:474`, `systemPrompt` `:533`, `capabilitySnapshot` `:549`, `actuationLabel` `:558`.
- Behind a trait: `ToolApprovalPresenter.present` (`:439`) becomes the `notch::intent_card` ask; the `ScreenCrop.jpeg` call (`:395`) uses `ImageCodec`.
- Change: `pause`, `resume` and `stop` call the loop's synchronous `AgentLoop::pause/resume/interrupt` directly, not through `Task { await loop?.pause() }` (section 5).

`ForegroundTaskController` (`App/ForegroundTaskController.swift`):
- Lift as is: `handleSessionState` `:95`, attempt bookkeeping `:110-118`, `start` `:119`, `startRoutine` `:124`, `startGoal` `:147`, `admitStart` `:162`, `spawn` `:180`, `perform` `:191`, `preflight` `:215`, `presentRunStart` `:240`, `runForegroundOperation` `:257`, `executeAgentRun` `:291`, `doHeadline` `:412`, `pause` through `retry` `:431-535`, `finalizeTask` `:545`, retirement `:616`.
- Behind a trait: `NotchPresentation.shared.present` with a SwiftUI view (`:420`) becomes `notch::presentation::present(ActivityStrip)`. `voice.speak` (`:164-210`, `:457`) goes through the engine's `voice` module. `PerryCursorState` writes (`:33`) go to the `overlay` slice. `SoundPlayer` goes to `Shell::play_cue`.
- `ForegroundTaskController+Routine.swift`: lift `runRoutine` `:22-121`, `handleDoEvent` `:192-233`, `handleTypedDoEvent` `:235-282`, `workspaceEffectsPlan` and `maskingSensitiveInputs` `:284-356`. The run handle changes (section 5). `presentAskUser` `:173` becomes the `TaskQuestion` ask.

`GuideSessionCoordinator` (`App/GuideSessionCoordinator.swift`):
- Lift: everything from `guideIsCurrent` `:101` to `waitForScopeCompletion` `:638`.
- Behind a trait: `NotchPresentation` with `GuideControlsView` (`:240-241`, `:327`, `:381`) becomes the `GuideControls` card and `guide_controls` slice. `AXCoordinateConverter.appKitPoint` (`:380`) is dropped: AX and Win32 or X11 use the same top-left origin, so the port converts once, in `Displays`. `yieldFrontmost` (`:581-591`) uses `Workspace::activate`. `GuideVoiceCommands` uses V `stt`. `ClickAdvanceObserver` uses `InputMonitor`.

`TalkSession` (`App/Talk/TalkSession.swift`):
- Lift: the whole state machine `keyDown` `:122` to `failClick` `:731`, plus `TalkSession+Ask.swift`.
- Behind a trait: `CGPreflightScreenCaptureAccess` (`:295`) via `PermissionProbe`; `PointerTraceRecorder` (`:70`) via `InputMonitor`; every `overlayState.*` write (18) becomes an `overlay` slice mutation; OSLog becomes `perry_platform::log::Log`. `Services` (`:35-60`) stays a struct of closures; tests inject fakes as Swift does.

`VoiceController` (`App/VoiceController.swift`):
- Lift: `startInputListeners` `:180`, `beginDictation` `:185`, `finishDictation` `:295`, `cancelInput` `:311`, `joinInputWork` `:329`, `bluetoothPrerollDelay` `:427`, `updatePushToTalkGesture` `:468`, `updateWakeWordEnabled` `:472`, `refreshWakeWordListener` `:490`.
- Behind a trait: `AVSpeechSynthesizerDelegate` (`:29`, `:174`) becomes V `tts::SystemVoice`; `NSWorkspace.frontmostApplication` (`:191-194`) becomes `Workspace::frontmost`; `NSPasteboard` becomes `Clipboard`; `PushToTalkController`, `AudioRouteMonitor`, `WakeWordListener`, `NeuralSpeechPlayer` become E `shortcuts::push_to_talk`, P `audio::RouteMonitor`, E `voice::wake_word`, V `tts::player`.

`HomeController` (`App/Home/HomeController.swift`):
- Lift: all of it. The only UI call is `NotchPresentation.shared.showsInteraction = false` (`:163`), which becomes a `notch` slice write.
- Fix while porting: `presentRun` clears `pendingQuestions` (`:553`) before `stoppingThreads` (deferred at `:549`, after the `await` at `:554`). Section 4 explains.

`AppController` and `AppSubsystems` (`App/AppController.swift`, `App/AppSubsystems.swift`): the composition root. Port `toggleSession` `:275`, `wake` `:286`, `dismiss` `:305-330`, `clearSessionSurfaces` `:336`, `showWhatsNew` `:348`, `runOnboarding` `:353`, `updateWakeShortcut` `:361` and the menu model `:245-274` to E `app`. The `NSApplicationDelegate` lifecycle (`:116-243`: activation policy, sleep and screen notifications, global click monitor) becomes A `composition` plus P `SessionMonitor` and P `Displays` events.

`AgentDesktopClient` (`App/AgentDesktopClient.swift`):
- Lift: command building and JSON parsing, target resolution `:115-147`, `health` `:95`, `shutdown`/`retire`/`reload` `:303-323`, pointer resolution `:673`, scrolling `:738`.
- Behind a trait: AX fallbacks go to P `Accessibility`. The `NSAppleScript` Finder rename (`:438-456`) becomes a file system rename (`docs/port/platform-services.md` section 10). CGEvent key names go through `hotkeys::keymap`. `foregroundOnlyBundleIDs` (`:30`) and the Stage Manager filter (`:32`, `:499`) go to the per-OS tables in 6.3.

---

## 4. Test map

### 4.1 Totals

`AppTests/` has 124 files: 120 test files with 1,133 tests (counted as `func test…(` inside an `XCTestCase` class) and 4 helpers (`FlakyCredentialBackend.swift`, `RealtimeVoiceFixtures.swift`, `TestSupport.swift`, `VoiceTestSupport.swift`). `Packages/PerryOverlay` adds 40. Total to port: 1,173.

| Crate | Tests |
|---|---|
| perry-engine | 760 |
| perry-drivers | 237 (41 of them live) |
| perry-voice | 89 |
| perry-overlay | 10 from AppTests plus 40 from PerryOverlay |
| perry-app (render and lint tests) | 37 |

37 tests are named `testRender…`. They draw SwiftUI views into PNGs with `ImageRenderer`. P0 correction: a render test needs a webview, and only perry-app links one, so `desktop/parity/app-tests.tsv` moves the 28 render tests that sat in perry-engine files to perry-app, each under the S package that owns its surface. The two native-drawn ones (`NotchEyesTests`, `NotchShapeTests`) stay in perry-overlay. The tsv, not this table, is the source of truth for crate and package; 4.4 says how each is tested.

### 4.2 Platform needs used below

`Fs` FileSystem; `Sec` SecretStore; `Perm` PermissionProbe; `Proc` ProcessLauncher; `Img` ImageCodec; `Loop` LoopbackListener; `Def` Defaults; `Clock` tokio paused clock; `Prov` a perry-brain fake `ModelProvider`; `Wkr` the `ScreenWorker` fake; `In` InputMonitor; `Ws` Workspace; `Cap` WindowCapture; `Ax` Accessibility; `AIn` AudioInput; `AOut` AudioOutput; `Stt` SpeechToText; `Tts` TextToSpeech; `Shell` RecordingShell; `Disp` Displays; `Http` loopback HTTP fixture server. Each has an in-memory version in `perry_platform::testing` or `perry-engine::testing`.

### 4.3 Per file

| Test file | Tests | Crate | WP | Needs | Note |
|---|---|---|---|---|---|
| AgentCoordinatorTests | 25 | engine | E3 | Prov, Wkr, Img, Fs | some cases read env vars; keep the same env names |
| AgentDesktopClientTests | 87 | drivers | E1 | Proc (fake `agent-desktop` bin), Ax, Img | `NSImage` use becomes `Img` |
| AgentDesktopCommandTests | 10 | drivers | E1 | Proc | |
| AgentDesktopLiveTests | 2 | drivers | E2 | real agent-desktop | `live_*`, ignored, run by `live/run.sh` |
| AnalyzerRecognitionTests | 2 | voice | E8 | Stt | Swift drives SpeechAnalyzer; Rust drives the STT adapter on a recorded WAV fixture |
| BackgroundTaskContextStoreTests | 6 | engine | E5 | Fs | |
| BackgroundTaskControlScopeTests | 6 | engine | E5 | Fs, Wkr | |
| BackgroundTaskCreationTests | 7 | engine | E5 | Fs, Prov | |
| BackgroundTaskLaunchGateTests | 5 | engine | E5 | | |
| BackgroundTaskLifecycleOrderingTests | 13 | engine | E5 | Fs, Prov, Wkr, Clock | 1 render |
| BackgroundTaskRecoveryNoticeTests | 4 | engine | E5 | | |
| BrainChoiceTests | 11 | engine | E12 | Def | |
| BrainControllerTests | 19 | engine | E12 | Def, Sec, Img, Proc | live cases env-gated as in Swift |
| BrowserLaneTests | 11 | engine | E3 | Loop (fake Chrome DevTools), Ws | Swift fake uses `NWListener`; Rust uses `Loop` |
| CloudVoiceTests | 8 | voice | E8 | Http, Sec | |
| CommandRouterTests | 1 | engine | P0 | | |
| CompleteErasureCoordinatorTests | 18 | engine | E15 | Fs, Sec, Def | |
| CompositeActionVerifierTests | 9 | engine | E4 | Fs, Wkr | |
| ConversationLearnerTests | 3 | engine | E12 | Prov | |
| CopyLintTests | 1 | app | E15 | Fs | scans `desktop/ui` and engine copy strings for the retired terms in `AppTests/CopyLintTests.swift:13-16` |
| CuaCapabilityManifestTests | 4 | drivers | E2 | Fs | |
| CuaDriverClientTests | 49 | drivers | E2 | Proc (fake cua-driver MCP), Img | |
| CustomConnectorsSignInTests | 8 | engine | E13 | Sec, Http, Loop | |
| CustomConnectorsTests | 12 | engine | E13 | Sec, Proc | |
| DemonstrationRecorderTests | 10 | engine | E6 | In | Swift posts `NSEvent`s; Rust feeds `KeyEvent` and `PointerEvent` values |
| DiagnosticsReporterTests | 2 | engine | E15 | Fs | |
| DictationControllerTests | 12 | engine | E8 | Stt, AIn | |
| DictationRoughEdgeTests | 1 | engine | E8 | Stt | |
| DrawToolsTests | 2 | engine | E3 | Disp | `NSScreen` becomes `Disp` |
| DriverTortureLiveTests | 34 | drivers | E2 | real drivers | live, ignored |
| ExecutionFinalizerTests | 9 | engine | E4 | Fs | |
| FirstGoalTests | 7 | engine | E11 | Def | 1 render |
| ForegroundPlanningTests | 42 | engine | E4 | Prov, Wkr, Fs, Clock, Shell | 1 render |
| GoogleMicrosoftSignInTests | 11 | engine | E13 | Http, Sec | |
| GrantMonitorTests | 4 | engine | E11 | Perm | |
| HomeFollowUpQueueTests | 21 | engine | E10 | Fs | |
| HomeHoverIntentTests | 12 | engine | E10 | Clock | |
| HomePerryRowTests | 3 | engine | E10 | | |
| HomeRecoveryTests | 27 | engine | E10 | Fs, Prov | 3 render; 1 fails on the Mac (4.5) |
| HomeRoughEdgeTests | 6 | engine | E10 | Fs | 1 render |
| HybridDriverLiveTests | 5 | drivers | E2 | real drivers | live, ignored |
| IconRenderTests | 2 | app | S3 | Ws | 1 render; the other checks the brand table per OS |
| InkAccentSamplerTests | 2 | engine | E7 | Img | |
| IntegrationOperationStateTests | 3 | engine | E13 | | |
| InteractivePanelTests | 8 | engine | E15 | Shell | 1 render; `testNotchCanActivateForKeyboardInput` checks a window flag: in the port it asserts `Shell::show_notch(activate: true)` and a `live_` twin in perry-app checks the Win32 or X11 focus state |
| InterviewModelTests | 22 | engine | E11 | Prov, Clock | 1 render |
| LocalBenchmarkTests | 7 | engine | E12 | Http | |
| LocalEngineTests | 7 | engine | E12 | Proc, Loop | |
| MachineProfileTests | 3 | engine | E12 | MachineProbe | |
| MicCaptureTests | 2 | voice | E8 | AIn | |
| ModelDownloaderTests | 7 | engine | E12 | Http, Fs | |
| ModifierHoldMonitorTests | 18 | engine | E14 | In, Clock | Swift posts `CGEvent` flags; Rust feeds `KeyEvent` with macOS key codes and modifier bits (the `SymbolicHotkey` convention in `desktop/AGENTS.md`) |
| NotchAskTests | 8 | engine | P0 | | |
| NotchDialogTests | 6 | engine | P0 | | 1 render, moved to perry-app S2 |
| NotchEyesTests | 3 | overlay | O1 | Clock | 1 render |
| NotchLayoutTests | 4 | overlay | O1 | Disp | |
| NotchListeningPresentationTests | 1 | engine | E15 | Shell | P0 correction: drives `AppController.presentConversationVoice` and the session panel, which E15 ports |
| NotchPresentationTests | 6 | engine | P0 | | |
| NotchShapeTests | 3 | overlay | O1 | | 1 render |
| NotchStatusControllerTests | 2 | engine | E15 | Disp | |
| NotchSurfaceRenderTests | 20 | engine | S2 | Disp | 13 render; 7 test layout and answer formatting in engine and overlay |
| OAuthSignInTests | 21 | engine | E13 | AuthSession fake, Loop, Sec | |
| OnboardingDirectorTests | 15 | engine | E11 | Def, Perm | 1 render; 1 fails on the Mac (4.5) |
| PaperOnboardingTests | 4 | engine | E11 | | 3 render |
| PerformanceSampleLogTests | 4 | engine | E15 | Fs | |
| PermissionGuideCoordinatorTests | 7 | engine | E11 | Perm, Shell | |
| PermissionHelperRenderTests | 1 | app | S5 | | render |
| PerryPreferencesTests | 1 | engine | P0 | Def | |
| PhaseNineControllerTests | 10 | engine | E10 | Clock, SessionMonitor | scheduler and suggestions |
| PointerTraceRecorderTests | 4 | engine | E7 | In, Ws | |
| PrivacyPaneTests | 3 | engine | E11 | | per-OS URI table |
| ProviderSetupStateTests | 6 | engine | E12 | | |
| RealtimeCancelRoughEdgeTests | 1 | voice | E9 | | |
| RealtimeProviderTests | 8 | voice | E9 | | |
| RealtimeTalkVoiceTests | 6 | voice | E9 | AIn, AOut | |
| RealtimeVoiceSectionRenderTests | 1 | app | S4 | | render |
| RealtimeVoiceSessionTests | 57 | voice | E9 | Loop (WebSocket fixture), AIn, AOut | uses `RealtimeVoiceFixtures.swift` |
| RecommendedVoicesTests | 3 | voice | E8 | Tts | voice list per OS |
| RemoteIntegrationClientTests | 11 | engine | E13 | Http | |
| RemoteIntegrationPolicyTests | 8 | engine | E13 | | |
| RoutineOfferTests | 6 | engine | E6 | Def | |
| RoutineRecordingStartTests | 3 | engine | E6 | In | |
| RoutineReviewStateTests | 2 | engine | E6 | | |
| RoutineRunCopyTests | 6 | engine | E6 | | |
| RuntimeExecutableVerifierTests | 6 | drivers | E2 | CodeIdentity | macOS code signatures become Authenticode on Windows and pinned SHA-256 on Linux |
| RuntimeInventoryTests | 11 | engine | E12 | Fs | |
| ScreenCropTests | 3 | engine | E3 | Img | |
| ScreenWorkerProcessTests | 27 | drivers | E1 | Proc | |
| ScreenWorkerServiceTests | 13 | drivers | E1 | Proc | |
| SensitiveInputMaskTests | 4 | engine | E4 | | |
| SessionControllerTests | 31 | engine | P0 | | |
| SessionExitAuditTests | 1 | engine | P0 | | |
| SettingsControlsTests | 4 | engine | E14 | Def | |
| SettingsPageTests | 4 | engine | E14 | | |
| SettingsPagesRenderTests | 4 | app | S4 | | render |
| SettingsRoughEdgeTests | 7 | engine | E14 | Def, Sec | |
| SettingsWindowTrackerTests | 3 | engine | E11 | Ws, Disp | |
| ShortcutCheckTests | 3 | engine | E14 | In | 1 render |
| ShortcutRecorderTests | 10 | engine | E14 | In | 1 render |
| ShortcutRolesTests | 21 | engine | E14 | SystemHotkeys | |
| SoundCueTests | 4 | engine | E15 | Shell, FocusMode | |
| SpeechLanguageDetectorTests | 2 | voice | E8 | | |
| StatusMenuTests | 3 | engine | E15 | | |
| SystemCalendarTests | 7 | engine | E13 | Calendar | |
| TalkClickToTalkTests | 15 | engine | E7 | Stt, Tts, In, Clock | |
| TalkCompletionTests | 10 | engine | E7 | Stt, Tts, Prov | |
| TalkContextStoreTests | 9 | engine | E7 | | |
| TalkObservedElementsTests | 1 | engine | E7 | Ax | |
| TalkSessionAskTests | 13 | engine | E7 | Stt, Tts, Prov | |
| TalkSessionStateTests | 3 | engine | E7 | | |
| TaskRunRoughEdgeTests | 12 | engine | E4 | Prov, Wkr, Tts | |
| ToolApprovalHeadlineTests | 1 | engine | E3 | | |
| UIStepsSafetyTests | 2 | engine | E3 | Wkr | |
| UpdateNoticeControllerTests | 3 | engine | E15 | Updater | |
| VoiceInputLifecycleTests | 15 | engine | E8 | Stt, AIn, In | |
| VoiceReadinessTests | 12 | engine | E8 | Stt, Tts, Perm | |
| VoiceRoughEdgeTests | 11 | engine | E8 | Stt, Tts | |
| VoiceSettingsPersistenceTests | 2 | engine | E8 | Def | |
| WakeWordRetryTests | 4 | engine | E8 | Kws, Clock | |
| WorkerFinalizationTests | 1 | engine | E4 | Wkr | |
| PerryOverlay (8 files) | 40 | overlay | O1 | Clock | `InkRenderTests` render ink to images; in Rust they render display lists to a software raster (`tiny-skia`, needs approval) and compare |

Counts per package: P0 55, E1 137, E2 100, E3 44, E4 77, E5 41, E6 27, E7 57, E8 74, E9 72, E10 79, E11 65, E12 74, E13 81, E14 67, E15 45, O1 50, S2 20, S3 2, S4 5, S5 1. Sum 1,173.

### 4.4 Tests that touch SwiftUI or AppKit directly

- Render tests (37). They write PNGs and assert little beyond "it rendered". In the port each keeps its name as a Rust test in the crate shown. It loads `perry-contract::fixtures` state into the real `desktop/ui` page in a headless webview (WebView2 on Windows, WebKitGTK in WSL), captures PNGs to `build/evidence/ui/<surface>/`, and fails on a blank or wrong-size capture. A person or agent then compares the captures against `docs/port/ui-reference/` by looking, as `AGENTS.md` requires for visual output. Native-drawn ones (`NotchEyesTests`, `NotchShapeTests`, PerryOverlay `InkRenderTests`) rasterize display lists in software and compare against approved PNGs with a small tolerance.
- Event injection (`ModifierHoldMonitorTests`, `ShortcutRolesTests`, `TalkClickToTalkTests`, `VoiceInputLifecycleTests`, `DemonstrationRecorderTests`, `RoutineRecordingStartTests`, `ShortcutCheckTests`, `ShortcutRecorderTests`). The Swift tests build `NSEvent` or `CGEvent` values. The logic under test is a state machine, so the Rust tests feed `perry_platform::input::KeyEvent` and `PointerEvent` values with the same key codes and timings. The real hooks get their own `live_*` tests in perry-platform (WP P1).
- Window behavior (`InteractivePanelTests`, `NotchStatusControllerTests`, `PermissionGuideCoordinatorTests`, `SettingsWindowTrackerTests`, `PointerTraceRecorderTests`). The engine part asserts `RecordingShell` calls and `Disp`/`Ws` reads. Window flags get `live_*` twins in perry-app run on the PC through a scheduled task in the logged-in session (the method in `docs/port/spike/shell/report.md`, Method).
- Image types (`NSImage`, `NSBitmapImageRep` in `AgentDesktopClientTests`, `ScreenCropTests`, `ScreenWorkerProcessTests`, `DrawToolsTests`). These become `ImageCodec` and raw RGBA buffers.
- Speech (`AnalyzerRecognitionTests`, `SpeechLanguageDetectorTests`, `RecommendedVoicesTests`). The Swift tests call Apple engines. The Rust tests run the real adapter on a fixture WAV where an engine exists, and the trait fake otherwise. Recognition quality is not a unit-test property; WP P3 measures it separately.

### 4.5 The two tests that fail on the Mac

`HomeRecoveryTests.testStopBeforeProviderDispatchPreservesDraftAndPreventsRun` fails at `AppTests/HomeRecoveryTests.swift:443`, `XCTAssertTrue(home.homeModel.stoppingThreads.isEmpty)`.

- Path: `send` calls `onSend` because the thread is idle (`App/Home/HomeModel.swift:186-188`). `submitHomeInput` sets `pendingQuestions` (`App/Home/HomeController.swift:369-372`). `onStop` inserts into `stoppingThreads` (`:245-249`). `presentRun` sees the stop and takes the early exit: it clears `pendingQuestions` (`:553`), then awaits `refreshThreads()` (`:554`). `stoppingThreads` is cleared only by the `defer` at `:549`, after that await returns. The test polls until `pendingQuestions` is empty (`AppTests/HomeRecoveryTests.swift:440`, `AppTests/TestSupport.swift:42-48`), so it lands inside the await and sees a thread that is idle and still "stopping".
- Verdict: the Swift is wrong. For the length of a store read the UI shows a thread that is not busy but still marked stopping, and `pendingQuestions`' `didSet` (`App/Home/HomeModel.swift:85-87`) runs `sendQueuedFollowUps` in that state. The test states the intended contract: once the pending question is gone, the stop has settled.
- Port: in the early exit, clear `stopping_threads`, `pending_questions` and record the error in one main-actor step before the first `.await`. The Rust test is ported unchanged and passes.

`OnboardingDirectorTests.testSkippingTheInterviewBeatStopsAnImportInProgress` fails at `AppTests/OnboardingDirectorTests.swift:309`, `XCTAssertEqual(model.step, .summary)`.

- Path: the first question is the intro (`App/Onboarding/InterviewModel.swift:82-84`). `answer(nil)` calls `introduce(nil)` (`:219`), which calls `finishQuestions()` with no answer (`:255`). Nothing was learned, so `facts` stays empty. `canImport` is true (`:99`), so the step becomes `.importOffer` (`:320`), then `.importConsent` (`:111`), then `.importing` (`:117`). `director.skip()` calls `interview?.cancelImport()` (`App/Onboarding/OnboardingDirector.swift:68`), which cancels the task and calls `summarize()` (`App/Onboarding/InterviewModel.swift:131-138`). `summarize` goes to `.done` when nothing is known (`:323-330`). The test expects `.summary`.
- Verdict: the test is wrong. The rule that an interview which learned nothing ends without an empty summary predates the test (`git blame`: `summarize` from `ea280142` on 2026-10-30; the test and the `summarize()` call in `cancelImport` from `5c6b4860` on 2026-11-01). An empty summary would read "Here's what I have. Did I get that right?" with no lines (`:154-160`). The test's named promise holds in Swift: the import task is cancelled.
- Port: keep the Swift behavior. Port the test under its name with the assertion `step == Done`, and add an assertion that the import future observed cancellation, which is stronger than the Swift test. Record the change in `progress.md` and in perry-engine's `DIVERGENCES`, and ask the owner to confirm (section 8, decision 9).

---

## 5. Pause and Stop

### 5.1 What the model promises

`verification/agent-run-controls/AgentRunControls.tla` checks three invariants (`AgentRunControls.cfg:3-5`):

- `PauseReachesLoop` (`AgentRunControls.tla:152-153`): once the strip shows Paused and no message is in flight, the loop is paused.
- `ReportCountsEveryAction` (`:155-156`): every tool that ran is in the step evidence at report time.
- `StopIsHonest` (`:158-159`): an accepted Stop is reported as stopped, never completed.

The model covers the agent path only. Its skill lists what it leaves out: the routine path, approval cards, take over and steer, background tasks (`.claude/skills/verify-agent-run-controls/SKILL.md:66-72`). It also assumes pause and resume messages arrive in order, which Swift does not promise for unstructured tasks (`:70`).

### 5.2 The routine path today

From the code:

1. The run becomes visible before it can be controlled. `runRoutine` calls `presentRunStart` at `App/ForegroundTaskController+Routine.swift:79` (lifecycle `.starting`, strip says "You have 5 seconds to stop", `App/AgentActivityStripState.swift:116`), then awaits workspace, journal and validation work, and sets `activeRun` only at `:112`. `pause()` and `cancel()` return early while `activeRun` is nil (`App/ForegroundTaskController.swift:432`, `:489`).
2. A Stop in that window through `dismiss` is accepted but never delivered. `AppController.dismiss` calls `requestDismissal`, which sets `stopRequested` and lifecycle `.stopping` (`App/SessionController.swift:653-680`), then `cancelActiveSupervisor`, which does nothing while `activeRun` is nil (`App/AppController.swift:305-315`, `App/ForegroundTaskController.swift:495-497`). The supervisor is then created and runs (`ForegroundTaskController+Routine.swift:112-118`). Its `.started` event tries `.stopping → .running`, which `canTransition` refuses (`App/SessionController.swift:694-710`), so the UI stays "stopping" while actions run. Each `.actionStarted` calls `recordExecutionStep` without `finished`, which requires `.running` (`:494-498`), so no step is recorded. `commitFinalization` forces "stopped" because `stopRequested` is set (`App/SessionController.swift:604`). The report says stopped with no steps, after the routine ran. That breaks the meaning of `StopIsHonest` (the stop was never delivered) and `ReportCountsEveryAction`.
3. Pause and Stop after `activeRun` is set go through `SupervisorRunHandle`, which wraps each call in a new unstructured `Task` (`App/RunHandle.swift:42-45`). Two quick presses can reach the supervisor actor in either order. The strip can say Paused while the supervisor runs, which is the `PauseReachesLoop` failure.
4. The strip goes to Paused at once (`App/ForegroundTaskController.swift:432`), but the supervisor may start one more action before its `pause()` runs. That action's `.actionStarted` arrives while the lifecycle is `.paused`, and `recordExecutionStep` refuses it (`App/ForegroundTaskController+Routine.swift:243`, `App/SessionController.swift:494-498`). Typed actions have no "finished" record to catch it, unlike the agent path's fix (`SKILL.md:78`).

Points 2 to 4 are read from the code, not reproduced. WP E4 must reproduce each as a failing Rust test against a faithful port first, then fix it.

### 5.3 The Rust design

One run-control object serves both paths.

- `RunControl` (in `perry-engine::tasks::run_control`) is created on the main actor inside `presentRunStart`, in the same step that makes the run visible. It holds `pause_intent: bool`, `stop_intent: bool`, and `Option<Target>`, where `Target` is either the `AgentLoop` or the `DoSupervisor`.
- `pause`, `resume` and `stop` are synchronous main-actor methods. Each changes the session phase and `RunControl` in one step with no `.await`, then, if the target exists, calls its synchronous control. `AgentLoop::pause`, `resume` and `interrupt` are already synchronous (`desktop/crates/perry-brain/src/tools/agent_loop.rs:137-158`). `DoSupervisor::pause`, `resume` and `cancel` are `async` only because they emit an event after a synchronous state flip (`desktop/crates/perry-runtimes/src/do_supervisor.rs:249-301`). WP E4 adds `DoSupervisor::control(&self, Control) -> Option<DoEvent>`, which does the flip and returns the event to emit; the async methods stay as wrappers, so perry-runtimes' 101 parity tests are untouched.
- Attaching the target is one main-actor step: create the loop or supervisor with `paused = pause_intent` and `cancelled = stop_intent`, then store it. No `.await` between reading the intents and storing. This generalizes the Mac's `pausedThreads` fix (`SKILL.md:76`) and closes 5.2 point 1 and 2: a Stop before attach creates the target cancelled, and its run returns blocked before any action (`DoSupervisor.swift:185-187` in Swift has the same early check).
- Admission and evidence: the supervisor admits each typed action under the same lock as its cancel and pause checks and emits `ActionStarted` from inside that admission, as `AgentLoop` does for tools ("A Stop is never lost or late", `agent_loop.rs:84-86`). The engine records a step for every admitted action in any phase before finalization. The Rust `SessionController::record_execution_step` keeps Swift's rule for unadmitted events and accepts admitted ones in `paused`, `stopping` and `verifying`, the same rule `finished: true` uses today (`App/SessionController.swift:494-498`). This closes point 4.
- Finalization starts only after the run's event stream is closed and drained (the model's `BeginFinalization` guard `events = <<>>`, `AgentRunControls.tla:111-116`).
- Event order: the run's events reach the main actor through one unbounded `mpsc` channel per run. One sender, so order holds.

### 5.4 How it is checked

1. A port model: `desktop/verification/run-controls/RunControls.tla`, new, leaving the Mac model untouched. It has a constant `Path \in {"agent", "routine"}`. Differences from the Mac model: no mailbox (controls are synchronous); a `Starting` phase that is visible and accepts Pause and Stop before the target exists; `AttachTarget` reads both intents atomically; the routine path's `ActionAdmitted` replaces `LoopStartsTool`. Invariants: the three above, plus `StopReachesRun` (after an accepted Stop, no action is admitted) and `NoAdmissionWhilePaused` (while `pause_intent` holds and the target is attached, no action is admitted). A `check.sh` beside it, a copy of `verification/agent-run-controls/check.sh` with the same pinned TLA+ 1.7.4 jar. It runs in `pc-run.sh` under WSL (needs `openjdk-17-jre-headless` there).
2. The model must fail when the design is broken. WP E4 shows, in scratch copies: attach reading intents across an `.await`, Stop delivered by a spawned task, and evidence recorded only in `.running`. Each must make the check print `CHANGED`.
3. A coverage table maps each model action to a Rust function, as the Mac skill does (`SKILL.md`, Coverage).
4. Concurrency tests in `perry-engine/tests/run_control_tests.rs`, named for what they prove:
   - `test_stop_during_routine_setup_runs_no_action` (5.2 point 2; must fail on a faithful port of the Swift).
   - `test_pause_during_routine_setup_creates_supervisor_paused`.
   - `test_rapid_pause_resume_ends_in_the_last_pressed_state` (5.2 point 3), on both paths, with the target on another OS thread.
   - `test_action_admitted_after_pause_is_reported` (5.2 point 4).
   - The agent-path twins of the Mac's `AgentLoopTests.testLoopCreatedPausedRunsNoToolUntilResumed` and `SessionControllerTests.testLateStepsCannotRevivePausedOrStoppingExecution`.
   - A proptest that generates sequences of Pause, Resume, Stop and tool or action completions with random delays (tokio paused clock) on both paths and asserts the five invariants on the final report.
5. The Swift-named tests that cover this (`ForegroundPlanningTests`, `TaskRunRoughEdgeTests`, `SessionControllerTests`) are ported unchanged. Where the Rust result differs because Swift had the bug, the test name stays, the difference goes to `DIVERGENCES`, and a new test pins the fixed behavior.

---

## 6. Platform traits

### 6.1 Already in perry-platform

`FileSystem`, `SecretStore`, `PermissionProbe`, `SystemHotkeys` (conflict detection only), `ProcessLauncher`, `AnchoredFileSystem`, `ImageCodec`, `LoopbackListener`, `Log`, `process`, `private_file`, `Defaults`, and three with only a fallback: `PersonNameDetector`, `TextEmbedder`, `OnDeviceModel` (`desktop/AGENTS.md`, Crates).

### 6.2 New traits

Each gets a testing double in `perry_platform::testing::<module>` (one file per trait, so parallel packages do not edit the same file). WP P0 writes every trait signature and every double; P1 to P5 write the real implementations.

| Trait | Methods | Replaces (Swift call sites) | Windows | Linux |
|---|---|---|---|---|
| `InputMonitor` | `subscribe(KeyEvents \| PointerEvents) -> Stream`, `pointer_location()`, `capture_keys(bool)` for the shortcut recorder | `App/Shortcuts/KeyEventSource.swift:66-145`, `App/SpatialInputMonitor.swift:42-99`, `App/Notch/NotchPresence.swift:61-76`, `App/ClickAdvanceObserver.swift`, `App/DemonstrationRecorder.swift:58-69`, `PerryOverlay/CompanionFollower.swift:62-81`, `App/Talk/PointerTraceRecorder.swift:99` | `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on one thread with a message loop (spike `hook.rs`); filter AltGr (LCtrl+RAlt) | X11: XInput2 raw events on the root. Wayland: none for pointer; keys only through `GlobalShortcuts` (below) |
| `GlobalHotkeys` | `register(id, Chord)`, `unregister(id)`, events `Activated`, `Deactivated` | `App/HotkeyController.swift:107` (Carbon `RegisterEventHotKey`) | `RegisterHotKey` | X11 `XGrabKey`; Wayland `org.freedesktop.portal.GlobalShortcuts` v2 (Deactivated gives key-up) |
| `Displays` | `list() -> [Display{id, frame, visible_frame, scale, has_notch: false}]`, `screen_at(point)`, change events | `App/Notch/NotchGeometry.swift:9-57`, `App/Notch/NotchLayout.swift:21-31`, `App/AppController.swift:116-243` (screen notifications), `App/Tools/DrawTools.swift` | `EnumDisplayMonitors`, per-monitor DPI v2, `WM_DISPLAYCHANGE` | X11 RandR; Wayland `wl_output` plus `wp_fractional_scale_v1` |
| `OverlaySurface` | `create(display)`, `submit(DisplayList)`, `set_visible`, `exclude_from_capture` | `PerryOverlay/OverlayHost.swift:25-44`, `App/Notch/NotchEyes.swift` panel, `App/Notch/NotchPresence.swift:239-252`, `PerryTypes.swift:206-212` | Layered `WS_EX_TRANSPARENT \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST` popup, DirectComposition visuals, Direct2D; `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` | X11 override-redirect ARGB plus empty XShape input; KDE and wlroots `zwlr_layer_shell_v1`; GNOME per decision 4 |
| `Workspace` | `frontmost() -> AppRef`, `running_apps()`, `windows() -> [Window{app, title, frame, z}]`, `window_at(point)`, `activate(AppRef)` | `App/EnvironmentProbe.swift:163`, `:208`, `:235`; `App/IntentCardPresenter.swift:26-36`; `App/GuideSessionCoordinator.swift:581-591`; `App/VoiceController.swift:191-194`; `App/Tools/AppTools.swift:48`; `App/Tools/UITools.swift:380`; `App/Browser/ChromeDevTools.swift:67-83`; `App/Permissions/SettingsWindowTracker.swift:71-91` | `EnumWindows`, `GetForegroundWindow`, `QueryFullProcessImageName`, AppUserModelID; `SetForegroundWindow` with the foreground lock rules | X11 `_NET_CLIENT_LIST_STACKING`, `_NET_ACTIVE_WINDOW`; Wayland: AT-SPI app list, no z-order (gap) |
| `WindowCapture` | `capture(window) -> Image`, `can_capture()` | `App/Talk/LocalTalkObserver.swift:240-252`, `App/Tools/ForegroundWorkerLease.swift:65-66`, `App/Talk/TalkObservationCapture.swift:29` | Windows.Graphics.Capture, borderless | X11 XComposite; Wayland portal ScreenCast with restore token, cropped |
| `Accessibility` | `focused_element()`, `focused_value()`, `set_focused_value()`, `focused_document_path()`, `app_menu()`, `app_change_events()` | `App/AXQuery.swift`, `App/AXAppChangeMonitor.swift:92`, `App/MenuBarReader.swift`, `App/Tools/DocumentTools.swift:72-76`, `App/Voice/DictationInsertion.swift:181`, `App/Talk/LocalTalkObserver.swift:39-86`, AX fallbacks in `App/AgentDesktopClient.swift` | UI Automation | AT-SPI over D-Bus (`atspi` crate) |
| `TextInsertion` | `insert(text, target)` | `App/Voice/DictationInsertion.swift` | UIA `ValuePattern`, else clipboard plus `SendInput` Ctrl+V | AT-SPI `EditableText`, else XTest; Wayland portal `RemoteDesktop` or clipboard |
| `Clipboard` | `get_text`, `set_text` | `App/VoiceController.swift` (muted replies), `App/Voice/DictationInsertion.swift`, `App/Settings/VoiceKeyCapture.swift` | Win32 clipboard | X11 selections; Wayland `wl_data_device` |
| `AudioInput` | `devices()`, `default_device()`, `start(device, format) -> Stream<Frames>`, route and mute events | `App/Voice/MicCapture.swift:6-12`, `App/Voice/MicrophoneDevices.swift`, `App/Voice/MicrophoneLevelMeter.swift:2`, `App/AudioRouteMonitor.swift`, `App/Realtime/RealtimeVoiceAudioIngress.swift`, `App/DictationController.swift:193` | WASAPI through `cpal` | PipeWire or PulseAudio through `cpal` (ALSA backend) |
| `AudioOutput` | `play(pcm, rate) -> Handle`, `stop`, `play_cue(file)` | `App/Voice/NeuralSpeech.swift`, `App/SoundPlayer.swift:26-35`, `App/Realtime/RealtimeVoicePipeline.swift` | WASAPI through `cpal` | same |
| `SpeechToText` | `stream(audio, language) -> Stream<Partial \| Final{words with times}>`, `supports_on_device()` | `App/Voice/RecognitionSession.swift:150-196`, `App/DictationController.swift:375-402`, `App/GuideVoiceCommands.swift`, `App/Onboarding/InterviewListener.swift`, `App/Talk/TalkSpeech.swift` | sherpa-onnx streaming (Zipformer or Parakeet) in the `perry-speech` helper, loaded on chord press, unloaded when idle | same |
| `KeywordSpotter` | `listen(phrase) -> Stream<Hit>` | `App/WakeWordListener.swift:132` | sherpa-onnx keyword spotting | same |
| `TextToSpeech` | `voices()`, `speak(text, voice, rate) -> Stream<Pcm>` | `App/VoiceController.swift:29`, `:174`, `App/Voice/SpeechOutput.swift`, `App/Voice/KokoroVoice.swift:60-215`, `Helpers/perry-voice/main.swift` | Kokoro ONNX in the `perry-voice-helper` bin (idle exit as on the Mac); system voices through `Windows.Media.SpeechSynthesis` | Kokoro ONNX; speech-dispatcher as fallback |
| `LanguageDetector` | `detect(text) -> Option<Lang>` | `App/SpeechLanguageDetector.swift` | `whatlang` | same |
| `Notifier` | `post(Notification{title, body, actions})`, action events | `App/SystemNotifier.swift:29-106` | `AppNotificationManager` with an AppUserModelID | `org.freedesktop.Notifications` over zbus |
| `LoginItem` | `enabled()`, `set(bool)` | `App/LoginItem.swift:4-11` | `HKCU\...\Run` | `~/.config/autostart/*.desktop` |
| `Updater` | `check()`, `download()`, `apply_on_restart()`, status events | `App/UpdateNoticeController.swift:35`, `:74-80` | Velopack | Velopack AppImage; none for deb and rpm |
| `AuthSession` | `authorize(url, callback: Loopback \| Scheme) -> CallbackUrl` | `App/OAuthSignIn.swift:68-114` | System browser plus loopback (RFC 8252) | same |
| `UrlOpener` | `open(url)`, `open_settings(SettingsTarget)` | `App/Brain/BrainController.swift:105`, `App/Permissions/PrivacyPane.swift:18-19`, `App/FailureNotice.swift:52-62` | `ShellExecuteW`; `ms-settings:` URIs | portal `OpenURI`; `gnome-control-center` or `systemsettings` panels |
| `DeepLinks` | `register(scheme)`, incoming URL events | `App/Info.plist:21-29` | `HKCU\Software\Classes\dev.perry.perry` | `x-scheme-handler` in the `.desktop` file |
| `SingleInstance` | `acquire() -> Primary \| Forwarded` | none (LaunchServices does it on the Mac) | named mutex plus named pipe | D-Bus well-known name |
| `SessionMonitor` | `is_locked()`, `is_online()`, sleep, wake, lock, unlock events | `App/PerrySchedulerController.swift:16`, `:66`; `App/Notch/NotchEyes.swift:70-71`; `App/AppController.swift:116-243` | `WTSRegisterSessionNotification`, `WM_POWERBROADCAST`, Network List Manager | logind and NetworkManager over zbus |
| `FocusMode` | `is_quiet()` | `App/SoundPlayer.swift:65-75` (`INFocusStatusCenter`) | `SHQueryUserNotificationState` | GNOME `show-banners` setting; KDE notification inhibition |
| `MachineProbe` | `gpu_memory()`, `on_battery()`, `total_memory()` | `App/Brain/MachineProfile.swift:14`, `:41-42` | DXGI adapter memory, `GetSystemPowerStatus` | `/sys/class/power_supply`, Vulkan or DRM memory |
| `CodeIdentity` | `identity(path) -> Identity`, `verify(path, expected)` | `App/RuntimeExecutableVerifier.swift`, `App/CuaDriverConfiguration.swift:104-111`, `App/ScreenDriverModels.swift:5-52` | Authenticode (`WinVerifyTrust`) plus SHA-256 pin | SHA-256 pin from the runtime lock files |
| `LocalSocket` | `listen(name) -> Stream<Conn>` | `App/Tools/PerryMCPSocket.swift:34-101` | named pipe `\\.\pipe\perry-mcp` (the client side exists in `perry-mcp`) | Unix socket |
| `Calendar` | `events(range) -> Result<Vec<Event>, NotAvailable>` | `App/SystemCalendar.swift:33-60` | `NotAvailable` (decision 7) | Evolution Data Server over D-Bus on GNOME; `NotAvailable` elsewhere |
| `PdfText` | `text(path) -> String` | `App/Tools/DocumentTools.swift:76-80` | pdfium, bundled (BSD-3) | same |
| `PersonNameDetector` (exists) | | `Packages/PerryBrain/Sources/PerryBrain/Privacy/PersonalDetails.swift` | ONNX token-classification model on the shared ONNX Runtime (unverified quality) | same |
| `TextEmbedder` (exists) | | `Packages/PerryGuide/Sources/PerryGuide/MemoryStore.swift:158` | ONNX sentence embedding model | same |
| `OnDeviceModel` (exists) | | `Packages/PerryBrain/Sources/PerryBrain/Providers/AppleFoundationModelProvider.swift` | bundled `llama-server` with a small model behind the hardware gate (`docs/port/platform-services.md` section 9) | same |

The screen driver itself is not a platform trait. It is an external process. perry-drivers keeps both clients, as the research recommends (`docs/port/platform-services.md` section 1, Recommendation), behind `perry_drivers::ScreenWorker`.

### 6.3 Tables keyed by macOS bundle IDs or app names

Each becomes an `AppIdentity { macos, windows, linux }` table, like `perry_guide::app_identity` (`desktop/crates/perry-guide/src/app_identity.rs:30-71`). Windows entries are executable names or AppUserModelIDs, matched without case. Linux entries are desktop file IDs, with `WM_CLASS` as a fallback. Entries marked "verify" must be checked on a real install before release.

| Table | Swift source | Windows and Linux entries needed |
|---|---|---|
| Blocked windows (safety, release blocker) | `Packages/PerryCore/Sources/PerryCore/TrustGuard.swift:81-89`, used at `App/CuaCapabilityManifest.swift:16`; Rust `desktop/crates/perry-core/src/trust_guard.rs:131` (macOS IDs only) | Windows: `1Password.exe`, `Bitwarden.exe`, `KeePass.exe`, `KeePassXC.exe`, `Dashlane.exe`, `Keeper Password Manager.exe` (verify), the Credential Manager control panel window (verify how it appears), `lastpass` (verify; it is mostly a browser extension). Linux: `org.gnome.seahorse.Application.desktop`, `org.keepassxc.KeePassXC.desktop`, `bitwarden.desktop`, `1password.desktop`, `org.kde.kwalletmanager5.desktop` and `org.kde.kwalletmanager.desktop`. Merge with `PROTECTED_APPS` (`app_identity.rs:61-69`) so there is one list |
| Blocked app display names | `App/Settings/PrivacySettingsPage.swift:136-144` | same IDs as above, with names |
| Foreground-only apps | `App/CuaDriverClient.swift:111`, `App/AgentDesktopClient.swift:30` (`com.apple.finder`) | Windows: `explorer.exe` (verify that background input fails there); Linux: `org.gnome.Nautilus.desktop`, `org.kde.dolphin.desktop` (verify) |
| Shell windows to ignore | `App/AgentDesktopClient.swift:32`, `:499` (Stage Manager overlay) | Windows: class names `Progman`, `WorkerW`, `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`; Linux: `gnome-shell`, `plasmashell` windows |
| Chromium browsers and profiles | `App/Browser/ChromeDevTools.swift:43-58` | Windows: `chrome.exe` with `%LOCALAPPDATA%\Google\Chrome\User Data` (plus Beta, Dev, SxS for Canary), `msedge.exe` with `%LOCALAPPDATA%\Microsoft\Edge\User Data` (plus Beta, Dev, SxS), `brave.exe` with `%LOCALAPPDATA%\BraveSoftware\Brave-Browser\User Data`, `vivaldi.exe` with `%LOCALAPPDATA%\Vivaldi\User Data`. Linux: `google-chrome.desktop` with `~/.config/google-chrome`, `google-chrome-beta`, `google-chrome-unstable`, `chromium.desktop` with `~/.config/chromium`, `microsoft-edge.desktop` with `~/.config/microsoft-edge`, `brave-browser.desktop` with `~/.config/BraveSoftware/Brave-Browser`, `vivaldi-stable.desktop` with `~/.config/vivaldi` (all verify) |
| Brand icons for installed apps | `App/IconViews.swift:188-197` | Slack `slack.exe` / `slack.desktop`; Linear `Linear.exe` / none; GitHub Desktop `GitHubDesktop.exe` / none; Google Drive `GoogleDriveFS.exe` / none; Outlook `OUTLOOK.EXE` or new Outlook AUMID / none; ChatGPT and Claude desktop apps (verify names); Apple Calendar has no entry |
| Skill apps | `desktop/crates/perry-guide/src/app_identity.rs:35-58` | already has Windows and Linux entries where an app exists; 12 macOS-only apps stay `None` |
| Settings deep links | `App/Permissions/PrivacyPane.swift:4-19` | Windows: `ms-settings:privacy-microphone`, `ms-settings:privacy-graphicsCaptureProgrammatic` (verify); accessibility and input monitoring need no grant. Linux: GNOME `gnome-control-center privacy`, KDE `systemsettings kcm_...` (verify); X11 needs none |
| Settings window to stand beside | `App/Permissions/SettingsWindowTracker.swift:71` (`com.apple.systempreferences`) | Windows: `SystemSettings.exe` under `ApplicationFrameHost.exe` (verify); Linux: `org.gnome.Settings.desktop`, `systemsettings.desktop` |
| Screen lock notifications | `App/Notch/NotchEyes.swift:70-71` | replaced by `SessionMonitor` |
| TCC change notification | `App/Permissions/GrantMonitor.swift:83` | Windows: privacy registry keys under `HKCU\...\CapabilityAccessManager\ConsentStore` (watch); Linux: portal permission store signals |
| Interview app chips | `App/Onboarding/InterviewModel.swift:55` (Xcode, Keynote, Safari, Mail) | a per-OS list of the same kind: Windows adds Visual Studio, File Explorer, Microsoft Edge, Outlook; Linux adds Files, Firefox, LibreOffice (owner may edit) |
| Terminal apps | done in `perry_core::voice_configuration::TERMINAL_APP_IDS` (`progress.md`, Audit fixes) | none |

---

## 7. Work packages

### 7.1 Shared rules for every package

- Read `desktop/AGENTS.md` and this plan's sections for your package. Do not read other packages' scope unless listed as a prerequisite.
- Never edit `App/`, `Packages/`, `AppTests/`, the Mac model, or another package's module directory.
- `Cargo.toml` files and `lib.rs` module lists are frozen after P0. A package that needs a new dependency or module stops and reports; the orchestrator changes the manifest.
- Contract changes: a package may add fields only in its own slice file under `perry-contract/src/state/`, and must regenerate `contract.ts`.
- Port each Swift test under its name. `scripts/test-parity.sh <crate>` must report 0 missing for the package's files (P0 extends the script to read `desktop/parity/app-tests.tsv`, which maps each AppTests file to a crate and package). P0 correction: for AppTests run `scripts/test-parity.sh <package>`, for example `E3`; `<crate>` still checks a Swift package (O1 runs both `O1` and `perry-overlay`).
- Verify on both systems with `scripts/test-on-pc.sh <crate>`; clippy `-D warnings` clean.
- Record every deliberate difference in `progress.md` and in the crate's `tests/swift_golden.rs` or a `DIVERGENCES` list.
- Done bar, unless the package says more: all mapped tests pass on Windows and Linux, parity 0 missing, clippy clean, evidence path in `progress.md`.

### 7.2 Packages

Sizes are Swift lines in scope and tests to port.

**P0. Contract types and engine skeleton.** Everything else depends on it.
- Scope: create `perry-contract` (every slice, event, card, answer and `UiCommand` in section 2, `ts-rs` export, fixture states ported from `App/DebugStateFixtures.swift` and `App/DebugActivityFixture.swift`), `perry-engine` (main-actor executor, mailbox, revisioned store, slice publisher with 16 ms coalescing, `Shell` trait and `RecordingShell`, every module from section 3 as an empty file in `lib.rs`), empty `perry-drivers`, `perry-voice`, `perry-overlay` and `perry-app` crates with all dependencies declared (P0 correction: only the dependencies P0 itself needs; the orchestrator adds tauri, cpal, ort and the rest of the approved list when the owning package starts, which keeps unused native builds off the PC's full C: drive), every new perry-platform trait signature with its testing double (6.2), the `ScreenWorker` trait and fake. Port `SessionController.swift`, `CommandRouter.swift`, `PerryPreferences.swift`, `NotchPresentation.swift` (data part), `NotchDialog.swift` (logic part), `NotchConfirmation.swift`, `TaskQuestionView.swift` (ask part), `NotchExpansion.swift`. Extend `test-parity.sh`. Change `test-on-pc.sh` to sync into a per-run source directory on the PC (`D:\perry-desktop\src-<id>`), because shared-tree clobbering broke earlier runs (`progress.md`, Phase 1b perry-brain and perry-guide). P0 correction: not done. `pc-run.sh` already holds a per-system lock for the whole sync, build and test, and verifies the synced tree against the Mac's manifest, so runs no longer share a tree mid-build. A per-run copy would also put a new workspace copy in WSL for every run, which the owner ruled out while C: is full, and would rebuild from scratch each time because cargo fingerprints include the source path.
- Tests: 55 (`SessionControllerTests` 31, `CommandRouterTests` 1, `PerryPreferencesTests` 1, `SessionExitAuditTests` 1, `NotchPresentationTests` 6, `NotchAskTests` 8, `NotchDialogTests` 6, `NotchListeningPresentationTests` 1). P0 correction: 53. `NotchDialogTests.testRenderDialogLayouts` goes to perry-app (S2) and `NotchListeningPresentationTests` to E15 (4.3). Because these tests use real types, P0 also ports `AgentActivityStripState` (`tasks::activity`, E4 inherits it), `IntentCardPresenter` (`notch::intent_card`, E3 inherits it), `Gesture` and `ModifierSet` (`shortcuts::gesture`, needed by `PerryPreferences`; E14 inherits them) and `NotchGeometry.panelFrame` (`perry-overlay::notch_geometry`, O1 inherits it). About 1,500 Swift lines plus the contract.
- Prerequisites: none. New dependencies need approval first (section 8, decision 11).
- Must not touch: existing crates' code, except adding `serde` derives to types the contract reuses. P0 correction: the contract defines its own row types instead of deriving serde on store types (`TaskRecord`, `LearnedRoutine`, `MemoryRecord`, `IntentCard`), because ts-rs derives would cascade through perry-runtimes, perry-brain and perry-guide; owning packages fill the rows. Two edits to perry-platform were needed: `Defaults` gained `object`, `set_object` and `remove` (`UserDefaults` `object(forKey:)`, `set(_:forKey:)`, `removeObject(forKey:)`, which `PerryPreferences` uses), and `serde` became a plain dependency with an optional `ts` feature so `geometry` types cross the contract.
- Verify: tests on PC; `contract.ts` regenerated with no diff; a 30-line TS check that `desktop/ui` compiles against it.
- Done: the bar plus a written list of every slice and event, cross-checked against section 2's tables, in `perry-contract/README.md`.

**E1. Screen drivers: agent-desktop and the worker service.** `AgentDesktopClient`, `AgentDesktopCommand`, `AgentDesktopConfiguration`, `AgentDesktopSnapshot`, `ScreenDriverModels`, `ComputerAction`, `ScreenWorkerService` (about 2,400 lines). Tests 137. Prereq P0. Touches only `perry-drivers/src/{agent_desktop,models,worker}` and a fake `agent-desktop` bin. Verify also against the real agent-desktop 1.2.0 on Windows and Linux with one `live_` smoke test.

**E2. Screen drivers: cua-driver, manifest, verifier, live suites.** `CuaDriverClient`, `CuaDriverConfiguration`, `CuaWindowState`, `CuaCapabilityManifest`, `RuntimeExecutableVerifier` (about 1,450 lines). Tests 100, 41 of them live and `#[ignore]`d, run through `crates/perry-drivers/live/run.sh` in a scheduled task in the PC's logged-in session. Prereq P0; runs in parallel with E1 (separate modules). Done also needs the live run's log in `progress.md`.

**E3. Agent coordinator, app tools, browser lane.** `App/Tools/*` (2,876 lines), `App/Browser/*` (952), `IntentCardPresenter` (P0 ported it in `notch::intent_card`; E3 wires it to tool approval). Tests 44. Prereq P0. Must not touch `tasks::`.

**E4. Foreground tasks and run controls.** `ForegroundTaskController` (+Routine), `RunHandle`, `ExecutionFinalizer`, `CompositeActionVerifier`, `AgentActivityStripState` (P0 ported it in `tasks::activity`), `TypedActionRouter`, `EnvironmentProbe` (about 1,850 lines). Tests 77 plus the section 5 tests. The port model `desktop/verification/run-controls/` and the `DoSupervisor::control` addition in perry-runtimes (the one allowed edit to a finished crate; its 101 tests must stay green). Prereq P0, E3. Done also needs: the model check passing, each scratch break printing `CHANGED`, each 5.2 point reproduced as a failing test on a faithful port before the fix, and the proptest run 10 times on both systems with no failure.

**E5. Background tasks.** `BackgroundTask*` (1,320 lines). Tests 41. Prereq P0, E3. Runs in parallel with E4.

**E6. Guide session and routines.** `GuideSession*`, `GuideWorkerSession`, `GuideDrillRecorder`, `GuideFinalizer`, `GuideVoiceCommands` logic, `ClickAdvanceObserver` logic, `PerryCursorState+Guide`, `ScreenGuideTreeReader`, `GuideControlsState`, `RoutineLibraryController`, `DemonstrationRecorder`, `RoutineRunCopy`, `RoutineOffer`, `RoutineReviewState` (about 2,200 lines). Tests 27. Few App tests cover the guide coordinator; perry-guide covers its engine. Add tests for `handleGuideResult` and the click-advance path from `scripts/lab/guide-drill.swift` behavior. Prereq E4 (routines run through it).

**E7. Talk.** `App/Talk/*` except `ModifierHoldMonitor` and `RealtimeTalkVoice` (about 1,900 lines). Tests 57. Prereq P0, E3. Runs in parallel with E4 to E6.

**E8. Voice controllers and perry-voice base.** `VoiceController`, `DictationController`, `DictationInsertion`, `WakeWordListener`, `SpeechOutput`, `RecognitionSession`, `NeuralSpeech`, `KokoroVoice`, `MicCapture`, `MicrophoneLevelMeter`, `SpeechLanguageDetector`, `TalkSpeech` adapters (about 2,900 lines). Tests 74. Prereq P0.

**E9. Realtime voice.** `App/Realtime/*` except the settings view, plus `RealtimeTalkVoice` (about 2,800 lines). Tests 72. Prereq P0. Touches only `perry-voice/src/realtime`.

**E10. Home, suggestions, scheduler.** `HomeController`, `HomeModel`, `HomeHoverIntent`, `SuggestionController`, `PerrySchedulerController`, plus the lifecycle logic in the workspace views (about 1,250 lines plus view logic). Tests 79. Applies the 4.5 fix. Prereq P0, E3.

**E11. Onboarding and permissions.** `App/Onboarding` logic files, the onboarding view lifecycle logic (25 modifiers), `App/Permissions` logic files (about 1,300 lines plus view logic). Tests 65. Applies the 4.5 verdict. Prereq E10, E12.

**E12. Brain and local models.** `App/Brain` logic files, `RuntimeCatalog`, `RuntimeInventory`, `RuntimeSetup` (about 2,000 lines). Tests 74. Prereq P0.

**E13. Integrations and OAuth.** `CustomConnectors`, `IntegrationConnections`, `OAuthCoordinator`, `OAuthCredentials`, `OAuthSignIn` logic, `RemoteIntegration*`, `SystemCalendar` logic, app icon table (about 2,200 lines). Tests 81. Prereq P0.

**E14. Shortcuts and settings.** `Gesture` (P0 ported the type and its raw values in `shortcuts::gesture`), `ShortcutRole`, `ModifierHoldMonitor`, `ShortcutCheck`, `ShortcutRecorder` logic, `HotkeyController` logic, `PushToTalkController` logic, `SpatialSelectionController`, `SpatialInputMonitor` logic, `VoiceKeyCapture`, the settings view lifecycle logic (about 1,650 lines). Tests 67. Prereq P0.

**E15. Maintenance and app composition logic.** `MaintenanceCoordinator`, `CompleteErasure*`, `PerryErasureErasers`, `DiagnosticsReporter`, `PerformanceSampleLog`, `UpdateNoticeController` logic, `SoundPlayer` cue logic, `StatusMenuController` model, `NotchStatusController` logic, `SessionPanelPresenter` logic, `NotchPresence` logic, `AppController` and `AppSubsystems` logic, `LaunchOverrides`, debug seams behind feature `lab` (about 4,100 lines). Tests 45. Prereq all other E packages.

**O1. perry-overlay.** Port `Packages/PerryOverlay` and `App/Notch/{NotchEyes,NotchGeometry,NotchLayout,NotchShape}` model parts to display lists (P0 ported `NotchGeometry.panelFrame` in top-left coordinates, so the panel's top is the screen's `min_y`, where AppKit asserts `maxY`). Tests 40 plus 10. Prereq P0. Ties to ui-spec 3.3, 4.2-4.4, 5.1, 5.25, 6.1-6.4, 9. Done also needs software-rendered PNGs of every eye mood, the character rig, ink and the guide ring, compared by eye against `docs/port/ui-reference/`.

**O2. Windows overlay surface.** perry-platform `overlay::windows`: per-monitor DirectComposition visuals for pointer, ring, ink, captions and the resting eyes plate; present only on change (spike, "What I would change" 3); `WDA_EXCLUDEFROMCAPTURE`; mixed DPI. Prereq O1. Verify on win-pc in the logged-in session: idle CPU with eyes visible and blinking below 0.5% of one core over 60 s; animating cost below the spike's 9.2%; click-through proof as in the spike; captures inspected.

**O3. Linux overlay surface.** perry-platform `overlay::linux`: X11 override-redirect ARGB with empty XShape input; KDE and wlroots layer-shell; GNOME per decision 4. Prereq O1. Verify under WSLg X11 and Wayland, and on one real GNOME and one real KDE session if the owner can provide them (risk 8).

**P1. Input hooks and hotkeys.** `InputMonitor`, `GlobalHotkeys` real impls (Windows hooks, X11 XInput2 and `XGrabKey`, Wayland GlobalShortcuts portal). Includes AltGr filtering and Alt-release menu suppression on Windows (spike, Hold-to-talk, "Not tested"). Prereq P0. Done: `live_` tests with physical-key-equivalent `SendInput` on Windows and XTest on X11; hook latency logged; never logs typed keys.

**P2. Windows, displays, capture, accessibility, text.** `Displays`, `Workspace`, `WindowCapture`, `Accessibility`, `TextInsertion`, `Clipboard`. Prereq P0. Done: `live_` tests against Notepad and gedit-class apps (types only into a document it creates, as `scripts/lab/driver-bench.py` does).

**P3. Audio and speech.** `AudioInput`, `AudioOutput`, `SpeechToText` and `KeywordSpotter` (helper `perry-speech`), `TextToSpeech` (helper `perry-voice-helper`), `LanguageDetector`, model download with SHA-256 pins. Prereq P0. Done: word error rate on a fixed 20-clip English set recorded; time to first partial and CPU while listening recorded; idle CPU 0 and helpers exited after the idle timeout.

**P4. OS services.** `Notifier`, `LoginItem`, `UrlOpener`, `DeepLinks`, `SingleInstance`, `SessionMonitor`, `FocusMode`, `MachineProbe`, `CodeIdentity`, `LocalSocket`, `Calendar`, `PdfText`, `Updater`. Prereq P0. Done: `live_` test per trait on both systems where a service exists.

**P5. On-device ML.** `PersonNameDetector`, `TextEmbedder`, `OnDeviceModel` real impls. Prereq P3 (shared ONNX Runtime). Done: perry-brain's and perry-guide's fallback tests still pass; a recall check on a fixed memory set recorded.

**S1. Tauri app, bridge, notch window.** `perry-app` with the bridge (2.7), the notch webview (click-through outside the shape driven by `InputMonitor`, hover zones, DPI from the page, `skip_taskbar`, no focus steal), single instance, deep link, tray per decision 6, the `desktop/ui` build (esbuild, as `website/package.json` uses) with the shared tokens, components, spring solver (ui-spec 6.1) and sound playback. Tie: ui-spec 1, 2, 3.1-3.2, 4, 6.1-6.3, 8.3-8.4, 10. Prereq P0. Runs against fixture states until engine packages land. Done: notch opens and closes on win-pc and WSLg with fixture data; idle CPU of the whole tree at rest below 0.5% with the webview hidden and native eyes on; memory per the decision 10 definition.

**S2. Notch peek and focused-mode surfaces.** ui-spec 5.2, 5.12-5.21 (listening, thinking, speaking, failed, guide step, question, map, running, paused, failed task, approval, task question, dialog, failure notice, routine recording, review, offer, status pill, more menu). Tests 20 (`NotchSurfaceRenderTests`). Prereq S1.

**S3. Workspace.** ui-spec 5.3-5.11. Tests 2 (`IconRenderTests`) plus render captures of each destination. Prereq S1.

**S4. Settings.** ui-spec 5.22. Tests 5 (`SettingsPagesRenderTests`, `RealtimeVoiceSectionRenderTests`). Prereq S1.

**S5. Onboarding and permission helper.** ui-spec 5.23-5.24, with the per-OS permission story (Windows grants nothing for accessibility; Wayland explains portal dialogs, `docs/port/platform-services.md` section 10). Tests 1 (`PermissionHelperRenderTests`) plus onboarding captures. Prereq S1.

**F1. Composition and lab.** perry-app composition with every real impl; ports of `scripts/lab/perry-drive.sh`, `idle-probe.sh`, `latency-report.py` and `control-drill.py` for Windows and Linux; the pause-early and stop-mid drills on both paths. Prereq all E, O2, O3, P1-P5, S1-S5.

**F2. Parity verification.** Walk every row of `docs/port/parity.md` on Windows and Linux, capture each ui-spec surface, compare with `docs/port/ui-reference/`, file gaps. Prereq F1.

Count: 31 packages.

### 7.3 Order and parallelism

```
Wave 1:  P0
Wave 2:  E1  E2  E3  E8  E9  E12  E13  E14  O1  P1  P2  P3  P4  S1
Wave 3:  E4  E5  E7  E10  O2  O3  P5  S2  S3  S4  S5
Wave 4:  E6  E11
Wave 5:  E15
Wave 6:  F1
Wave 7:  F2
```

Edges: E4, E5, E7, E10 need E3. E6 needs E4. E11 needs E10 and E12. E15 needs every E. O2 and O3 need O1. P5 needs P3. S2 to S5 need S1 (and run on fixture states; live data arrives with the matching E package). F1 needs everything above.

No two packages in a wave edit the same file: engine packages own disjoint module directories under `perry-engine/src/` and disjoint test files; platform packages own disjoint `perry-platform/src/<trait>/` and `testing/<trait>.rs` files; UI packages own disjoint `desktop/ui/src/surfaces/<group>/` directories. P0 creates every shared file (manifests, `lib.rs`, `testing/mod.rs`, slice files, the parity table) so later packages add nothing to them. Two exceptions need serial merges: E4's edit to `perry-runtimes/src/do_supervisor.rs` (no other package touches perry-runtimes) and the `progress.md` log (each package appends its own section).

---

## 8. Open product decisions for the owner

1. **Notch position on Windows.** The spike found top center covers the tab strip of maximized browsers, and the person's cursor opened the peek over their Chrome tabs (`docs/port/spike/shell/report.md`, Problems hit 7). Options: (a) top center, the closed tab click-through except the eyes, and the peek opening only after a dwell with low pointer speed; (b) top-right corner; (c) bottom center above the taskbar. Recommendation: (a), with (c) as a setting. It keeps the Mac's mental model and removes the click theft.
2. **Resting presence on notchless screens.** The Mac shows nothing at rest without a notch (`App/Notch/NotchEyes.swift:193`). Options: keep that, or show a 120 x 24 tab with eyes. Recommendation: show the tab with eyes, drawn natively, if O2 measures it under 0.5% CPU with blinking on. Otherwise blink much less often.
3. **Default hold-to-talk chord.** The Mac uses hold ⌃⌥ (`App/Shortcuts/Gesture.swift:78`). Ctrl+Alt is AltGr on many European layouts (`docs/port/platform-services.md` section 4). Options: (a) Left Ctrl + Left Alt with AltGr filtered; (b) Ctrl+Win; (c) Right Alt alone. Recommendation: (a), because it keeps the Mac habit, after P1 tests it on a German layout. On Wayland it must be a chord with a key, such as Ctrl+Alt+Space, bound by the user through the portal.
4. **Wayland support at launch.** GNOME has no layer-shell, no Wayland session gives global pointer events, and modifier-only holds are not possible (`docs/port/platform-services.md`, Features that cannot reach Mac parity). Options: (a) Windows and X11 at full parity, Wayland in a limited mode (notch as a normal window or layer-shell on KDE and wlroots, portal hotkey with a key, no circle gesture, portal capture dialog once per session); (b) also ship a GNOME Shell extension; (c) X11 only. Recommendation: (a). Decide on (b) after launch from demand.
5. **Dictate anywhere default.** fn is invisible to software on most PC keyboards (ui-spec 8.1). The Mac offers ⌥⌘Space, double-tap Caps Lock and hold ⌃⌥⌘ as alternatives (`App/Shortcuts/ShortcutRole.swift:44-45`). Recommendation: Alt+Win+Space on Windows and Alt+Super+Space on Linux (the ⌥⌘Space mapping). It is a chord with a key, so it also works through the Wayland portal. P1 checks it is free on Windows 11.
6. **Tray icon.** `DESIGN.md` says no status-bar item on the Mac. Windows users expect one for Quit and Settings. Recommendation: a tray icon on Windows; on Linux only where a StatusNotifierItem host exists (KDE, Ubuntu GNOME).
7. **System calendar on Windows.** No local calendar API worth using (`docs/port/platform-services.md` section 10). Recommendation: hide the system calendar row on Windows and point to the Google and Microsoft integrations; use Evolution Data Server on GNOME.
8. **Onboarding demo task.** The Mac's guided demo renames a file in Finder through Apple Events (`App/AgentDesktopClient.swift:438-456`), which has no Windows or Linux equivalent. Recommendation: rename a file on the Desktop with a file system rename while File Explorer or Files shows the folder.
9. **The two failing Swift tests.** Section 4.5. Confirm: fix the Home stop ordering in the port (recommended), and treat the onboarding test's `.summary` expectation as wrong and keep `.done` (recommended). If you want `.summary` instead, the Mac changes too.
10. **Windows memory budget definition.** The 180 MB budget cannot be met as the summed working set with WebView2 (287 to 437 MB measured); private working set was 35 to 80 MB (spike, Verdict and Results). Recommendation: define it as the private working set of the whole process tree.
11. **New third-party dependencies** (`AGENTS.md` requires approval). Recommendation: approve `tauri` 2, `ts-rs`, `cpal`, `sherpa-onnx` (C API) and `ort` (ONNX Runtime), `tokio-tungstenite`, `windows` (full crate, for DirectComposition, Direct2D, UI Automation and Graphics Capture), `x11rb`, `smithay-client-toolkit` (layer-shell), `atspi`, `pdfium-render` with bundled pdfium, `whatlang`, `velopack`, `tiny-skia` (software raster for overlay tests), and a UI library for `desktop/ui` (recommend Svelte 5: it compiles to direct DOM updates and has no runtime that ticks at idle).
12. **Speech models.** On-device STT downloads 100 to 600 MB (`docs/port/platform-services.md` section 5). Options: offer the download during setup, or default to cloud realtime voice. Recommendation: offer a small streaming model during setup, with cloud voice as the alternative, as the Mac's setup offers Kokoro.

---

## 9. Risks

1. **WebView2 memory.** Evidence: summed working set 287 to 437 MB in every configuration; first paint 359 to 1,696 ms, outliers at 7.4 s and 34 s under load (spike, Results). Reduce: decision 10; keep one notch webview warm and hidden at rest with `SetMemoryUsageTargetLevel(LOW)`; measure in S1 and again in F1.
2. **Idle CPU from animation.** Evidence: the CSS blink alone cost 0.4 to 0.6% of one core, the whole budget (spike). Reduce: native eyes (O2), rule 2.6.8, and an idle probe in S1's done bar.
3. **Native overlay cost while animating.** Evidence: 9.2% of one core with a full-screen redraw at 60 fps, one 71.7 ms hitch (spike). Reduce: DirectComposition visuals moved by the compositor, present only on change (O2).
4. **Main-actor semantics drift.** The Swift code relies on `@MainActor` atomicity between awaits; the TLA+ model treats those spans as atomic (`SKILL.md`, "Does my change touch this?"). A port that adds an `.await` or a spawn in such a span changes behavior silently. Reduce: section 2.2 rules, the `await_holding_refcell_ref` lint, Swift tests ported unchanged, and the port model in E4.
5. **Logic hidden in SwiftUI views.** Evidence: 109 lifecycle modifiers in view files; `SetupBeat.swift` (442 lines) and `InterviewBeat.swift` (425 lines) are classed UI/OS but drive flow. Reduce: every engine package that owns a surface reads its view files for `.task`, `.onAppear`, `.onChange`, `.onReceive` and lifts them; S packages may not add logic and must raise any they find.
6. **Wayland gaps.** Evidence: `docs/port/platform-services.md`, Features that cannot reach Mac parity (11 rows). Reduce: decision 4; label limited-mode features in the UI.
7. **Hook fragility on Windows.** Evidence: low-level hooks are dropped when slow (`LowLevelHooksTimeout`, unverified value); AltGr and Alt-release menu activation were not tested (spike, Hold-to-talk). Reduce: the hook thread only posts to the mailbox; P1 tests AltGr and menu suppression; a watchdog re-installs a lost hook.
8. **No real Linux desktop in the test loop.** Evidence: tests run in WSL2 only; KDE was tested against a fixture file and portals were absent (`progress.md`, Phase 1b platform). Reduce: ask for a GNOME and a KDE machine or VM for O3, P1 to P4 and F2.
9. **Shared test PC.** Evidence: runs clobbered by other agents' syncs, truncated stdin over SSH (`progress.md`, Phase 1b sections). With 14 packages in wave 2 this gets worse. Reduce: per-run source directories (P0); serialize live tests that need the logged-in session.
10. **Driver parity on Windows.** Evidence: background typing into Electron is unavailable, elevated windows refuse input (`docs/port/platform-services.md` section 1). Reduce: foreground delivery with a visible state; never auto-elevate; E1 and E2 live suites on both OSes.
11. **Safety tables keyed to macOS.** Evidence: `TrustGuard` blocks only macOS bundle IDs (`desktop/crates/perry-core/src/trust_guard.rs:131`). On Windows and Linux nothing is blocked today. Reduce: the 6.3 table is a release blocker owned by E2, with a test that every macOS entry has a Windows and a Linux counterpart or a written reason.
12. **Speech quality and CPU.** Evidence: no on-device engine matches SpeechAnalyzer; CPU inference raises CPU above budget while talking (`docs/port/platform-services.md` section 5). Reduce: helpers that exit when idle (budget holds at rest); P3 measures error rate and latency; cloud realtime as an alternative.
13. **Incomplete visual references.** Evidence: 11 captures from the current build; the Mac mini was locked (`progress.md`, Phase 0 and Open). Reduce: unlock the mini so a delegate can capture ui-spec 11.4 before S2 to S5.
14. **Routine-path findings are read, not run.** Section 5.2 points 2 to 4 come from reading the code. If a guard was missed, E4's reproduction tests will pass on the faithful port. Reduce: E4 reproduces first and reports which points were real before fixing; the Mac fix is a separate decision for the owner.
