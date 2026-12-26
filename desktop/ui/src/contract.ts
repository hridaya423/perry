// Generated from perry-contract by `PERRY_UPDATE_CONTRACT=1 cargo test -p perry-contract`. Do not edit.

export type Account = { "kind": "signed_in", email: string, plan: string, } | { "kind": "signed_out" } | { "kind": "unknown" };

export type AcpAgentRow = { id: string, name: string, command: string, arguments: Array<string>, environment: { [key in string]: string }, };

export type AcpAvailabilityRow = { "kind": "ready", agent: AcpAgentRow, } | { "kind": "download" } | { "kind": "unavailable", reason: string, };

export type AcpRegistryRow = { id: string, name: string, summary: string, availability: AcpAvailabilityRow, };

export type AcpRegistryState = { entries: Array<AcpRegistryRow> | null, loading: boolean, installing: string | null, error: string | null, };

export type ActivityPhase = "idle" | "starting" | "working" | "paused" | "confirming" | "verifying" | "reporting" | "failed";

export type ActivitySlice = { phase: ActivityPhase, title: string, detail: string, progress: number | null, tier: Tier | null, verification: string | null, steps: Array<ActivityStep>, started_at: number | null, is_expanded: boolean, can_retry: boolean, handed_to_human: boolean, steering_available: boolean, take_over_available: boolean, stop_available: boolean, retry_available: boolean, };

export type ActivityStep = { id: string, summary: string, tier: Tier, reversible: boolean, timestamp: number, verification: string | null, };

export type AnswerPart = { "kind": "text", text: string, } | { "kind": "code", code: string, };

export type AppState = { session: SessionSlice, notch: NotchSlice, activity: ActivitySlice, guide_controls: GuideControlsSlice, routine_review: RoutineReviewSlice, talk: TalkSlice, overlay: OverlayState, home: HomeSlice, background_tasks: BackgroundTasksSlice, brain: BrainSlice, onboarding: OnboardingSlice, permission_guide: PermissionGuideSlice, connectors: ConnectorsSlice, settings: SettingsSlice, };

export type AskView = { id: string, thread_id: string | null, pending_guide_request: WaitingInput | null, started_at: number, question: string, answer_text: string | null, follow_up_prompt: string | null, turn_count: number, is_working: boolean, };

export type BackgroundTasksSlice = { records: Array<TaskRow>, persistence_error: string | null, running_count: number, undoing_ids: Array<string>, };

export type Beat = "hello" | "brain" | "access" | "interview" | "first_goal";

export type BrainSlice = { selected_model: ModelChoice, is_signing_in: boolean, sign_in_error: string | null, account: Account, local_models: Array<LocalModelRow>, local_checks: Array<KeyedCheck>, active_explanation: string, profiles: Array<ModelProfileRow>, active_profile_id: string | null, profile_checks: Array<KeyedCheck>, acp_agent: AcpAgentRow | null, setup_states: Array<ChoiceSetup>, local_phase: LocalPhase, kokoro: KokoroState, 
/**
 * `LocalBrainView.machineLine`.
 */
machine_line: string, 
/**
 * `LocalModelList`'s rows, from `LocalBrain.offers(profile:)`.
 */
local_offers: Array<LocalOfferRow>, 
/**
 * The chosen offer's id (`LocalBrainView.rung`), downloaded by `SetUpLocalBrain`.
 */
local_chosen: string | null, 
/**
 * Why the last API key could not be saved or removed, for the profile form; `None` after a
 * change that worked. Plain text naming this system's secret store.
 */
profile_error: string | null, 
/**
 * `CloudBrainList.installedAgents`: the known agents whose program is found, then the saved
 * agent when it is installed and not one of them.
 */
installed_agents: Array<AcpAgentRow>, 
/**
 * The profile form's "Load list" (`ModelProfilesSection.loadModels`).
 */
profile_models: ProfileModelsState, 
/**
 * `AcpAgentSection`'s "More coding agents".
 */
acp_registry: AcpRegistryState, 
/**
 * `BrainSettingsPage`'s "Coding agents" card and Advanced rows: every coding agent Perry
 * looked for, read on `RefreshSetupStates`.
 */
runtime_commands: Array<RuntimeCommandRow>, 
/**
 * `RuntimeSetupSnapshot.summary`, the card's footer; empty until the first look.
 */
runtime_summary: string, 
/**
 * The Codex download Connect ChatGPT runs before sign-in; `None` once sign-in starts.
 */
codex_download: CodexDownload | null, };

export type BuddyState = "idle" | "listening" | "thinking" | "guiding" | "acting" | "awaiting_approval" | "success" | "blocked";

export type ButtonRole = "destructive" | "cancel";

export type CalendarAccessState = "not_asked" | "granted" | "denied" | "unavailable";

export type CalendarRow = { access: CalendarAccessState, asking: boolean, failure: string | null, };

export type CapabilityCheck = { "kind": "passed" } | { "kind": "failed", message: string, } | { "kind": "not_run" };

export type CapabilityResult = { text: CapabilityCheck, vision: CapabilityCheck, tools: CapabilityCheck, };

export type ChoiceSetup = { choice: ModelChoice, state: SetupState, };

export type ClickState = "idle" | "requesting_permission" | "listening" | "thinking" | "speaking" | "failed";

export type CodexDownload = { "kind": "downloading", received: number, total: number, } | { "kind": "unpacking" } | { "kind": "starting" };

export type ComposerMode = "ask" | "guide" | "task" | "background";

