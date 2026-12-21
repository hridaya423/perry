//! `PerryPreferences`: every per-user setting, its key and its fallback.
//! All preference reads and writes go through here, as on the Mac.

use perry_brain::setup_advisor::SetupPriority;
use perry_contract::state::settings::{PreferenceKey, Preferences};
use perry_platform::defaults::Defaults;
use serde_json::Value;

use crate::shortcuts::gesture::{Gesture, KeyboardSystem, ModifierSet, ShortcutDefaults};

/// How a preference value is stored. `encode` returning `None` removes the key.
pub trait PreferenceValue: Sized {
    fn decode(value: &Value) -> Option<Self>;
    fn encode(&self) -> Option<Value>;
}

impl PreferenceValue for bool {
    fn decode(value: &Value) -> Option<Self> {
        value.as_bool()
    }

    fn encode(&self) -> Option<Value> {
        Some(Value::Bool(*self))
    }
}

impl PreferenceValue for i64 {
    fn decode(value: &Value) -> Option<Self> {
        value.as_i64().or_else(|| value.as_f64().filter(|number| number.fract() == 0.0).map(|number| number as i64))
    }

    fn encode(&self) -> Option<Value> {
        Some(Value::from(*self))
    }
}

impl PreferenceValue for f64 {
    fn decode(value: &Value) -> Option<Self> {
        value.as_f64()
    }

    fn encode(&self) -> Option<Value> {
        Some(Value::from(*self))
    }
}

impl PreferenceValue for String {
    fn decode(value: &Value) -> Option<Self> {
        value.as_str().map(str::to_owned)
    }

    fn encode(&self) -> Option<Value> {
        Some(Value::String(self.clone()))
    }
}

/// `Data` preferences hold JSON.
impl PreferenceValue for Value {
    fn decode(value: &Value) -> Option<Self> {
        Some(value.clone())
    }

    fn encode(&self) -> Option<Value> {
        Some(self.clone())
    }
}

impl<T: PreferenceValue> PreferenceValue for Option<T> {
    fn decode(value: &Value) -> Option<Self> {
        T::decode(value).map(Some)
    }

    fn encode(&self) -> Option<Value> {
        self.as_ref().and_then(T::encode)
    }
}

impl PreferenceValue for Gesture {
    fn decode(value: &Value) -> Option<Self> {
        Gesture::from_raw(value.as_str()?)
    }

    fn encode(&self) -> Option<Value> {
        Some(Value::String(self.raw_value()))
    }
}

impl PreferenceValue for SetupPriority {
    fn decode(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "recommended" => Some(Self::Recommended),
            "quality" => Some(Self::Quality),
            "privacy" => Some(Self::Privacy),
            _ => None,
        }
    }

    fn encode(&self) -> Option<Value> {
        Some(Value::from(match self {
            Self::Recommended => "recommended",
            Self::Quality => "quality",
            Self::Privacy => "privacy",
        }))
    }
}

/// `@Preference`: a key with a fallback for a missing or unreadable value.
pub struct Preference<T> {
    pub key: &'static str,
    fallback: fn() -> T,
}

impl<T: PreferenceValue> Preference<T> {
    pub const fn new(key: &'static str, fallback: fn() -> T) -> Self {
        Self { key, fallback }
    }

    pub fn fallback(&self) -> T {
        (self.fallback)()
    }

    pub fn get(&self, defaults: &dyn Defaults) -> T {
        defaults.object(self.key).as_ref().and_then(T::decode).unwrap_or_else(self.fallback)
    }

    pub fn set(&self, defaults: &dyn Defaults, value: T) {
        match value.encode() {
            Some(value) => defaults.set_object(self.key, value),
            None => defaults.remove(self.key),
        }
    }

    pub fn reset(&self, defaults: &dyn Defaults) {
        defaults.remove(self.key);
    }
}

