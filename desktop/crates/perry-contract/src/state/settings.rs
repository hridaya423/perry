//! The `settings` slice: every `PerryPreferences` value plus the live
//! controls on the settings pages.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Every `PerryPreferences` key, spelled as the Mac stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
pub enum PreferenceKey {
    #[serde(rename = "perry.settings.tab")]
    SettingsTab,
    #[serde(rename = "perry.onboarding.completed")]
    OnboardingCompleted,
    #[serde(rename = "perry.onboarding.beat")]
    OnboardingBeat,
    #[serde(rename = "perry.onboarding.dismissed")]
    OnboardingDismissed,
    #[serde(rename = "perry.onboarding.openAtLogin")]
    OpenAtLogin,
    #[serde(rename = "perry.voice.pauseHintUses")]
    PauseHintUses,
    #[serde(rename = "perry.notchStatus.enabled")]
    NotchStatusEnabled,
    #[serde(rename = "perry.notch.hoverPeek")]
    NotchHoverPeek,
    #[serde(rename = "perry.sounds.enabled")]
    SoundsEnabled,
    #[serde(rename = "perry.lastSeenVersion")]
    LastSeenVersion,
    #[serde(rename = "perry.routine.offered")]
    RoutineOffered,
    #[serde(rename = "perry.wakeWord.enabled")]
    WakeWordEnabled,
    #[serde(rename = "perry.gesture.type")]
    TypeGesture,
    #[serde(rename = "perry.gesture.dictate")]
    DictateGesture,
    #[serde(rename = "perry.gesture.wake")]
    WakeGesture,
    #[serde(rename = "perry.ptt.shortcut")]
    LegacyPttShortcut,
    #[serde(rename = "perry.wakeShortcut")]
    LegacyWakeShortcut,
    #[serde(rename = "perry.brain.modelChoice")]
    ModelChoice,
    #[serde(rename = "perry.brain.profiles")]
    ModelProfiles,
    #[serde(rename = "perry.brain.activeProfile")]
    ActiveModelProfile,
    #[serde(rename = "perry.brain.acpAgent")]
    AcpAgent,
    #[serde(rename = "perry.brain.claudeCodeModel")]
    ClaudeCodeModel,
    #[serde(rename = "perry.brain.chatGPTModel")]
    ChatGptModel,
    #[serde(rename = "perry.byok.vision.endpoint")]
    ByokVisionEndpoint,
    #[serde(rename = "perry.byok.vision.model")]
    ByokVisionModel,
    #[serde(rename = "perry.local.memoryBudget")]
    LocalMemoryBudget,
    #[serde(rename = "perry.local.cloudFallback")]
    LocalCloudFallback,
    #[serde(rename = "perry.local.model")]
    LocalModel,
    #[serde(rename = "perry.speech.outputEnabled")]
    SpeechOutputEnabled,
    #[serde(rename = "perry.speech.rate")]
    SpeechRate,
    #[serde(rename = "perry.speech.voiceIdentifier")]
    SpeechVoiceIdentifier,
    #[serde(rename = "perry.speech.engine")]
    SpeechEngine,
    #[serde(rename = "perry.setup.priority")]
    SetupPriority,
    #[serde(rename = "perry.privacy.hidePersonalDetails")]
    HidePersonalDetails,
    #[serde(rename = "perry.dictation.language")]
    DictationLanguage,
    #[serde(rename = "perry.dictation.inputDeviceID")]
    DictationInputDeviceId,
    #[serde(rename = "perry.gesture.talk")]
    TalkGesture,
    #[serde(rename = "perry.realtimeVoice.provider")]
    RealtimeVoiceProvider,
    #[serde(rename = "perry.realtimeVoice.endpoint")]
    RealtimeVoiceEndpoint,
    #[serde(rename = "perry.realtimeVoice.model")]
    RealtimeVoiceModel,
    #[serde(rename = "perry.realtimeVoice.voice")]
    RealtimeVoiceVoice,
    #[serde(rename = "perry.realtimeVoice.speed")]
    RealtimeVoiceSpeed,
    #[serde(rename = "perry.realtimeVoice.instructions")]
    RealtimeVoiceInstructions,
    #[serde(rename = "perry.realtimeVoice.protocol")]
    RealtimeVoiceProtocol,
    #[serde(rename = "perry.workspace.root")]
    WorkspaceRoot,
    #[serde(rename = "perry.suggestions.enabled")]
    SuggestionsEnabled,
    #[serde(rename = "perry.suggestions.lastRunDay")]
    SuggestionsLastRunDay,
    #[serde(rename = "perry.suggestions.ignoredDays")]
    SuggestionsIgnoredDays,
    #[serde(rename = "perry.suggestions.pending")]
    SuggestionsPending,
    #[serde(rename = "perry.captionOpacity.default")]
    VoiceResponseCaptionOpacity,
}