export type ConnectorRow = { id: string, name: string, endpoint: Endpoint, secret: ConnectorSecret | null, summary: string, };

export type ConnectorSecret = { "kind": "environment", name: string, } | { "kind": "bearer" } | { "kind": "oauth" };

export type ConnectorStatus = { "kind": "connecting" } | { "kind": "ready", tool_count: number, } | { "kind": "failed", message: string, };

export type ConnectorsSlice = { connectors: Array<ConnectorRow>, status: { [key in string]: ConnectorStatus }, sign_in_not_saved: Array<string>, 
/**
 * The Apps page's built-in services (`RemoteIntegrationCatalog.all`).
 */
integrations: Array<IntegrationRow>, };

export type Cue = "wake" | "send" | "receive" | "done" | "fail";

export type DialogAction = { title: string, role: ButtonRole | null, };

export type Direction = "forward" | "backward";

export type DispatchError = { "kind": "engine_stopped" } | { "kind": "malformed", message: string, };

export type Endpoint = { "kind": "command", line: string, } | { "kind": "url", url: string, };

export type ExecutionPhase = "starting" | "running" | "paused" | "awaiting_approval" | "verifying" | "stopping";

export type ExecutionView = { task_id: string, goal: string, started_at: number, app_bundle_id: string | null, provider_route: string | null, workspace: string, lifecycle: Lifecycle, step_evidence: Array<StepEvidence>, verification_evidence: Array<VerificationEvidence>, initial_warnings: Array<string>, total_steps: number, stop_requested: boolean, finalization_outcome: Outcome | null, phase: ExecutionPhase, progress: number, current_tier: Tier | null, is_finalized: boolean, pending_approval_id: string | null, };

export type ExternalCursor = { id: string, location: Point, caption: string | null, accent_hex: string | null, };

export type EyeMood = "resting" | "listening" | "working" | "needs_you" | "asleep";

export type Eyes = { mood: EyeMood, lid: number, look: Size, swollen: boolean, };

export type Facts = { name: string, work: string, apps: string, goal: string, spoken: string, style: string, };

export type FileItem = { name: string, path: string, 
/**
 * Seconds since 1970.
 */
modified: number, };

export type FilePile = { 
/**
 * "Made by Perry" for the work folder, else the helper's name.
 */
label: string, root: string, files: Array<FileItem>, };

export type FileToApprove = { path: string, contents: string, };

export type FinalizationPhase = "verifying" | "stopping";

export type GuidanceKind = "scribble" | "rectangle" | "ellipse";

export type GuidanceOverlay = { id: string, kind: GuidanceKind, points: Array<Point>, rect: Rect | null, style: GuidanceStyle, duration: number, created_at: number, nearby_controls: Array<Rect> | null, };

export type GuidanceStyle = { accent_hex: string | null, line_width: number, fill_opacity: number, caption: string | null, };

export type GuideControlsSlice = { step_position: number, target_label: string | null, marker_captions: Array<string>, pending_prompt: string | null, pending_choices: Array<string>, has_postcondition: boolean, can_go_back: boolean, map_is_presented: boolean, input_is_pending: boolean, };

export type GuideView = { id: string, thread_id: string, goal: string, started_at: number, app_bundle_id: string | null, planned_steps: Array<string>, steps: Array<string>, presented_step_ids: Array<string>, actionable_step_ids: Array<string>, };

export type HelperPhase = "instruction" | "retry" | "settings_closed" | "wrong_location" | "restart" | "granted";

export type HomeSlice = { new_conversation_target: TargetHint | null, conversation_targets: { [key in string]: TargetHint }, 
/**
 * `EnvironmentProbe.availableTargets()` as of the chooser's last appearance or Refresh.
 */
target_choices: Array<TargetChoice>, conversation_positions: { [key in string]: ScrollPosition }, onboarding_active: boolean, new_conversation_draft: string, is_creating_conversation: boolean, search: string, unsaved_inputs: Array<UnsavedInput>, saving_inputs: Array<string>, storage_error: string | null, drafts: { [key in string]: string }, pending_questions: { [key in string]: PendingQuestion }, queued_follow_ups: { [key in string]: Array<QueuedFollowUp> }, paused_queues: Array<string>, thread_errors: { [key in string]: string }, threads: Array<ThreadRow>, 
/**
 * `HomeModel.filteredThreads`, as IDs into `threads`.
 */
filtered_threads: Array<string>, perrys: Array<PerryRow>, sidebar_selection: Selection | null, composer_mode: ComposerMode, composer_notice: string | null, working_threads: Array<string>, stopping_threads: Array<string>, running_threads: Array<string>, streaming_answers: { [key in string]: string }, suggestions: Array<SuggestionRow>, routines: Array<RoutineRow>, remembered: { [key in string]: Array<MemoryRow> }, 
/**
 * `FilesPage`: the work folder, then each helper's folder, as of the last `ListFiles`.
 */
file_piles: Array<FilePile>, };

export type IntegrationOperation = { "kind": "working", message: string, } | { "kind": "succeeded", message: string, } | { "kind": "failed", message: string, };

export type IntegrationQuickAction = { id: string, title: string, };