pub const SETTINGS_TAB: Preference<String> = Preference::new("perry.settings.tab", || "general".into());
pub const ONBOARDING_COMPLETED: Preference<bool> = Preference::new("perry.onboarding.completed", || false);
pub const ONBOARDING_BEAT: Preference<Option<String>> = Preference::new("perry.onboarding.beat", || None);
pub const ONBOARDING_DISMISSED: Preference<bool> = Preference::new("perry.onboarding.dismissed", || false);
/// The wake gesture Perry last opened Settings for because it could not be registered.
pub const WAKE_FAILURE_SHOWN: Preference<Option<String>> = Preference::new("perry.wake.failureShown", || None);
pub const OPEN_AT_LOGIN: Preference<bool> = Preference::new("perry.onboarding.openAtLogin", || true);
pub const PAUSE_HINT_USES: Preference<i64> = Preference::new("perry.voice.pauseHintUses", || 0);
pub const NOTCH_STATUS_ENABLED: Preference<bool> = Preference::new("perry.notchStatus.enabled", || true);
pub const NOTCH_HOVER_PEEK: Preference<bool> = Preference::new("perry.notch.hoverPeek", || true);
pub const SOUNDS_ENABLED: Preference<bool> = Preference::new("perry.sounds.enabled", || true);
pub const LAST_SEEN_VERSION: Preference<Option<String>> = Preference::new("perry.lastSeenVersion", || None);
pub const ROUTINE_OFFERED: Preference<bool> = Preference::new("perry.routine.offered", || false);
pub const WAKE_WORD_ENABLED: Preference<bool> = Preference::new("perry.wakeWord.enabled", || false);
pub const TYPE_GESTURE: Preference<Gesture> = Preference::new("perry.gesture.type", || Gesture::DEFAULT_TYPE);
pub const STORED_DICTATE_GESTURE: Preference<Option<String>> = Preference::new("perry.gesture.dictate", || None);
pub const STORED_WAKE_GESTURE: Preference<Option<String>> = Preference::new("perry.gesture.wake", || None);
pub const LEGACY_PTT_SHORTCUT: Preference<Option<String>> = Preference::new("perry.ptt.shortcut", || None);
pub const LEGACY_WAKE_SHORTCUT: Preference<Option<String>> = Preference::new("perry.wakeShortcut", || None);
pub const MODEL_CHOICE: Preference<String> = Preference::new("perry.brain.modelChoice", || "chatGPT".into());
pub const MODEL_PROFILES: Preference<Option<Value>> = Preference::new("perry.brain.profiles", || None);
pub const ACTIVE_MODEL_PROFILE: Preference<Option<String>> = Preference::new("perry.brain.activeProfile", || None);
pub const ACP_AGENT: Preference<Option<Value>> = Preference::new("perry.brain.acpAgent", || None);
pub const CLAUDE_CODE_MODEL: Preference<Option<String>> = Preference::new("perry.brain.claudeCodeModel", || None);
pub const CHAT_GPT_MODEL: Preference<Option<String>> = Preference::new("perry.brain.chatGPTModel", || None);
pub const BYOK_VISION_ENDPOINT: Preference<Option<String>> = Preference::new("perry.byok.vision.endpoint", || None);
pub const BYOK_VISION_MODEL: Preference<Option<String>> = Preference::new("perry.byok.vision.model", || None);
pub const LOCAL_MEMORY_BUDGET: Preference<String> = Preference::new("perry.local.memoryBudget", || "nothing".into());
pub const LOCAL_CLOUD_FALLBACK: Preference<String> = Preference::new("perry.local.cloudFallback", || "ask".into());
pub const LOCAL_MODEL: Preference<Option<String>> = Preference::new("perry.local.model", || None);
pub const SPEECH_OUTPUT_ENABLED: Preference<bool> = Preference::new("perry.speech.outputEnabled", || true);
pub const SPEECH_RATE: Preference<f64> = Preference::new("perry.speech.rate", || 1.0);
pub const SPEECH_VOICE_IDENTIFIER: Preference<Option<String>> =
    Preference::new("perry.speech.voiceIdentifier", || None);
pub const SPEECH_ENGINE: Preference<String> = Preference::new("perry.speech.engine", String::new);
pub const SETUP_PRIORITY: Preference<SetupPriority> =
    Preference::new("perry.setup.priority", || SetupPriority::Recommended);
