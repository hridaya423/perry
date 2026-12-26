//! `App/Voice/SpeechOutput.swift`: what Perry says, through which voice, and
//! what happens when the speaker is muted. `shut_up` and a new dictation stop
//! speech at once.

use std::rc::Rc;

use perry_brain::talk::pronunciation::PronunciationStore;
use perry_brain::talk::speech_text::SpeechTextStream;
use perry_core::PersistenceError;
use perry_core::voice_configuration::{
    DictationLanguageMode, DictationPreferences, Dictionary, SpeechPreferences, VoiceDictionaryStore,
};
use perry_overlay::state::VoicePhase;
use perry_platform::defaults::Defaults;
use perry_platform::notifier::Notification;
use perry_platform::text_to_speech::Voice;
use perry_voice::language::language_code;
use perry_voice::realtime::models::RealtimeVoiceSessionState;
use perry_voice::tts::kokoro::{self, KokoroVoice};
use perry_voice::tts::neural::{self, CloudVoice, NeuralVoice, SpeechEngineChoice};
use perry_voice::tts::system::{SystemVoice, speaking_voice};
use serde_json::Value;

use super::controller::{VoiceController, now};
use crate::preferences;

/// `VoiceController.SpeechRoute`.
pub enum SpeechRoute {
    System(Voice),
    Neural(Box<dyn NeuralVoice>),
    Silent,
}

impl std::fmt::Debug for SpeechRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System(voice) => f.debug_tuple("System").field(voice).finish(),
            Self::Neural(_) => f.write_str("Neural"),
            Self::Silent => f.write_str("Silent"),
        }
    }
}

/// `currentSpeechPreferences(defaults:)`.
pub fn current_speech_preferences(defaults: &dyn Defaults) -> SpeechPreferences {
    let enabled =
        defaults.object(preferences::SPEECH_OUTPUT_ENABLED.key).and_then(|value| value.as_bool()).unwrap_or(true);
    let rate = defaults.object(preferences::SPEECH_RATE.key).and_then(|value| value.as_f64()).unwrap_or(1.0);
    let voice = match defaults.object(preferences::SPEECH_VOICE_IDENTIFIER.key) {
        Some(Value::String(voice)) => Some(voice),
        _ => None,
    };
    SpeechPreferences::new(enabled, rate, voice)
}

/// `saveSpeechPreferences(_:defaults:)`.
pub fn save_speech_preferences(preferences_to_save: &SpeechPreferences, defaults: &dyn Defaults) {
    defaults.set_object(preferences::SPEECH_OUTPUT_ENABLED.key, Value::Bool(preferences_to_save.output_enabled));
    defaults.set_object(preferences::SPEECH_RATE.key, serde_json::json!(preferences_to_save.rate_multiplier));
    match &preferences_to_save.voice_identifier {
        Some(voice) => defaults.set_object(preferences::SPEECH_VOICE_IDENTIFIER.key, Value::String(voice.clone())),
        None => defaults.remove(preferences::SPEECH_VOICE_IDENTIFIER.key),
    }
}

/// `SpeechEngineChoice.current`.
pub fn current_engine(defaults: &dyn Defaults) -> SpeechEngineChoice {
    SpeechEngineChoice::from_raw(&preferences::SPEECH_ENGINE.get(defaults)).unwrap_or(SpeechEngineChoice::System)
}

impl VoiceController {
    /// `speakingVoice(for:)`: the chosen natural voice, else the best one for the language.
    pub fn speaking_voice(&self, language_identifier: Option<&str>) -> Option<Voice> {
        let environment = &self.inner.environment;
        let speech = current_speech_preferences(environment.defaults.as_ref());
        let language = language_identifier.and_then(language_code).unwrap_or_else(|| "en".into());
        speaking_voice(
            &environment.system_speech.voices(),
            speech.voice_identifier.as_deref(),
            &language,
            environment.region.as_deref(),
        )
    }