export type IntegrationRow = { id: string, name: string, connected: boolean, connecting: boolean, 
/**
 * Perry has its own sign-in client for this service.
 */
can_sign_in: boolean, 
/**
 * `IntegrationRow.signInExpired`: an operation found the sign-in expired; Reconnect clears it.
 */
sign_in_expired: boolean, 
/**
 * `RemoteIntegrationPermissionStore.writesEnabled(for:)`.
 */
writes_enabled: boolean, 
/**
 * The row's Preview menu (`RemoteIntegrationDefinition.quickActions`).
 */
quick_actions: Array<IntegrationQuickAction>, 
/**
 * The line under the row (`IntegrationOperationState`); `None` when idle.
 */
operation: IntegrationOperation | null, 
/**
 * A sign-in is open; the line offers Cancel (`cancel_authorization`).
 */
authorizing: boolean, 
/**
 * `RemoteIntegrationDefinition.connectionHint`.
 */
hint: string, 
/**
 * `redirectInstructions`, for "Use your own setup".
 */
redirect_instructions: string, 
/**
 * The callback URL to register, when `showsCallbackURL`.
 */
callback_url: string | null, requires_client_secret: boolean, writes_enabled_by_default: boolean, 
/**
 * The service has write paths, so the row shows "Let Perry make changes".
 */
can_write: boolean, };

export type InterviewStep = { "kind": "pronounce" } | { "kind": "question", index: number, } | { "kind": "import_offer" } | { "kind": "import_consent", service: MemoryService, } | { "kind": "importing", service: MemoryService, } | { "kind": "summary" } | { "kind": "done" };

export type InterviewView = { step: InterviewStep, reaction: string | null, extracting: boolean, thinking: boolean, draft: string, facts: Facts, notes: Array<Note>, import_failed: boolean, summary_lines: Array<string>, question_count: number, };

export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]: JsonValue } | null;

export type KeyedCheck = { id: string, check: ModelCheck, };

export type KokoroState = { downloading: boolean, failure: string | null, };

export type LaunchSurface = "settings" | "onboarding" | "session" | "activity" | "guide-controls" | "history" | "notch" | "intent-card" | "background-tasks-storage-error";

export type LayoutMode = { "kind": "peek", content: number | null, } | { "kind": "focused", content: number | null, } | { "kind": "onboarding", content: number | null, } | { "kind": "workspace" };

export type LearnedFact = { text: string, kind: string, subject: string, days: number | null, };

export type Lifecycle = { "kind": "starting" } | { "kind": "running" } | { "kind": "paused" } | { "kind": "awaiting_approval", id: string, action_summary: string, tier: Tier, } | { "kind": "verifying" } | { "kind": "stopping" } | { "kind": "finalizing", phase: FinalizationPhase, };

export type LocalModelRow = { id: string, server: string, base_url: string, name: string, revision: string | null, };

export type LocalOfferRow = { id: string, title: string, model: string, detail: string, download: string, blocked: boolean, best_for_this_machine: boolean, };

export type LocalPhase = { "kind": "not_set_up" } | { "kind": "downloading", received: number, total: number, } | { "kind": "ready" } | { "kind": "failed", message: string, };

export type MemoryCategoryRow = { 
/**
 * `MemoryRecord.Category`'s raw value, sent back in `SetMemoryCategory`.
 */
category: string, title: string, enabled: boolean, };

export type MemoryPage = { enabled: boolean, categories: Array<MemoryCategoryRow>, 
/**
 * Standing facts about the user first, then newest first.
 */
records: Array<MemoryRow>, 
/**
 * `"<category title> · <until date or relative age>"`, one per record.
 */
record_notes: Array<string>, profile: Array<ProfileFieldRow>, 
/**
 * `MemoryExtraction.importRequest`, for the Copy button.
 */
import_request: string, 
/**
 * A brain is chosen or an on-device route exists.
 */
can_import: boolean, importing: boolean, import_result: string | null, 
/**
 * `settingsErrorDialog`.
 */
error: string | null, };

export type MemoryRow = { id: string, category: string, app_bundle_id: string | null, summary: string, created_at: number, subject: string | null, expires_at: number | null, };

export type MemoryService = "ChatGPT" | "Claude";

export type MenuItem = { "kind": "action", id: string, title: string, enabled: boolean, key_equivalent: string | null, } | { "kind": "separator" };

export type MenuModel = { items: Array<MenuItem>, };

export type MicMeter = { level: number, is_running: boolean, problem: string | null, };

export type ModelCheck = { "kind": "checking" } | { "kind": "checked", model: string, result: CapabilityResult, } | { "kind": "failed", message: string, };

export type ModelChoice = "chatGPT" | "claudeCode" | "acp" | "direct" | "local";

export type ModelProfileRow = { id: string, preset_id: string, base_url: string, model: string, fast_model: string | null, key_account: string, 
/**
 * `BrainController.hasCredential`: a key is stored for `key_account`. Read from the secret
 * store when the Brain page refreshes; true until then. Ignored on `add_profile`.
 */
has_key: boolean, };

export type NotchAnswer = { "kind": "approve" } | { "kind": "approve_typed", phrase: string, } | { "kind": "deny" } | { "kind": "always_allow" } | { "kind": "dialog_action", index: number, } | { "kind": "choose", index: number, } | { "kind": "cancel" } | { "kind": "show_me" } | { "kind": "not_now" };

export type NotchCard = { "kind": "activity_strip" } | { "kind": "guide_controls" } | { "kind": "intent_card", title: string, detail: string | null, tier: Tier, target_summary: string, required_phrase: string | null, approve_label: string | null, always_allow_label: string | null, reversible: boolean | null, } | { "kind": "dialog", title: string, message: string | null, cancel_title: string, actions: Array<DialogAction>, confirms_on_return: boolean, } | { "kind": "task_question", prompt: string, choices: Array<string>, } | { "kind": "routine_review" } | { "kind": "routine_offer" } | { "kind": "voice" } | { "kind": "background_approval", record_id: string, revision: string, };