pub const HIDE_PERSONAL_DETAILS: Preference<bool> = Preference::new("perry.privacy.hidePersonalDetails", || false);
pub const DICTATION_LANGUAGE: Preference<String> = Preference::new("perry.dictation.language", || "automatic".into());
pub const DICTATION_INPUT_DEVICE_ID: Preference<Option<i64>> =
    Preference::new("perry.dictation.inputDeviceID", || None);
pub const TALK_GESTURE: Preference<Gesture> = Preference::new("perry.gesture.talk", || Gesture::DEFAULT_TALK);
pub const REALTIME_VOICE_PROVIDER: Preference<Option<String>> =
    Preference::new("perry.realtimeVoice.provider", || None);
pub const REALTIME_VOICE_ENDPOINT: Preference<Option<String>> =
    Preference::new("perry.realtimeVoice.endpoint", || None);
pub const REALTIME_VOICE_MODEL: Preference<Option<String>> = Preference::new("perry.realtimeVoice.model", || None);
pub const REALTIME_VOICE_VOICE: Preference<String> = Preference::new("perry.realtimeVoice.voice", || "marin".into());
pub const REALTIME_VOICE_SPEED: Preference<f64> = Preference::new("perry.realtimeVoice.speed", || 1.0);
pub const REALTIME_VOICE_INSTRUCTIONS: Preference<String> = Preference::new("perry.realtimeVoice.instructions", || {
    "You are Perry, a concise and helpful desktop voice assistant. Speak naturally and keep replies short unless the user asks for detail.".into()
});
pub const REALTIME_VOICE_PROTOCOL: Preference<String> =
    Preference::new("perry.realtimeVoice.protocol", || "automatic".into());
pub const WORKSPACE_ROOT: Preference<Option<String>> = Preference::new("perry.workspace.root", || None);

/// `WorkspaceScope.root`: the chosen work folder, else `PerryDemo` in the home folder.
pub fn workspace_scope_root(defaults: &dyn Defaults, home: &std::path::Path) -> std::path::PathBuf {
    WORKSPACE_ROOT
        .get(defaults)
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join("PerryDemo"))
}
pub const SUGGESTIONS_ENABLED: Preference<bool> = Preference::new("perry.suggestions.enabled", || false);
pub const SUGGESTIONS_LAST_RUN_DAY: Preference<f64> = Preference::new("perry.suggestions.lastRunDay", || 0.0);
pub const SUGGESTIONS_IGNORED_DAYS: Preference<i64> = Preference::new("perry.suggestions.ignoredDays", || 0);
pub const SUGGESTIONS_PENDING: Preference<Option<Value>> = Preference::new("perry.suggestions.pending", || None);
/// `PerryBundleConfig.userVoiceResponseCaptionOpacityDefaultsKey`.
pub const VOICE_RESPONSE_CAPTION_OPACITY: Preference<f64> = Preference::new("perry.captionOpacity.default", || 0.9);

pub const REMOTE_WRITES_KEY_PREFIX: &str = "perry.remote.writes.";
pub const OAUTH_STATE_KEY_PREFIX: &str = "perry.oauth.";
pub const ALL_KEYS_PREFIX: &str = "perry.";

pub fn remote_writes_key(id: &str) -> String {
    format!("{REMOTE_WRITES_KEY_PREFIX}{id}")
}

fn chord(members: &[ModifierSet], key: u16) -> Gesture {
    Gesture::Chord(ModifierSet::of(members), key)
}

fn migrated(
    defaults: &dyn Defaults,
    stored: &Preference<Option<String>>,
    old: &Preference<Option<String>>,
    fallback: Gesture,
    legacy: &[(&str, Gesture)],
) -> Gesture {
    if let Some(saved) = stored.get(defaults).as_deref().and_then(Gesture::from_raw) {
        return saved;
    }
    let Some(gesture) =
        old.get(defaults).and_then(|value| legacy.iter().find(|(name, _)| *name == value).map(|(_, gesture)| *gesture))
    else {
        return fallback;
    };
    stored.set(defaults, Some(gesture.raw_value()));
    old.set(defaults, None);
    gesture
}