    /// `speechRoute(for:engine:voiceID:defaults:)`.
    pub fn speech_route(
        &self,
        language_identifier: Option<&str>,
        engine: SpeechEngineChoice,
        voice_id: Option<&str>,
    ) -> SpeechRoute {
        let environment = &self.inner.environment;
        let rate = current_speech_preferences(environment.defaults.as_ref()).rate_multiplier;
        match engine {
            SpeechEngineChoice::Cloud(service) => {
                if let Some(key) = neural::stored_key(service, &environment.keychain) {
                    let voice = voice_id
                        .map(str::to_owned)
                        .or_else(|| match environment.defaults.object(&neural::voice_preference_key(service)) {
                            Some(Value::String(voice)) => Some(voice),
                            _ => None,
                        })
                        .unwrap_or_else(|| neural::default_voice(service).id);
                    return SpeechRoute::Neural(Box::new(CloudVoice::new(service, voice, key, rate)));
                }
            }
            SpeechEngineChoice::Kokoro => {
                if let Some(setup) = &environment.kokoro
                    && kokoro::is_installed(setup.file_system.as_ref(), &setup.models)
                    && !setup.helper.crashed()
                {
                    let voice = voice_id.map(str::to_owned).unwrap_or_else(|| {
                        match environment.defaults.object(kokoro::VOICE_PREFERENCE_KEY) {
                            Some(Value::String(voice)) => voice,
                            _ => kokoro::DEFAULT_VOICE.into(),
                        }
                    });
                    return SpeechRoute::Neural(Box::new(KokoroVoice {
                        voice,
                        speed: rate,
                        helper: setup.helper.clone(),
                    }));
                }
            }
            SpeechEngineChoice::System => {}
        }
        self.speaking_voice(language_identifier).map_or(SpeechRoute::Silent, SpeechRoute::System)
    }

    pub fn current_dictation_preferences(&self) -> Result<DictationPreferences, PersistenceError> {
        let defaults = self.inner.environment.defaults.as_ref();
        let raw = preferences::DICTATION_LANGUAGE.get(defaults);
        let language = if !raw.is_empty() && raw != "automatic" {
            DictationLanguageMode::Fixed { identifier: raw }
        } else {
            DictationLanguageMode::Automatic
        };
        let support = self.inner.environment.support_directory.as_deref();
        let dictionary = VoiceDictionaryStore::new(support).entries()?;
        let pronunciations = PronunciationStore::new(support).entries();
        let words = dictionary
            .keys()
            .chain(dictionary.values())
            .cloned()
            .chain(pronunciations.into_iter().map(|entry| entry.written));
        let device = preferences::DICTATION_INPUT_DEVICE_ID.get(defaults).map(|id| id as u32);
        Ok(DictationPreferences::new(language, words.collect::<Vec<_>>(), device))
    }

    pub fn update_speech_preferences(&self, speech: &SpeechPreferences) {
        save_speech_preferences(speech, self.inner.environment.defaults.as_ref());
    }

    pub fn update_dictation_preferences(&self, dictation: &DictationPreferences) {
        let defaults = self.inner.environment.defaults.as_ref();
        let language = match &dictation.language {
            DictationLanguageMode::Automatic => "automatic".to_owned(),
            DictationLanguageMode::Fixed { identifier } => identifier.clone(),
        };
        preferences::DICTATION_LANGUAGE.set(defaults, language);
        preferences::DICTATION_INPUT_DEVICE_ID.set(defaults, dictation.input_device_id.map(i64::from));
        self.inner.dictation.configure(dictation);
    }

    pub fn voice_dictionary_entries(&self) -> Result<Dictionary, PersistenceError> {
        VoiceDictionaryStore::new(self.inner.environment.support_directory.as_deref()).entries()
    }

    pub fn save_voice_dictionary_entry(&self, spoken: &str, replacement: &str) -> Result<(), PersistenceError> {
        VoiceDictionaryStore::new(self.inner.environment.support_directory.as_deref()).set(spoken, replacement)
    }

    pub fn remove_voice_dictionary_entry(&self, spoken: &str) -> Result<(), PersistenceError> {
        VoiceDictionaryStore::new(self.inner.environment.support_directory.as_deref()).remove(spoken)
    }

    pub fn is_speaking(&self) -> bool {
        self.inner.system_speech.is_speaking() || self.inner.neural_speech.is_speaking()
    }

    /// `shutUp()`: Stop, or the user started talking.
    pub fn shut_up(&self) {
        self.stop_speech();
        self.inner.state.borrow_mut().current_speech_text = None;
    }

    /// `stopSpeech(at:)`. Both boundaries stop at once: the platform voices
    /// have no word boundary to wait for.
    pub fn stop_speech(&self) {
        self.inner.system_speech.stop();
        self.inner.neural_speech.stop();
        self.inner.state.borrow_mut().speech_stream = SpeechTextStream::new();
    }

    pub(super) fn wire_speech_players(&self) {
        let weak = Rc::downgrade(&self.inner);
        self.inner.neural_speech.set_on_idle(move || {
            if let Some(inner) = weak.upgrade() {
                VoiceController { inner }.speech_finished();
            }
        });
        let weak = Rc::downgrade(&self.inner);
        self.inner.neural_speech.set_on_error(move |message| {
            if let Some(inner) = weak.upgrade() {
                VoiceController { inner }.status(&message);
            }
        });
        let weak = Rc::downgrade(&self.inner);
        self.inner.neural_speech.set_on_failure(move |text| {
            if let Some(inner) = weak.upgrade() {
                VoiceController { inner }.speak_with_system_voice(&text);
            }
        });
        let weak = Rc::downgrade(&self.inner);
        self.inner.system_speech.set_on_idle(move || {
            if let Some(inner) = weak.upgrade() {
                VoiceController { inner }.speech_finished();
            }
        });
    }