export type NotchEntry = { id: string, priority: NotchPriority, title: string | null, card: NotchCard, preserves_workspace: boolean, content_height: number | null, };

export type NotchPriority = "activity" | "voice" | "guide" | "routine" | "approval";

export type NotchSlice = { entries: Array<NotchEntry>, shows_interaction: boolean, 
/**
 * The highest-priority entry, the latest one on ties.
 */
current: string | null, open: boolean, content_shown: boolean, peeking: boolean, onboarding_height: number | null, peek_height: number | null, peek_thread: string | null, layout_mode: LayoutMode, panel_frame: Rect, status_pill: StatusPill | null, 
/**
 * `PeekRow.rows(model:presentation:)`: at most two rows, built by the engine.
 */
peek_rows: Array<PeekRow>, 
/**
 * `NotchPresence.showRestingDotIfNeeded`: the eyes drawn in the resting notch.
 */
resting_eyes: boolean, };

export type Note = { id: string, fact: LearnedFact, kept: boolean, };

export type OnboardingSlice = { beat: Beat | null, direction: Direction, permissions: PermissionSnapshot | null, choosing_brain: boolean, interview: InterviewView | null, listening: boolean, heard: string, };

export type Outcome = { "kind": "completed", steps_run: number, } | { "kind": "blocked", reason: string, } | { "kind": "failed", step_summary: string, reason: string, };

export type OverlayState = { buddy_state: BuddyState, task_bubble_text: string | null, voice_state: VoicePhase, audio_power_level: number, detected_element_location: Point | null, detected_element_frame: Rect | null, agent_task_bubble_text: string | null, external_cursors: Array<ExternalCursor>, guidance_overlays: Array<GuidanceOverlay>, circle_live_points: Array<Point>, circle_snapped_rect: Rect | null, circle_snap_label: string | null, control_glow_rect: Rect | null, control_glow_label: string | null, overlay_visible: boolean, panel_screen_frame: Rect | null, pointer_position: Point, pointer_on_screen: boolean, eyes: Eyes, };

export type ParameterPrompt = { name: string, prompt: string, };

export type PeekRow = { 
/**
 * An entry id, a thread id, a background record id, `perry.setup`, a Perry id or a suggestion id.
 */
id: string, kind: PeekRowKind, title: string, status: string, brand: string | null, };

export type PeekRowKind = { "kind": "needs_you" } | { "kind": "setup" } | { "kind": "task", working: boolean, } | { "kind": "perry" } | { "kind": "suggestion" };

export type PendingQuestion = { text: string, turn_index: number, input_id: string | null, };

export type PermissionGuideSlice = { phase: HelperPhase | null, };

export type PermissionSnapshot = { accessibility: boolean, screen_recording: PermissionState, microphone: PermissionState, input_monitoring: boolean, };

export type PermissionState = "granted" | "denied" | "not_determined";

export type PerryRow = { id: string, name: string, job: string, thread_id: string, folder_path: string | null, };

export type Point = { x: number, y: number, };

export type PreferenceKey = "perry.settings.tab" | "perry.onboarding.completed" | "perry.onboarding.beat" | "perry.onboarding.dismissed" | "perry.onboarding.openAtLogin" | "perry.voice.pauseHintUses" | "perry.notchStatus.enabled" | "perry.notch.hoverPeek" | "perry.sounds.enabled" | "perry.lastSeenVersion" | "perry.routine.offered" | "perry.wakeWord.enabled" | "perry.gesture.type" | "perry.gesture.dictate" | "perry.gesture.wake" | "perry.ptt.shortcut" | "perry.wakeShortcut" | "perry.brain.modelChoice" | "perry.brain.profiles" | "perry.brain.activeProfile" | "perry.brain.acpAgent" | "perry.brain.claudeCodeModel" | "perry.brain.chatGPTModel" | "perry.byok.vision.endpoint" | "perry.byok.vision.model" | "perry.local.memoryBudget" | "perry.local.cloudFallback" | "perry.local.model" | "perry.speech.outputEnabled" | "perry.speech.rate" | "perry.speech.voiceIdentifier" | "perry.speech.engine" | "perry.setup.priority" | "perry.privacy.hidePersonalDetails" | "perry.dictation.language" | "perry.dictation.inputDeviceID" | "perry.gesture.talk" | "perry.realtimeVoice.provider" | "perry.realtimeVoice.endpoint" | "perry.realtimeVoice.model" | "perry.realtimeVoice.voice" | "perry.realtimeVoice.speed" | "perry.realtimeVoice.instructions" | "perry.realtimeVoice.protocol" | "perry.workspace.root" | "perry.suggestions.enabled" | "perry.suggestions.lastRunDay" | "perry.suggestions.ignoredDays" | "perry.suggestions.pending" | "perry.captionOpacity.default";