fn desktop_defaults() -> Option<ShortcutDefaults> {
    let system = KeyboardSystem::current();
    let here = system.defaults_here();
    (here != system.defaults()).then_some(here)
}

/// `PerryPreferences.dictateGesture`, migrating the legacy push-to-talk setting once.
pub fn dictate_gesture(defaults: &dyn Defaults) -> Gesture {
    use ModifierSet as M;
    migrated(
        defaults,
        &STORED_DICTATE_GESTURE,
        &LEGACY_PTT_SHORTCUT,
        desktop_defaults().map_or(Gesture::DEFAULT_DICTATE, |here| here.dictate),
        &[
            ("functionHold", Gesture::Hold(M::FUNCTION)),
            ("optionCommandSpace", chord(&[M::OPTION, M::COMMAND], 49)),
            ("capsLockDoubleTap", Gesture::DoubleTap(M::CAPS_LOCK)),
            ("controlOptionCommandHold", Gesture::Hold(M::of(&[M::CONTROL, M::OPTION, M::COMMAND]))),
        ],
    )
}

pub fn set_dictate_gesture(defaults: &dyn Defaults, gesture: Gesture) {
    STORED_DICTATE_GESTURE.set(defaults, Some(gesture.raw_value()));
}

/// `PerryPreferences.wakeGesture`, migrating the legacy wake shortcut once.
pub fn wake_gesture(defaults: &dyn Defaults) -> Gesture {
    use ModifierSet as M;
    let here = KeyboardSystem::current().defaults_here();
    let fallback = if dictate_gesture(defaults) != here.wake { here.wake } else { Gesture::DEFAULT_WAKE };
    migrated(
        defaults,
        &STORED_WAKE_GESTURE,
        &LEGACY_WAKE_SHORTCUT,
        fallback,
        &[
            ("optionCommandP", chord(&[M::OPTION, M::COMMAND], 35)),
            ("optionCommandO", chord(&[M::OPTION, M::COMMAND], 31)),
            ("controlCommandP", chord(&[M::CONTROL, M::COMMAND], 35)),
            ("controlCommandO", chord(&[M::CONTROL, M::COMMAND], 31)),
        ],
    )
}

pub fn set_wake_gesture(defaults: &dyn Defaults, gesture: Gesture) {
    STORED_WAKE_GESTURE.set(defaults, Some(gesture.raw_value()));
}