/// The value of every preference. Gestures are their stored raw values
/// (`hold:control+option`); `dictate_gesture` and `wake_gesture` are the
/// effective gestures after the legacy migration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Preferences {
    pub settings_tab: String,
    pub onboarding_completed: bool,
    pub onboarding_beat: Option<String>,
    pub onboarding_dismissed: bool,
    pub open_at_login: bool,
    pub pause_hint_uses: i64,
    pub notch_status_enabled: bool,
    pub notch_hover_peek: bool,
    pub sounds_enabled: bool,
    pub last_seen_version: Option<String>,
    pub routine_offered: bool,
    pub wake_word_enabled: bool,
    pub type_gesture: String,
    pub dictate_gesture: String,
    pub wake_gesture: String,
    pub talk_gesture: String,
    pub model_choice: String,
    pub model_profiles: Option<serde_json::Value>,
    pub active_model_profile: Option<String>,
    pub acp_agent: Option<serde_json::Value>,
    pub claude_code_model: Option<String>,
    pub chat_gpt_model: Option<String>,
    pub byok_vision_endpoint: Option<String>,
    pub byok_vision_model: Option<String>,
    pub local_memory_budget: String,
    pub local_cloud_fallback: String,
    pub local_model: Option<String>,
    pub speech_output_enabled: bool,
    pub speech_rate: f64,
    pub speech_voice_identifier: Option<String>,
    pub speech_engine: String,
    pub setup_priority: String,
    pub hide_personal_details: bool,
    pub dictation_language: String,
    pub dictation_input_device_id: Option<i64>,
    pub realtime_voice_provider: Option<String>,
    pub realtime_voice_endpoint: Option<String>,
    pub realtime_voice_model: Option<String>,
    pub realtime_voice_voice: String,
    pub realtime_voice_speed: f64,
    pub realtime_voice_instructions: String,
    pub realtime_voice_protocol: String,
    pub workspace_root: Option<String>,
    pub suggestions_enabled: bool,
    pub suggestions_last_run_day: f64,
    pub suggestions_ignored_days: i64,
    pub suggestions_pending: Option<serde_json::Value>,
    pub voice_response_caption_opacity: f64,
}

/// `MicrophoneLevelMeter`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct MicMeter {
    pub level: f64,
    pub is_running: bool,
    pub problem: Option<String>,
}

/// `ShortcutCheck.Result`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutCheckResult {
    #[default]
    Idle,
    Listening,
    Heard,
    NeedsInputMonitoring,
}

/// `VoiceService`, by raw value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub enum VoiceService {
    #[serde(rename = "elevenLabs")]
    ElevenLabs,
    #[serde(rename = "openAI")]
    OpenAi,
    #[serde(rename = "cartesia")]
    Cartesia,
}

/// `VoiceKeyCapture.State`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceKeyState {
    #[default]
    Idle,
    Waiting {
        service: VoiceService,
    },
    Checking {
        service: VoiceService,
    },
    Saved {
        service: VoiceService,
    },
    Failed {
        message: String,
    },
}

/// One `ShortcutRecorder` row, built by the engine from its `ShortcutCapture`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ShortcutRow {
    /// The `ShortcutRole` raw value: `talk`, `type`, `dictate` or `wake`.
    pub role: String,
    pub title: String,
    /// The pill: the prompt while recording, otherwise the gesture in question.
    pub pill_text: String,
    pub recording: bool,
    /// The warning under the pill, also announced to assistive tech.
    pub notice: Option<String>,
    /// Another Perry shortcut uses the gesture: the row offers "Pick another" and "Use anyway".
    pub conflict: bool,
    pub presets: Vec<ShortcutPreset>,
    /// The "Custom…" chip is selected when the saved gesture is no preset.
    pub custom_selected: bool,
}