export type Preferences = { settings_tab: string, onboarding_completed: boolean, onboarding_beat: string | null, onboarding_dismissed: boolean, open_at_login: boolean, pause_hint_uses: number, notch_status_enabled: boolean, notch_hover_peek: boolean, sounds_enabled: boolean, last_seen_version: string | null, routine_offered: boolean, wake_word_enabled: boolean, type_gesture: string, dictate_gesture: string, wake_gesture: string, talk_gesture: string, model_choice: string, model_profiles: JsonValue | null, active_model_profile: string | null, acp_agent: JsonValue | null, claude_code_model: string | null, chat_gpt_model: string | null, byok_vision_endpoint: string | null, byok_vision_model: string | null, local_memory_budget: string, local_cloud_fallback: string, local_model: string | null, speech_output_enabled: boolean, speech_rate: number, speech_voice_identifier: string | null, speech_engine: string, setup_priority: string, hide_personal_details: boolean, dictation_language: string, dictation_input_device_id: number | null, realtime_voice_provider: string | null, realtime_voice_endpoint: string | null, realtime_voice_model: string | null, realtime_voice_voice: string, realtime_voice_speed: number, realtime_voice_instructions: string, realtime_voice_protocol: string, workspace_root: string | null, suggestions_enabled: boolean, suggestions_last_run_day: number, suggestions_ignored_days: number, suggestions_pending: JsonValue | null, voice_response_caption_opacity: number, };

export type ProfileFieldRow = { field: string, value: string, };

export type ProfileModelsState = { preset_id: string, base_url: string, loading: boolean, models: Array<string>, error: string | null, };

export type PronunciationRow = { written: string, spoken: string, };

export type QueuedFollowUp = { id: string, text: string, };

export type RecoveryNotice = { title: string, message: string, };

export type Rect = { x: number, y: number, width: number, height: number, };

export type ReplacementRow = { spoken: string, replacement: string, };

export type ReportOutcome = "completed" | "stopped";

export type RoutineReviewPhase = "recording" | "review" | "fill_parameters";

export type RoutineReviewSlice = { phase: RoutineReviewPhase, event_count: number, name: string, steps: Array<RoutineStepRow>, parameterized_steps: Array<number>, parameter_prompts: Array<ParameterPrompt>, parameter_values: { [key in string]: string }, };

export type RoutineRow = { id: string, name: string, app_bundle_ids: Array<string>, step_summaries: Array<string>, verified_runs: number, created_at: number, };

export type RoutineStepRow = { summary: string, requires_human: boolean, types_text: boolean, };

export type RuntimeCommandRow = { name: string, status: string, ready: boolean, sign_in_here: boolean, sign_in: string | null, sign_out: string | null, };

export type ScrollPosition = { offset: number, follows_latest: boolean, };

export type Selection = { "kind": "thread", id: string, } | { "kind": "history" } | { "kind": "tasks" } | { "kind": "files" } | { "kind": "routines" } | { "kind": "suggestions" } | { "kind": "settings" } | { "kind": "whats_new" } | { "kind": "perry_editor", id: string | null, };

export type SessionSlice = { state: SessionView, 
/**
 * `AppController.sessionStatus`.
 */
status_line: string, 
/**
 * `AppController.transcriptPreview`.
 */
transcript_preview: string, };

export type SessionView = { "kind": "idle" } | { "kind": "invoking", id: string, started_at: number, } | { "kind": "guiding" } & GuideView | { "kind": "asking" } & AskView | { "kind": "talking" } & TalkView | { "kind": "executing" } & ExecutionView | { "kind": "reporting", task_id: string, summary: string, outcome: ReportOutcome, } | { "kind": "failed", task_id: string | null, goal: string | null, message: string, };

export type SettingsSlice = { preferences: Preferences, mic_meter: MicMeter, shortcut_check: ShortcutCheckResult, voice_key_capture: VoiceKeyState, 
/**
 * One row per shortcut role, in `ShortcutRole.allCases` order.
 */
shortcuts: Array<ShortcutRow>, 
/**
 * `ShortcutRecorders`' error dialog: a gesture that could not be saved.
 */
shortcut_error: string | null, 
/**
 * `YouSettingsPage`.
 */
memory: MemoryPage, 
/**
 * `PrivacySettingsPage`'s `PerryPermissionSnapshot.probe()`: read when settings open and on
 * `RefreshPermissions`; `None` until the first read.
 */
permissions: PermissionSnapshot | null, 
/**
 * The Linux session is Wayland, where the desktop asks before Perry can share the screen or
 * control apps. False on X11 and on Windows.
 */
wayland: boolean, 
/**
 * `AppsSettingsPage`'s installed app skills, read on `RefreshSkills`.
 */
skills: Array<SkillRow>, 
/**
 * `DictationSettingsPage`'s replacements, sorted by the spoken phrase.
 */
replacements: Array<ReplacementRow>, 
/**
 * `PronunciationsCard`'s entries, in `PronunciationStore` order.
 */
pronunciations: Array<PronunciationRow>, 
/**
 * `SystemCalendarRow`.
 */
calendar: CalendarRow, 
/**
 * The cloud services with a saved key (`VoiceService.hasKey`), in `VoiceService.allCases` order.
 */
voice_keys: Array<VoiceService>, 
/**
 * `VoiceSettingsPage.engineRows`' voices for the current engine. Empty while the natural
 * voice is not installed, while a cloud service has no key or its list is loading, and when
 * no natural system voice is installed.
 */
voices: Array<VoiceOption>, 
/**
 * `RealtimeVoiceSection.keySaved`: the current realtime provider has a saved key.
 */
realtime_key_saved: boolean, 
/**
 * `BrainSettingsPage`'s "Screen control" status, `EnvironmentProbe.screenHealth().summary`,
 * read on `RefreshSetupStates`; `None` until the first read, which Swift shows as "Checking…".
 */
screen_status: string | null, };

export type SetupState = { "kind": "ready", detail: string, } | { "kind": "needs_sign_in" } | { "kind": "not_installed" } | { "kind": "unchecked" };