/// Every preference's current value, for the `settings` slice.
pub fn snapshot(defaults: &dyn Defaults) -> Preferences {
    Preferences {
        settings_tab: SETTINGS_TAB.get(defaults),
        onboarding_completed: ONBOARDING_COMPLETED.get(defaults),
        onboarding_beat: ONBOARDING_BEAT.get(defaults),
        onboarding_dismissed: ONBOARDING_DISMISSED.get(defaults),
        open_at_login: OPEN_AT_LOGIN.get(defaults),
        pause_hint_uses: PAUSE_HINT_USES.get(defaults),
        notch_status_enabled: NOTCH_STATUS_ENABLED.get(defaults),
        notch_hover_peek: NOTCH_HOVER_PEEK.get(defaults),
        sounds_enabled: SOUNDS_ENABLED.get(defaults),
        last_seen_version: LAST_SEEN_VERSION.get(defaults),
        routine_offered: ROUTINE_OFFERED.get(defaults),
        wake_word_enabled: WAKE_WORD_ENABLED.get(defaults),
        type_gesture: TYPE_GESTURE.get(defaults).raw_value(),
        dictate_gesture: dictate_gesture(defaults).raw_value(),
        wake_gesture: wake_gesture(defaults).raw_value(),
        talk_gesture: TALK_GESTURE.get(defaults).raw_value(),
        model_choice: MODEL_CHOICE.get(defaults),
        model_profiles: MODEL_PROFILES.get(defaults),
        active_model_profile: ACTIVE_MODEL_PROFILE.get(defaults),
        acp_agent: ACP_AGENT.get(defaults),
        claude_code_model: CLAUDE_CODE_MODEL.get(defaults),
        chat_gpt_model: CHAT_GPT_MODEL.get(defaults),
        byok_vision_endpoint: BYOK_VISION_ENDPOINT.get(defaults),
        byok_vision_model: BYOK_VISION_MODEL.get(defaults),
        local_memory_budget: LOCAL_MEMORY_BUDGET.get(defaults),
        local_cloud_fallback: LOCAL_CLOUD_FALLBACK.get(defaults),
        local_model: LOCAL_MODEL.get(defaults),
        speech_output_enabled: SPEECH_OUTPUT_ENABLED.get(defaults),
        speech_rate: SPEECH_RATE.get(defaults),
        speech_voice_identifier: SPEECH_VOICE_IDENTIFIER.get(defaults),
        speech_engine: SPEECH_ENGINE.get(defaults),
        setup_priority: SETUP_PRIORITY
            .get(defaults)
            .encode()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default(),
        hide_personal_details: HIDE_PERSONAL_DETAILS.get(defaults),
        dictation_language: DICTATION_LANGUAGE.get(defaults),
        dictation_input_device_id: DICTATION_INPUT_DEVICE_ID.get(defaults),
        realtime_voice_provider: REALTIME_VOICE_PROVIDER.get(defaults),
        realtime_voice_endpoint: REALTIME_VOICE_ENDPOINT.get(defaults),
        realtime_voice_model: REALTIME_VOICE_MODEL.get(defaults),
        realtime_voice_voice: REALTIME_VOICE_VOICE.get(defaults),
        realtime_voice_speed: REALTIME_VOICE_SPEED.get(defaults),
        realtime_voice_instructions: REALTIME_VOICE_INSTRUCTIONS.get(defaults),
        realtime_voice_protocol: REALTIME_VOICE_PROTOCOL.get(defaults),
        workspace_root: WORKSPACE_ROOT.get(defaults),
        suggestions_enabled: SUGGESTIONS_ENABLED.get(defaults),
        suggestions_last_run_day: SUGGESTIONS_LAST_RUN_DAY.get(defaults),
        suggestions_ignored_days: SUGGESTIONS_IGNORED_DAYS.get(defaults),
        suggestions_pending: SUGGESTIONS_PENDING.get(defaults),
        voice_response_caption_opacity: VOICE_RESPONSE_CAPTION_OPACITY.get(defaults),
    }
}

/// The defaults key of `key`, as `PreferenceKey` serializes it.
pub fn key_name(key: PreferenceKey) -> String {
    match serde_json::to_value(key) {
        Ok(Value::String(name)) => name,
        _ => unreachable!("PreferenceKey serializes as a string"),
    }
}

fn store<T: PreferenceValue>(defaults: &dyn Defaults, preference: &Preference<T>, value: &Value) -> Result<(), String> {
    if value.is_null() {
        preference.reset(defaults);
        return Ok(());
    }
    let decoded = T::decode(value).ok_or_else(|| format!("{} cannot hold {value}", preference.key))?;
    preference.set(defaults, decoded);
    Ok(())
}