/// A preset chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ShortcutPreset {
    /// The gesture's raw value, sent back in `ShortcutChoosePreset`.
    pub gesture: String,
    pub label: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SettingsSlice {
    pub preferences: Preferences,
    pub mic_meter: MicMeter,
    pub shortcut_check: ShortcutCheckResult,
    pub voice_key_capture: VoiceKeyState,
    /// One row per shortcut role, in `ShortcutRole.allCases` order.
    pub shortcuts: Vec<ShortcutRow>,
    /// `ShortcutRecorders`' error dialog: a gesture that could not be saved.
    pub shortcut_error: Option<String>,
    /// `YouSettingsPage`.
    #[serde(default)]
    pub memory: MemoryPage,
    /// `PrivacySettingsPage`'s `PerryPermissionSnapshot.probe()`: read when settings open and on
    /// `RefreshPermissions`; `None` until the first read.
    #[serde(default)]
    pub permissions: Option<crate::state::onboarding::PermissionSnapshot>,
    /// The Linux session is Wayland, where the desktop asks before Perry can share the screen or
    /// control apps. False on X11 and on Windows.
    #[serde(default)]
    pub wayland: bool,
    /// `AppsSettingsPage`'s installed app skills, read on `RefreshSkills`.
    #[serde(default)]
    pub skills: Vec<SkillRow>,
    /// `DictationSettingsPage`'s replacements, sorted by the spoken phrase.
    #[serde(default)]
    pub replacements: Vec<ReplacementRow>,
    /// `PronunciationsCard`'s entries, in `PronunciationStore` order.
    #[serde(default)]
    pub pronunciations: Vec<PronunciationRow>,
    /// `SystemCalendarRow`.
    #[serde(default)]
    pub calendar: CalendarRow,
    /// The cloud services with a saved key (`VoiceService.hasKey`), in `VoiceService.allCases` order.
    #[serde(default)]
    pub voice_keys: Vec<VoiceService>,
    /// `VoiceSettingsPage.engineRows`' voices for the current engine. Empty while the natural
    /// voice is not installed, while a cloud service has no key or its list is loading, and when
    /// no natural system voice is installed.
    #[serde(default)]
    pub voices: Vec<VoiceOption>,
    /// `RealtimeVoiceSection.keySaved`: the current realtime provider has a saved key.
    #[serde(default)]
    pub realtime_key_saved: bool,
    /// `BrainSettingsPage`'s "Screen control" status, `EnvironmentProbe.screenHealth().summary`,
    /// read on `RefreshSetupStates`; `None` until the first read, which Swift shows as "Checking…".
    #[serde(default)]
    pub screen_status: Option<String>,
}

/// One `VoiceOptionRow`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct VoiceOption {
    pub id: String,
    pub name: String,
    pub detail: Option<String>,
    pub selected: bool,
}

/// One `DictationSettingsPage` replacement: Perry types `replacement` when it hears `spoken`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct ReplacementRow {
    pub spoken: String,
    pub replacement: String,
}

/// One `Pronunciation`: Perry says `written` as `spoken`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct PronunciationRow {
    pub written: String,
    pub spoken: String,
}

/// `SystemCalendarRow`'s state, `asking` while `connect()` runs and the last connect error.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct CalendarRow {
    pub access: CalendarAccessState,
    pub asking: bool,
    pub failure: Option<String>,
}

/// `CalendarAccessState`, plus `Unavailable` where the system has no calendar service
/// (always on Windows, and on Linux without Evolution Data Server).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CalendarAccessState {
    NotAsked,
    Granted,
    Denied,
    #[default]
    Unavailable,
}

/// One `AppsSettingsPage` skill toggle (`AppSkill`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct SkillRow {
    /// `AppSkill.bundleID`, sent back in `SetSkillEnabled`.
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// One `YouSettingsPage` category switch.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct MemoryCategoryRow {
    /// `MemoryRecord.Category`'s raw value, sent back in `SetMemoryCategory`.
    pub category: String,
    pub title: String,
    pub enabled: bool,
}

/// One `YouSettingsPage.profileFields` row.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct ProfileFieldRow {
    pub field: String,
    pub value: String,
}

/// `YouSettingsPage`: what Perry remembers, the profile, import and erase.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct MemoryPage {
    pub enabled: bool,
    pub categories: Vec<MemoryCategoryRow>,
    /// Standing facts about the user first, then newest first.
    pub records: Vec<crate::state::home::MemoryRow>,
    /// `"<category title> · <until date or relative age>"`, one per record.
    pub record_notes: Vec<String>,
    pub profile: Vec<ProfileFieldRow>,
    /// `MemoryExtraction.importRequest`, for the Copy button.
    pub import_request: String,
    /// A brain is chosen or an on-device route exists.
    pub can_import: bool,
    pub importing: bool,
    pub import_result: Option<String>,
    /// `settingsErrorDialog`.
    pub error: Option<String>,
}