    /// `neuralSpeechFinished()` and the synthesizer's `didFinish`.
    fn speech_finished(&self) {
        let dictating = self.inner.dictation.is_running();
        let mut overlay = self.inner.overlay.borrow_mut();
        if !dictating {
            overlay.voice_state = VoicePhase::Idle;
        }
        overlay.expire_task_bubble(1.5, now());
    }

    /// Loading the local voice ahead of need takes about 650 MB, too much to spend on a guess
    /// when there is under 8 GB of RAM or under 2 GiB of it free.
    fn has_room_for_kokoro(&self) -> bool {
        self.inner.environment.kokoro.as_ref().is_some_and(|kokoro| {
            kokoro.machine.total_memory() >= 8_000_000_000
                && kokoro.machine.available_memory().is_none_or(|free| free >= 2 << 30)
        })
    }

    /// `warmSpeechForExpectedReply()`: loads the chosen voice while the user is still talking.
    pub fn warm_speech_for_expected_reply(&self) {
        if self.realtime_voice_session().is_some_and(|session| {
            matches!(
                session.state(),
                RealtimeVoiceSessionState::Connecting
                    | RealtimeVoiceSessionState::Listening
                    | RealtimeVoiceSessionState::Responding
            )
        }) {
            return;
        }
        let defaults = self.inner.environment.defaults.as_ref();
        let speech = current_speech_preferences(defaults);
        let route = (self.inner.output_route.borrow())();
        if !speech.output_enabled || !route.available || route.muted {
            return;
        }
        let language = self.inner.state.borrow().last_dictation_language_identifier.clone();
        match self.speech_route(language.as_deref(), current_engine(defaults), None) {
            SpeechRoute::Neural(voice) => {
                if current_engine(defaults) != SpeechEngineChoice::Kokoro || self.has_room_for_kokoro() {
                    voice.warm();
                }
            }
            SpeechRoute::System(voice) => SystemVoice {
                engine: self.inner.environment.system_speech.clone(),
                voice: voice.id,
                rate: speech.rate_multiplier,
            }
            .warm(),
            SpeechRoute::Silent => {}
        }
    }