/// `SetPreference`: stores `value` under `key` after checking its type. `null` resets the key.
pub fn set(defaults: &dyn Defaults, key: PreferenceKey, value: &Value) -> Result<(), String> {
    use PreferenceKey as K;
    match key {
        K::SettingsTab => store(defaults, &SETTINGS_TAB, value),
        K::OnboardingCompleted => store(defaults, &ONBOARDING_COMPLETED, value),
        K::OnboardingBeat => store(defaults, &ONBOARDING_BEAT, value),
        K::OnboardingDismissed => store(defaults, &ONBOARDING_DISMISSED, value),
        K::OpenAtLogin => store(defaults, &OPEN_AT_LOGIN, value),
        K::PauseHintUses => store(defaults, &PAUSE_HINT_USES, value),
        K::NotchStatusEnabled => store(defaults, &NOTCH_STATUS_ENABLED, value),
        K::NotchHoverPeek => store(defaults, &NOTCH_HOVER_PEEK, value),
        K::SoundsEnabled => store(defaults, &SOUNDS_ENABLED, value),
        K::LastSeenVersion => store(defaults, &LAST_SEEN_VERSION, value),
        K::RoutineOffered => store(defaults, &ROUTINE_OFFERED, value),
        K::WakeWordEnabled => store(defaults, &WAKE_WORD_ENABLED, value),
        K::TypeGesture => store(defaults, &TYPE_GESTURE, value),
        K::DictateGesture => store(defaults, &STORED_DICTATE_GESTURE, value),
        K::WakeGesture => store(defaults, &STORED_WAKE_GESTURE, value),
        K::LegacyPttShortcut => store(defaults, &LEGACY_PTT_SHORTCUT, value),
        K::LegacyWakeShortcut => store(defaults, &LEGACY_WAKE_SHORTCUT, value),
        K::ModelChoice => store(defaults, &MODEL_CHOICE, value),
        K::ModelProfiles => store(defaults, &MODEL_PROFILES, value),
        K::ActiveModelProfile => store(defaults, &ACTIVE_MODEL_PROFILE, value),
        K::AcpAgent => store(defaults, &ACP_AGENT, value),
        K::ClaudeCodeModel => store(defaults, &CLAUDE_CODE_MODEL, value),
        K::ChatGptModel => store(defaults, &CHAT_GPT_MODEL, value),
        K::ByokVisionEndpoint => store(defaults, &BYOK_VISION_ENDPOINT, value),
        K::ByokVisionModel => store(defaults, &BYOK_VISION_MODEL, value),
        K::LocalMemoryBudget => store(defaults, &LOCAL_MEMORY_BUDGET, value),
        K::LocalCloudFallback => store(defaults, &LOCAL_CLOUD_FALLBACK, value),
        K::LocalModel => store(defaults, &LOCAL_MODEL, value),
        K::SpeechOutputEnabled => store(defaults, &SPEECH_OUTPUT_ENABLED, value),
        K::SpeechRate => store(defaults, &SPEECH_RATE, value),
        K::SpeechVoiceIdentifier => store(defaults, &SPEECH_VOICE_IDENTIFIER, value),
        K::SpeechEngine => store(defaults, &SPEECH_ENGINE, value),
        K::SetupPriority => store(defaults, &SETUP_PRIORITY, value),
        K::HidePersonalDetails => store(defaults, &HIDE_PERSONAL_DETAILS, value),
        K::DictationLanguage => store(defaults, &DICTATION_LANGUAGE, value),
        K::DictationInputDeviceId => store(defaults, &DICTATION_INPUT_DEVICE_ID, value),
        K::TalkGesture => store(defaults, &TALK_GESTURE, value),
        K::RealtimeVoiceProvider => store(defaults, &REALTIME_VOICE_PROVIDER, value),
        K::RealtimeVoiceEndpoint => store(defaults, &REALTIME_VOICE_ENDPOINT, value),
        K::RealtimeVoiceModel => store(defaults, &REALTIME_VOICE_MODEL, value),
        K::RealtimeVoiceVoice => store(defaults, &REALTIME_VOICE_VOICE, value),
        K::RealtimeVoiceSpeed => store(defaults, &REALTIME_VOICE_SPEED, value),
        K::RealtimeVoiceInstructions => store(defaults, &REALTIME_VOICE_INSTRUCTIONS, value),
        K::RealtimeVoiceProtocol => store(defaults, &REALTIME_VOICE_PROTOCOL, value),
        K::WorkspaceRoot => store(defaults, &WORKSPACE_ROOT, value),
        K::SuggestionsEnabled => store(defaults, &SUGGESTIONS_ENABLED, value),
        K::SuggestionsLastRunDay => store(defaults, &SUGGESTIONS_LAST_RUN_DAY, value),
        K::SuggestionsIgnoredDays => store(defaults, &SUGGESTIONS_IGNORED_DAYS, value),
        K::SuggestionsPending => store(defaults, &SUGGESTIONS_PENDING, value),
        K::VoiceResponseCaptionOpacity => store(defaults, &VOICE_RESPONSE_CAPTION_OPACITY, value),
    }
}