export type ShellEvent = { "type": "talk_key_down" } | { "type": "talk_hold_committed" } | { "type": "talk_key_up" } | { "type": "talk_hold_cancelled" } | { "type": "barge_in" } | { "type": "type_gesture" } | { "type": "dictate_begin", steering: boolean, } | { "type": "dictate_finish" } | { "type": "dictate_cancel" } | { "type": "open_hotkey" } | { "type": "toggle_notch" } | { "type": "escape" } | { "type": "circle_begin", point: Point, } | { "type": "circle_move", point: Point, } | { "type": "circle_end", point: Point, } | { "type": "pointer_moved", screen: string | null, point: Point, } | { "type": "global_click", point: Point, } | { "type": "peek_open", row: string, } | { "type": "peek_expand" } | { "type": "peek_settings" } | { "type": "peek_apps" } | { "type": "peek_back" } | { "type": "show_interaction" } | { "type": "collapse_notch" } | { "type": "show_workspace" } | { "type": "open_conversation" } | { "type": "open_status_line", id: string, } | { "type": "measure_entry", id: string, height: number, } | { "type": "measure_peek", height: number, } | { "type": "measure_workspace", height: number | null, } | { "type": "measure_onboarding", height: number | null, } | { "type": "dismiss_current" } | { "type": "notch_answer", entry_id: string, answer: NotchAnswer, } | { "type": "task_pause" } | { "type": "task_resume" } | { "type": "task_stop" } | { "type": "task_retry" } | { "type": "task_steer", text: string, } | { "type": "task_take_over" } | { "type": "toggle_strip_expanded" } | { "type": "guide_done" } | { "type": "guide_back" } | { "type": "guide_skip" } | { "type": "guide_repoint" } | { "type": "guide_select_marker", index: number, } | { "type": "guide_choose_input", index: number, } | { "type": "guide_take_over" } | { "type": "guide_stop" } | { "type": "routine_stop_recording" } | { "type": "routine_discard" } | { "type": "routine_save" } | { "type": "routine_save_and_try" } | { "type": "routine_run" } | { "type": "routine_edit", name: string, parameterized: Array<number>, values: Array<[string, string]>, } | { "type": "routine_toggle_recording" } | { "type": "routine_run_library", id: string, } | { "type": "routine_remove", id: string, } | { "type": "click_start", for_reply: boolean, } | { "type": "click_send_now" } | { "type": "click_finish_listening" } | { "type": "click_reset" } | { "type": "click_cancel" } | { "type": "new_draft_changed", text: string, } | { "type": "submit_composer", text: string, background: boolean, } | { "type": "start_conversation", text: string, } | { "type": "send", thread: string, text: string, } | { "type": "draft_changed", thread: string, text: string, } | { "type": "stop", thread: string, } | { "type": "send_queued_now", thread: string, id: string, } | { "type": "remove_queued", thread: string, id: string, } | { "type": "resolve_interrupted", thread: string, } | { "type": "restore_waiting_input", thread: string, input: string, } | { "type": "remove_waiting_input", thread: string, input: string, } | { "type": "retry_input_save", input: string, } | { "type": "discard_unsaved_input", input: string, } | { "type": "forget_memory", id: string, } | { "type": "set_memory_enabled", enabled: boolean, } | { "type": "set_memory_category", category: string, enabled: boolean, } | { "type": "set_profile_field", field: string, value: string, } | { "type": "import_memory_notes", text: string, } | { "type": "erase_memory" } | { "type": "dismiss_memory_error" } | { "type": "list_files" } | { "type": "open_file", path: string, } | { "type": "reveal_file", path: string, } | { "type": "open_files_folder" } | { "type": "select_perry", id: string, } | { "type": "suggestion_act", id: string, } | { "type": "suggestion_adjust", id: string, body: string, } | { "type": "suggestion_dismiss", id: string, } | { "type": "search_changed", text: string, } | { "type": "select", selection: Selection | null, } | { "type": "composer_mode", mode: ComposerMode, } | { "type": "scroll", thread: string, position: ScrollPosition, } | { "type": "open_home" } | { "type": "close_home" } | { "type": "target_chooser_refresh" } | { "type": "choose_target", target: TargetHint | null, } | { "type": "bg_queue", goal: string, } | { "type": "bg_pause", id: string, } | { "type": "bg_resume", id: string, } | { "type": "bg_resume_all" } | { "type": "bg_cancel", id: string, } | { "type": "bg_discard", id: string, } | { "type": "bg_approve", id: string, revision: string, } | { "type": "bg_deny", id: string, revision: string, } | { "type": "bg_approve_workspace", id: string, revision: string, } | { "type": "bg_undo", id: string, } | { "type": "wake" } | { "type": "dismiss" } | { "type": "toggle_session" } | { "type": "show_whats_new" } | { "type": "check_for_updates" } | { "type": "whats_new_done" } | { "type": "run_onboarding", force: boolean, } | { "type": "open_onboarding_settings" } | { "type": "open_settings", page: string | null, } | { "type": "refresh_permissions" } | { "type": "refresh_brain" } | { "type": "refresh_setup_states" } | { "type": "refresh_skills" } | { "type": "open_skills_folder" } | { "type": "set_skill_enabled", id: string, enabled: boolean, } | { "type": "add_replacement", spoken: string, replacement: string, } | { "type": "remove_replacement", spoken: string, } | { "type": "add_pronunciation", written: string, spoken: string, } | { "type": "remove_pronunciation", written: string, } | { "type": "say_pronunciation", written: string, } | { "type": "connect_calendar" } | { "type": "quit" } | { "type": "export_diagnostics" } | { "type": "export_activity_log" } | { "type": "request_complete_erasure" } | { "type": "onb_start", resume: boolean, } | { "type": "onb_skip" } | { "type": "onb_accept_name", name: string, } | { "type": "onb_back" } | { "type": "onb_close" } | { "type": "onb_grant", pane: string, } | { "type": "onb_introduce_access" } | { "type": "onb_refresh_permissions" } | { "type": "onb_begin_first_task", goal: string, } | { "type": "onb_choose_brain", choosing: boolean, } | { "type": "iv_confirm_pronunciation" } | { "type": "iv_say_name" } | { "type": "iv_answer", text: string | null, } | { "type": "iv_choose_import", service: MemoryService | null, } | { "type": "iv_allow_import", allowed: boolean, } | { "type": "iv_cancel_import" } | { "type": "iv_suspend_import" } | { "type": "iv_confirm_summary" } | { "type": "iv_correct", text: string, } | { "type": "iv_draft", text: string, } | { "type": "iv_toggle_note", id: string, } | { "type": "perm_drag_began" } | { "type": "perm_drag_ended", accepted: boolean, } | { "type": "perm_reopen_settings" } | { "type": "perm_restart" } | { "type": "perm_close" } | { "type": "set_model_choice", choice: ModelChoice, } | { "type": "set_acp_agent", agent: AcpAgentRow | null, } | { "type": "add_profile", profile: ModelProfileRow, key: string, } | { "type": "remove_profile", id: string, } | { "type": "set_active_profile", id: string | null, } | { "type": "check_profile", id: string, } | { "type": "check_local_model", id: string, } | { "type": "cancel_local_check", id: string, } | { "type": "choose_local_offer", id: string, } | { "type": "set_up_local_brain" } | { "type": "sign_in_chat_gpt" } | { "type": "cancel_sign_in" } | { "type": "sign_out" } | { "type": "install_kokoro" } | { "type": "list_profile_models", preset_id: string, base_url: string, key: string, } | { "type": "load_acp_registry" } | { "type": "install_acp_agent", id: string, } | { "type": "connector_add", name: string, endpoint: Endpoint, secret: ConnectorSecret | null, 
/**
 * The key or token typed with a bearer or environment secret.
 */
secret_value: string | null, } | { "type": "connector_reconnect", id: string, } | { "type": "connector_remove", id: string, } | { "type": "integration_sign_in", service_id: string, client_id: string, client_secret: string, } | { "type": "integration_disconnect", service_id: string, } | { "type": "integration_test", service_id: string, } | { "type": "integration_preview", service_id: string, action_id: string, } | { "type": "integration_set_writes", service_id: string, enabled: boolean, } | { "type": "cancel_authorization" } | { "type": "set_preference", key: PreferenceKey, value: JsonValue, } | { "type": "update_gesture", role: string, gesture: string, } | { "type": "shortcut_recorders_shown" } | { "type": "shortcut_recorders_hidden" } | { "type": "shortcut_record_toggle", role: string, } | { "type": "shortcut_choose_preset", role: string, gesture: string, } | { "type": "shortcut_use_anyway", role: string, } | { "type": "shortcut_pick_another", role: string, } | { "type": "shortcut_error_dismissed" } | { "type": "shortcut_check_begin" } | { "type": "shortcut_check_cancel" } | { "type": "voice_key_get", service: VoiceService, } | { "type": "voice_key_submit", text: string, } | { "type": "voice_key_stop" } | { "type": "voice_key_remove", service: VoiceService, } | { "type": "voice_select", id: string, } | { "type": "voice_preview", voice_id: string, } | { "type": "realtime_key_save", key: string, } | { "type": "mic_meter_start", device_id: number | null, } | { "type": "mic_meter_stop" } | { "type": "window_shown", kind: WindowKind, } | { "type": "window_hidden", kind: WindowKind, } | { "type": "scale_changed", device_pixel_ratio: number, } | { "type": "displays_changed" };