    /// `enqueueSpeech(_:)`: one more sentence of a reply that is already playing.
    pub fn enqueue_speech(&self, text: &str) {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return;
        }
        let speech = current_speech_preferences(self.inner.environment.defaults.as_ref());
        if !speech.output_enabled {
            return;
        }
        self.show_bubble(cleaned);
        let route = (self.inner.output_route.borrow())();
        if !route.available || route.muted {
            self.inner.state.borrow_mut().current_speech_text = None;
            self.set_voice(VoicePhase::Idle, None);
            self.status(if route.available { "Audio output is muted." } else { "No audio output is available." });
            return;
        }
        if !self.is_speaking() {
            self.inner.state.borrow_mut().speech_stream = SpeechTextStream::new();
        }
        let language = self.inner.state.borrow().last_dictation_language_identifier.clone();
        let engine = current_engine(self.inner.environment.defaults.as_ref());
        self.play(cleaned, self.speech_route(language.as_deref(), engine, None), speech.rate_multiplier);
    }

    /// `speak(_:copiesReplyWhenMuted:)`: replaces whatever is playing.
    pub fn speak(&self, text: &str, copies_reply_when_muted: bool) {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return;
        }
        let speech = current_speech_preferences(self.inner.environment.defaults.as_ref());
        self.show_bubble(cleaned);
        if !speech.output_enabled {
            self.inner.state.borrow_mut().current_speech_text = None;
            self.set_voice(VoicePhase::Idle, None);
            return;
        }
        let route = (self.inner.output_route.borrow())();
        if !route.available || route.muted {
            if copies_reply_when_muted {
                self.copy_reply_to_clipboard(
                    cleaned,
                    if route.available {
                        "Audio output is muted; the reply is on your clipboard."
                    } else {
                        "No audio output is available; the reply is on your clipboard."
                    },
                );
            } else {
                self.inner.state.borrow_mut().current_speech_text = None;
                self.status(if route.available { "Audio output is muted." } else { "No audio output is available." });
            }
            return;
        }
        self.stop_speech();
        self.inner.state.borrow_mut().current_speech_text = Some(cleaned.to_owned());
        let language = self.inner.state.borrow().last_dictation_language_identifier.clone();
        let engine = current_engine(self.inner.environment.defaults.as_ref());
        self.play(cleaned, self.speech_route(language.as_deref(), engine, None), speech.rate_multiplier);
    }

    fn show_bubble(&self, text: &str) {
        let mut overlay = self.inner.overlay.borrow_mut();
        if overlay.panel_screen_frame.is_none() {
            overlay.set_task_bubble_text(Some(text.to_owned()));
        }
    }

    fn respelled(&self, text: &str) -> String {
        let entries = PronunciationStore::new(self.inner.environment.support_directory.as_deref()).entries();
        PronunciationStore::respell(text, &entries)
    }

    fn play(&self, text: &str, route: SpeechRoute, rate: f64) {
        match route {
            SpeechRoute::System(voice) => {
                let next = self.inner.state.borrow_mut().speech_stream.next(text, false);
                let spoken = self.respelled(&next);
                if spoken.is_empty() {
                    return;
                }
                self.set_voice(VoicePhase::Responding, None);
                self.speak_with_system(&spoken, voice, rate);
            }
            SpeechRoute::Neural(voice) => {
                let next = self.inner.state.borrow_mut().speech_stream.next(text, voice.spells_numbers());
                let spoken = self.respelled(&next);
                if spoken.is_empty() {
                    return;
                }
                self.set_voice(VoicePhase::Responding, None);
                self.inner.neural_speech.enqueue(&spoken, voice.as_ref());
            }
            SpeechRoute::Silent => {
                self.set_voice(VoicePhase::Idle, None);
                if self.fresh_status() {
                    return;
                }
                let downloading = self.inner.environment.kokoro.as_ref().is_some_and(|setup| setup.downloading.get());
                self.status(if downloading {
                    "My voice is still downloading, so this reply is in text."
                } else {
                    "Perry has no natural voice yet, so replies stay in text. Choose one in Settings > Voice."
                });
            }
        }
    }

    /// `speakWithSystemVoice(_:)`: a sentence the neural voice could not say.
    pub fn speak_with_system_voice(&self, text: &str) {
        let language = self.inner.state.borrow().last_dictation_language_identifier.clone();
        let Some(voice) = self.speaking_voice(language.as_deref()) else { return };
        let rate = current_speech_preferences(self.inner.environment.defaults.as_ref()).rate_multiplier;
        self.speak_with_system(text, voice, rate);
    }

    fn speak_with_system(&self, text: &str, voice: Voice, rate: f64) {
        let system = SystemVoice { engine: self.inner.environment.system_speech.clone(), voice: voice.id, rate };
        self.inner.system_speech.enqueue(text, &system);
    }

    pub fn deliver_voice_reply(&self, text: &str) {
        self.deliver(text, false);
    }

    pub fn deliver_answer(&self, text: &str) {
        self.deliver(text, true);
    }

    fn deliver(&self, text: &str, copies_when_muted: bool) {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return;
        }
        if let Some(session) = self.realtime_voice_session()
            && matches!(
                session.state(),
                RealtimeVoiceSessionState::Connecting
                    | RealtimeVoiceSessionState::Listening
                    | RealtimeVoiceSessionState::Responding
            )
        {
            session.speak_text(cleaned, false);
            return;
        }
        self.speak(cleaned, copies_when_muted);
    }

    /// `preview(_:engine:voiceID:)`, from Settings.
    pub fn preview(&self, text: &str, engine: SpeechEngineChoice, voice_id: Option<&str>) {
        let route = (self.inner.output_route.borrow())();
        if !route.available || route.muted {
            self.status("Audio output is unavailable. Turn the sound on to hear the voice.");
            return;
        }
        self.stop_speech();
        let rate = current_speech_preferences(self.inner.environment.defaults.as_ref()).rate_multiplier;
        self.play(text, self.speech_route(None, engine, voice_id), rate);
    }

    pub fn preview_speech_voice(&self, voice: Voice) {
        let route = (self.inner.output_route.borrow())();
        if !route.available || route.muted {
            self.status("Audio output is unavailable; choose a voice after reconnecting it.");
            return;
        }
        self.inner.system_speech.stop();
        let rate = current_speech_preferences(self.inner.environment.defaults.as_ref()).rate_multiplier;
        self.speak_with_system("This is Perry's voice.", voice, rate);
    }

    /// `copyReplyToClipboard(_:status:)`.
    pub fn copy_reply_to_clipboard(&self, text: &str, status: &str) {
        self.inner.system_speech.stop();
        self.inner.state.borrow_mut().current_speech_text = None;
        self.inner.environment.clipboard.set_text(text);
        self.status(status);
        let _ = self.inner.environment.notifier.post(Notification {
            id: uuid::Uuid::new_v4().to_string(),
            title: "Perry reply copied".into(),
            body: text.into(),
            actions: Vec::new(),
        });
    }
}