export type ShortcutCheckResult = "idle" | "listening" | "heard" | "needs_input_monitoring";

export type ShortcutPreset = { 
/**
 * The gesture's raw value, sent back in `ShortcutChoosePreset`.
 */
gesture: string, label: string, selected: boolean, };

export type ShortcutRow = { 
/**
 * The `ShortcutRole` raw value: `talk`, `type`, `dictate` or `wake`.
 */
role: string, title: string, 
/**
 * The pill: the prompt while recording, otherwise the gesture in question.
 */
pill_text: string, recording: boolean, 
/**
 * The warning under the pill, also announced to assistive tech.
 */
notice: string | null, 
/**
 * Another Perry shortcut uses the gesture: the row offers "Pick another" and "Use anyway".
 */
conflict: boolean, presets: Array<ShortcutPreset>, 
/**
 * The "Custom…" chip is selected when the saved gesture is no preset.
 */
custom_selected: boolean, };

export type Size = { width: number, height: number, };

export type SkillRow = { 
/**
 * `AppSkill.bundleID`, sent back in `SetSkillEnabled`.
 */
id: string, name: string, enabled: boolean, };

export type SliceId = "session" | "notch" | "activity" | "guide_controls" | "routine_review" | "talk" | "overlay" | "home" | "background_tasks" | "brain" | "onboarding" | "permission_guide" | "connectors" | "settings";

export type SliceValue = { "slice": "session", "value": SessionSlice } | { "slice": "notch", "value": NotchSlice } | { "slice": "activity", "value": ActivitySlice } | { "slice": "guide_controls", "value": GuideControlsSlice } | { "slice": "routine_review", "value": RoutineReviewSlice } | { "slice": "talk", "value": TalkSlice } | { "slice": "overlay", "value": OverlayState } | { "slice": "home", "value": HomeSlice } | { "slice": "background_tasks", "value": BackgroundTasksSlice } | { "slice": "brain", "value": BrainSlice } | { "slice": "onboarding", "value": OnboardingSlice } | { "slice": "permission_guide", "value": PermissionGuideSlice } | { "slice": "connectors", "value": ConnectorsSlice } | { "slice": "settings", "value": SettingsSlice };

export type Snapshot = { revision: number, slices: Array<SliceValue>, };

export type StateFixture = "loading" | "empty" | "permission-denied" | "runtime-missing" | "planning" | "running" | "paused" | "approval-orange" | "approval-red" | "verified" | "unverified" | "failed" | "recovered" | "erased";

export type StateUpdate = { revision: number, } & ({ "slice": "session", "value": SessionSlice } | { "slice": "notch", "value": NotchSlice } | { "slice": "activity", "value": ActivitySlice } | { "slice": "guide_controls", "value": GuideControlsSlice } | { "slice": "routine_review", "value": RoutineReviewSlice } | { "slice": "talk", "value": TalkSlice } | { "slice": "overlay", "value": OverlayState } | { "slice": "home", "value": HomeSlice } | { "slice": "background_tasks", "value": BackgroundTasksSlice } | { "slice": "brain", "value": BrainSlice } | { "slice": "onboarding", "value": OnboardingSlice } | { "slice": "permission_guide", "value": PermissionGuideSlice } | { "slice": "connectors", "value": ConnectorsSlice } | { "slice": "settings", "value": SettingsSlice });

export type StatusLine = { id: string, text: string, };

export type StatusPill = { line?: StatusLine, listening_for_wake: boolean, is_recording: boolean, background_count: number, awaiting_approval: number, 
/**
 * "1 task" or "N tasks"; `None` when no background task runs.
 */
count_label: string | null, 
/**
 * "1 needs review" or "N need review"; `None` when nothing waits.
 */
review_label: string | null, accessibility_label: string, };

export type StepEvidence = { id: string, summary: string, tier: Tier, reversible: boolean, started_at: number, index: number, verification_note: string | null, };

export type SuggestionRow = { id: string, title: string, body: string, source_perry_id: string | null, source_service_id: string | null, source_service_name: string | null, score: number, };

export type TalkSlice = { click_state: ClickState, transcript: string, answer: string, error: string | null, level: number, end_progress: number, };

export type TalkView = { id: string, thread_id: string | null, started_at: number, transcript: string, answer_text: string | null, turn_count: number, is_listening: boolean, is_working: boolean, };

export type TargetChoice = { target: TargetHint, 
/**
 * `CompactTargetChooser.targetName`: the window title, else the app's name.
 */
name: string, 
/**
 * "Application" for an app with no window, else the app's name.
 */
detail: string, };

export type TargetHint = { bundle_id: string | null, process_id: number | null, window_id: number | null, window_title: string | null, };

export type TaskRow = { id: string, 
/**
 * `TaskRecord.goal`, the row's title.
 */
goal: string, revision: string, is_running: boolean, message: string | null, undoable_descriptions: Array<string>, is_undoing: boolean, can_resume: boolean, 
/**
 * `workspaceActionToApprove` when it creates a file: drives "Review file" and the "Create this file?" sheet.
 */
file_to_approve: FileToApprove | null, 
/**
 * `record.state`: queued, ready, running, paused, completed, blocked or failed.
 */
state: string, 
/**
 * "step N of M": the next step plus one, capped at the action count, and the action count. `None` for an agent plan, which shows the state alone.
 */
step: [number, number] | null, 
/**
 * `plan.actionSummaries[nextStepIndex]` while the checkpoint awaits approval and no recovery notice shows.
 */
needs_ok: string | null, 
/**
 * `BackgroundTaskRecoveryNotice`: when set, the row shows only Stop or Delete.
 */
recovery: RecoveryNotice | null, };

export type ThreadRow = { id: string, title: string, created_at: number, updated_at: number, perry_id: string | null, source_service_id: string | null, waiting_inputs: Array<WaitingInput>, draft: string, displayed_turns: Array<Turn>, is_busy: boolean, };

export type Tier = "green" | "yellow" | "orange" | "red";

export type Turn = { question: string, answer: string, at: number, answer_parts: Array<AnswerPart>, };

export type UiCommand = { "kind": "focus_composer" } | { "kind": "focus_search" } | { "kind": "scroll_to_latest" } | { "kind": "focus_steering_field" } | { "kind": "focus_phrase_field" };

export type UnsavedInput = { thread_id: string, request: WaitingInput, error: string, };

export type VerificationEvidence = { step_id: string, verified: boolean, warning: string | null, evidence: string | null, };

export type VoiceKeyState = { "kind": "idle" } | { "kind": "waiting", service: VoiceService, } | { "kind": "checking", service: VoiceService, } | { "kind": "saved", service: VoiceService, } | { "kind": "failed", message: string, };

export type VoiceOption = { id: string, name: string, detail: string | null, selected: boolean, };

export type VoicePhase = "idle" | "listening" | "processing" | "responding";

export type VoiceService = "elevenLabs" | "openAI" | "cartesia";

export type WaitingInput = { id: string, text: string, received_at: number, };

export type WindowKind = "notch" | "permission_helper";
