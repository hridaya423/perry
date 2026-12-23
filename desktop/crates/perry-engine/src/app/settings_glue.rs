use std::collections::{HashMap, HashSet};
use std::time::Duration;

use perry_brain::setup_advisor::VoiceService;
use perry_contract::event::ShellEvent;
use perry_contract::state::SliceId;
use perry_contract::state::connectors::{IntegrationOperation, IntegrationQuickAction, IntegrationRow};
use perry_contract::state::settings::{MicMeter, VoiceService as ContractVoiceService};
use perry_core::keychain_store::KeychainStore;
use perry_platform::audio_input::AudioFormat;
use perry_platform::permissions::PermissionStatus;
use perry_voice::tts::kokoro;
use perry_voice::tts::neural::{self, CloudVoiceOption, SpeechEngineChoice};

use super::Engine;
use crate::integrations::catalog::{self, RemoteIntegrationDefinition};
use crate::integrations::connections::IntegrationOperationState;
use crate::integrations::oauth_credentials::{IntegrationError, OAuthError};
use crate::settings::voice_key_capture::{KeyServices, VoiceKeyCapture, provider_check};
use crate::settings::voice_options;
use crate::voice::speech_output::{current_engine, current_speech_preferences};

const METER_TIMEOUT: Duration = Duration::from_secs(15);
const KOKORO_UNAVAILABLE: &str =
    "The local voice needs Perry’s support folder. Choose the system voice or a cloud voice.";

#[derive(Default)]
pub(super) struct CloudVoices {
    loaded: HashMap<VoiceService, Vec<CloudVoiceOption>>,
    loading: HashSet<VoiceService>,
}

fn service(service: ContractVoiceService) -> VoiceService {
    match service {
        ContractVoiceService::ElevenLabs => VoiceService::ElevenLabs,
        ContractVoiceService::OpenAi => VoiceService::OpenAi,
        ContractVoiceService::Cartesia => VoiceService::Cartesia,
    }
}

/// `MicrophoneLevelMeter.normalized`.
pub fn normalized(rms: f64) -> f64 {
    ((20.0 * rms.max(1e-7).log10() + 60.0) / 50.0).clamp(0.0, 1.0)
}

impl Engine {
    pub(super) fn install_kokoro(&self) {
        let downloading = self.interaction_ref().kokoro_downloading.clone();
        if downloading.get() {
            return;
        }
        let Some(paths) = crate::app::interaction::kokoro_paths(&self.inner.config) else {
            self.inner.store.write(SliceId::Brain, |app| app.brain.kokoro.failure = Some(KOKORO_UNAVAILABLE.into()));
            return;
        };
        let file_system: std::sync::Arc<dyn perry_platform::FileSystem> =
            std::sync::Arc::new(perry_platform::StdFileSystem);
        if perry_voice::tts::kokoro::is_installed(file_system.as_ref(), &paths.models) {
            return;
        }
        downloading.set(true);
        self.inner.store.write(SliceId::Brain, |app| {
            app.brain.kokoro.downloading = true;
            app.brain.kokoro.failure = None;
        });
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let result = perry_voice::tts::kokoro::install(
                std::sync::Arc::new(perry_platform::child_process::SystemProcessLauncher),
                file_system,
                paths.helper,
                paths.models,
                perry_platform::speech_to_text::helper::minimal_environment(),
            )
            .await;
            downloading.set(false);
            if let Some(this) = Self::upgrade(&weak) {
                this.inner.store.write(SliceId::Brain, |app| {
                    app.brain.kokoro.downloading = false;
                    app.brain.kokoro.failure = result.err().map(|error| error.to_string());
                });
                this.write_voices();
            }
        });
    }

    pub(super) fn wire_voice_keys(&self) {
        let platform = &self.inner.platform;
        let capture = VoiceKeyCapture::new(KeyServices {
            clipboard: platform.clipboard.clone(),
            opener: platform.urls.clone(),
            keychain: KeychainStore::new("dev.perry.keys", platform.secrets.clone()),
            defaults: platform.defaults.clone(),
            verify: provider_check(reqwest::Client::new()),
        });
        let store = self.inner.store.clone();
        capture.set_on_change(move |state| {
            let state = state.clone();
            store.write(SliceId::Settings, |app| app.settings.voice_key_capture = state);
        });
        let saved = self.weak();
        capture.set_on_saved(move |service| {
            let Some(this) = Self::upgrade(&saved) else { return };
            let engine = SpeechEngineChoice::Cloud(service);
            crate::preferences::SPEECH_ENGINE.set(this.inner.platform.defaults.as_ref(), engine.raw_value().to_owned());
            let settings = crate::fixtures::settings(this.inner.platform.defaults.as_ref());
            this.inner.store.write(SliceId::Settings, |app| app.settings.preferences = settings.preferences);
            this.inner.cloud_voices.borrow_mut().loaded.remove(&service);
            this.write_voices();
            this.interaction_ref().voice.preview("Hi, I’m Perry.", engine, None);
        });
        *self.inner.voice_keys.borrow_mut() = Some(capture);
    }

    fn voice_keychain(&self) -> KeychainStore {
        KeychainStore::new("dev.perry.keys", self.inner.platform.secrets.clone())
    }

    pub(super) fn write_voices(&self) {
        let defaults = self.inner.platform.defaults.as_ref();
        let keychain = self.voice_keychain();
        let saved: Vec<VoiceService> =
            VoiceService::ALL.into_iter().filter(|service| neural::stored_key(*service, &keychain).is_some()).collect();
        let voices = match current_engine(defaults) {
            SpeechEngineChoice::Kokoro => match crate::app::interaction::kokoro_paths(&self.inner.config) {
                Some(paths) if kokoro::is_installed(&perry_platform::StdFileSystem, &paths.models) => {
                    voice_options::kokoro_voices(defaults)
                }
                _ => Vec::new(),
            },
            SpeechEngineChoice::System => {
                let locale = perry_platform::locale_time::current_locale();
                let language = perry_voice::language::language_code(&locale).unwrap_or_else(|| "en".into());
                let region = locale.split(['_', '-']).nth(1).map(str::to_uppercase);
                voice_options::system_voices(
                    &self.inner.platform.voice.system_speech.voices(),
                    current_speech_preferences(defaults).voice_identifier.as_deref(),
                    &language,
                    region.as_deref(),
                )
            }
            SpeechEngineChoice::Cloud(service) => match neural::stored_key(service, &keychain) {
                None => Vec::new(),
                Some(key) => {
                    let loaded = self.inner.cloud_voices.borrow().loaded.get(&service).cloned();
                    match loaded {
                        Some(loaded) => voice_options::cloud_voices(service, &loaded, defaults),
                        None => {
                            self.load_cloud_voices(service, key);
                            Vec::new()
                        }
                    }
                }
            },
        };
        let realtime_key_saved = self.interaction_ref().voice.realtime_key_saved();
        let preferences = crate::preferences::snapshot(defaults);
        let voice_keys = saved.into_iter().map(crate::settings::voice_key_capture::contract_service).collect();
        self.inner.store.write(SliceId::Settings, |app| {
            app.settings.voice_keys = voice_keys;
            app.settings.voices = voices;
            app.settings.realtime_key_saved = realtime_key_saved;
            app.settings.preferences = preferences;
        });
    }

    fn load_cloud_voices(&self, service: VoiceService, key: String) {
        if !self.inner.cloud_voices.borrow_mut().loading.insert(service) {
            return;
        }
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let result = neural::verify(service, &key, &reqwest::Client::new()).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            this.inner.cloud_voices.borrow_mut().loading.remove(&service);
            match result {
                Ok(voices) => {
                    this.inner.cloud_voices.borrow_mut().loaded.insert(service, voices);
                    this.write_voices();
                }
                Err(error) => this.set_status(&error.to_string()),
            }
        });
    }

    fn remove_voice_key(&self, service: VoiceService) {
        match neural::remove_stored_key(service, &self.voice_keychain()) {
            Ok(()) => {
                self.inner.cloud_voices.borrow_mut().loaded.remove(&service);
            }
            Err(_) => self.set_status(&format!(
                "I couldn’t remove the {} key from {}.",
                neural::name(service),
                crate::brain::profiles::secret_store_name()
            )),
        }
        self.write_voices();
    }

    fn select_voice(&self, id: &str) {
        if !self.inner.store.read(|app| app.settings.voices.iter().any(|voice| voice.id == id)) {
            return;
        }
        let defaults = self.inner.platform.defaults.as_ref();
        let chosen = serde_json::Value::String(id.to_owned());
        match current_engine(defaults) {
            SpeechEngineChoice::Kokoro => defaults.set_object(kokoro::VOICE_PREFERENCE_KEY, chosen),
            SpeechEngineChoice::Cloud(service) => defaults.set_object(&neural::voice_preference_key(service), chosen),
            SpeechEngineChoice::System => {
                let mut speech = current_speech_preferences(defaults);
                speech.voice_identifier = Some(id.to_owned());
                self.interaction_ref().voice.update_speech_preferences(&speech);
            }
        }
        self.write_voices();
    }

    fn write_meter(&self, meter: MicMeter) {
        self.inner.store.write(SliceId::Settings, |app| app.settings.mic_meter = meter);
    }

    fn stop_meter(&self) {
        if let Some(task) = self.inner.mic_meter.borrow_mut().take() {
            task.abort();
        }
        self.write_meter(MicMeter { level: 0.0, is_running: false, problem: None });
    }

    fn start_meter(&self, device_id: Option<i64>) {
        self.stop_meter();
        let platform = &self.inner.platform;
        let permissions = platform.permissions.clone();
        let granted = match permissions.check_microphone() {
            PermissionStatus::Granted => true,
            PermissionStatus::NotDetermined => permissions.request_microphone(),
            PermissionStatus::Denied => false,
        };
        if !granted {
            let problem = if cfg!(target_os = "linux") {
                crate::voice::controller::NO_SOUND_SERVER
            } else {
                "I can’t hear the microphone. Turn on Microphone in Privacy."
            }
            .to_owned();
            return self.write_meter(MicMeter { level: 0.0, is_running: false, problem: Some(problem) });
        }
        let input = platform.voice.audio_input.clone();
        let chosen = device_id.and_then(|number| {
            u32::try_from(number).ok().and_then(|number| perry_voice::mic::device_with_number(input.as_ref(), number))
        });
        if device_id.is_some() && chosen.is_none() {
            let problem = "That microphone isn’t available, so I’ll use the built-in one.".to_owned();
            return self.write_meter(MicMeter { level: 0.0, is_running: false, problem: Some(problem) });
        }
        let mut capture = match input.start(chosen.as_ref(), AudioFormat { sample_rate: 16_000, channels: 1 }) {
            Ok(capture) => capture,
            Err(_) => {
                let problem = "I couldn’t open that microphone.".to_owned();
                return self.write_meter(MicMeter { level: 0.0, is_running: false, problem: Some(problem) });
            }
        };
        self.write_meter(MicMeter { level: 0.0, is_running: true, problem: None });
        let weak = self.weak();
        let task = tokio::task::spawn_local(async move {
            let deadline = tokio::time::sleep(METER_TIMEOUT);
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    frames = capture.frames().recv() => {
                        let Some(frames) = frames else { break };
                        let Some(this) = Self::upgrade(&weak) else { break };
                        let level = normalized(perry_voice::mic::rms(&frames));
                        this.write_meter(MicMeter { level, is_running: true, problem: None });
                    }
                    () = &mut deadline => break,
                }
            }
            capture.stop();
            if let Some(this) = Self::upgrade(&weak) {
                this.inner.mic_meter.borrow_mut().take();
                this.write_meter(MicMeter { level: 0.0, is_running: false, problem: None });
            }
        });
        *self.inner.mic_meter.borrow_mut() = Some(task);
    }

    pub(super) fn refresh_integrations(&self) {
        let interaction = self.interaction_ref();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let mut rows = Vec::new();
            for definition in catalog::catalog() {
                let (connected, failure) = match interaction.integrations.is_connected(&definition).await {
                    Ok(connected) => (connected, None),
                    Err(error) => (false, Some(IntegrationOperation::Failed { message: error.to_string() })),
                };
                rows.push(IntegrationRow {
                    id: definition.id().to_owned(),
                    name: definition.display_name().to_owned(),
                    connected,
                    connecting: false,
                    can_sign_in: interaction.integrations.has_bundled_client(&definition),
                    sign_in_expired: false,
                    writes_enabled: interaction.integrations.writes_enabled(&definition),
                    quick_actions: definition
                        .quick_actions
                        .iter()
                        .map(|action| IntegrationQuickAction { id: action.id.clone(), title: action.title.clone() })
                        .collect(),
                    operation: failure,
                    authorizing: false,
                    hint: definition.connection_hint.clone(),
                    redirect_instructions: definition.redirect_instructions().to_owned(),
                    callback_url: definition
                        .shows_callback_url()
                        .then(|| crate::integrations::oauth_credentials::DEFAULT_REDIRECT_URI.to_owned()),
                    requires_client_secret: definition.requires_client_secret(),
                    writes_enabled_by_default: definition.writes_enabled_by_default,
                    can_write: !definition.allowed_write_path_prefixes.is_empty(),
                });
            }
            if let Some(this) = Self::upgrade(&weak) {
                this.inner.store.write(SliceId::Connectors, |app| {
                    for row in &mut rows {
                        if let Some(old) = app.connectors.integrations.iter().find(|old| old.id == row.id) {
                            row.sign_in_expired = old.sign_in_expired && row.connected;
                            row.authorizing = old.authorizing;
                            row.connecting = old.connecting;
                            if row.operation.is_none() {
                                row.operation = old.operation.clone();
                            }
                        }
                    }
                    app.connectors.integrations = rows;
                });
            }
        });
    }

    fn set_connecting(&self, id: &str, connecting: bool) {
        self.inner.store.write(SliceId::Connectors, |app| {
            if let Some(row) = app.connectors.integrations.iter_mut().find(|row| row.id == id) {
                row.connecting = connecting;
            }
        });
    }

    fn set_operation(&self, id: &str, state: IntegrationOperationState) {
        self.inner.store.write(SliceId::Connectors, |app| {
            let Some(row) = app.connectors.integrations.iter_mut().find(|row| row.id == id) else { return };
            row.operation = match &state {
                IntegrationOperationState::Idle | IntegrationOperationState::NeedsReconnect => None,
                IntegrationOperationState::Working(message) => {
                    Some(IntegrationOperation::Working { message: message.clone() })
                }
                IntegrationOperationState::Succeeded(message) => {
                    Some(IntegrationOperation::Succeeded { message: message.clone() })
                }
                IntegrationOperationState::Failed(message) => {
                    Some(IntegrationOperation::Failed { message: message.clone() })
                }
            };
            if state == IntegrationOperationState::NeedsReconnect {
                row.sign_in_expired = true;
            }
            if !state.is_working() {
                row.authorizing = false;
            }
        });
    }

    fn set_writes_shown(&self, id: &str, enabled: bool) {
        self.inner.store.write(SliceId::Connectors, |app| {
            if let Some(row) = app.connectors.integrations.iter_mut().find(|row| row.id == id) {
                row.writes_enabled = enabled;
            }
        });
    }

    fn set_authorizing(&self, id: &str) {
        self.inner.store.write(SliceId::Connectors, |app| {
            if let Some(row) = app.connectors.integrations.iter_mut().find(|row| row.id == id) {
                row.authorizing = true;
            }
        });
    }

    fn device_code_prompt(&self, id: &str) -> crate::integrations::oauth::DeviceCodePromptHandler {
        let clipboard = self.inner.platform.clipboard.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<String>();
        let weak = self.weak();
        let id = id.to_owned();
        tokio::task::spawn_local(async move {
            while let Some(message) = receiver.recv().await {
                let Some(this) = Self::upgrade(&weak) else { return };
                this.set_operation(&id, IntegrationOperationState::Working(message));
            }
        });
        std::sync::Arc::new(move |prompt: crate::integrations::sign_in::DeviceCodePrompt| {
            clipboard.set_text(&prompt.user_code);
            let host = prompt.verification_url.host_str().unwrap_or("the sign-in page").to_owned();
            let _ = sender.send(format!("Enter code {} at {host}. I copied it to your clipboard.", prompt.user_code));
        })
    }

    fn sign_in(&self, definition: RemoteIntegrationDefinition, client_id: &str, client_secret: &str) {
        self.set_connecting(definition.id(), true);
        self.set_authorizing(definition.id());
        self.set_operation(definition.id(), IntegrationOperationState::Working("Opening sign-in…".into()));
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let secret = perry_core::text::trim(client_secret);
        self.interaction_ref().integrations.connect(
            &definition,
            client_id,
            (!secret.is_empty()).then_some(secret),
            Some(self.device_code_prompt(definition.id())),
            Box::new(move |result| {
                let _ = sender.send(result);
            }),
        );
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let result = receiver.await.unwrap_or(Err(IntegrationError::OAuth(OAuthError::Cancelled)));
            let Some(this) = Self::upgrade(&weak) else { return };
            this.set_connecting(definition.id(), false);
            match result {
                Ok(()) => {
                    this.inner.store.write(SliceId::Connectors, |app| {
                        if let Some(row) = app.connectors.integrations.iter_mut().find(|row| row.id == definition.id())
                        {
                            row.connected = true;
                            row.sign_in_expired = false;
                        }
                    });
                    this.set_operation(
                        definition.id(),
                        IntegrationOperationState::Succeeded(format!(
                            "Connected on this {}.",
                            perry_core::machine::COMPUTER
                        )),
                    );
                }
                Err(error) => this.set_operation(definition.id(), IntegrationOperationState::resulting(&error)),
            }
            this.refresh_integrations();
        });
    }

    fn disconnect(&self, definition: RemoteIntegrationDefinition) {
        let interaction = self.interaction_ref();
        let weak = self.weak();
        self.set_operation(definition.id(), IntegrationOperationState::Working("Disconnecting…".into()));
        tokio::task::spawn_local(async move {
            let result = interaction.integrations.disconnect(&definition).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            this.set_operation(
                definition.id(),
                match result {
                    Ok(true) => IntegrationOperationState::Succeeded(format!(
                        "Disconnected, and {} revoked Perry’s access.",
                        definition.display_name()
                    )),
                    Ok(false) => IntegrationOperationState::Succeeded(format!(
                        "Disconnected on this {}.",
                        perry_core::machine::COMPUTER
                    )),
                    Err(error) => IntegrationOperationState::Failed(error.to_string()),
                },
            );
            this.inner.store.write(SliceId::Connectors, |app| {
                if let Some(row) = app.connectors.integrations.iter_mut().find(|row| row.id == definition.id()) {
                    row.sign_in_expired = false;
                }
            });
            this.refresh_integrations();
        });
    }

    fn test_connection(&self, definition: RemoteIntegrationDefinition) {
        let interaction = self.interaction_ref();
        let weak = self.weak();
        self.set_operation(definition.id(), IntegrationOperationState::Working("Testing the connection…".into()));
        tokio::task::spawn_local(async move {
            let result = interaction.integrations.test(&definition).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            this.set_operation(
                definition.id(),
                match result {
                    Ok(summary) => IntegrationOperationState::Succeeded(summary),
                    Err(error) => IntegrationOperationState::resulting(&error),
                },
            );
        });
    }

    fn preview(&self, definition: RemoteIntegrationDefinition, action_id: &str) {
        let Some(action) = definition.quick_actions.iter().find(|action| action.id == action_id).cloned() else {
            return;
        };
        let interaction = self.interaction_ref();
        let weak = self.weak();
        self.set_operation(
            definition.id(),
            IntegrationOperationState::Working(format!("Reading {}…", action.title.to_lowercase())),
        );
        tokio::task::spawn_local(async move {
            let result = interaction.integrations.preview(&definition, &action).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            this.set_operation(
                definition.id(),
                match result {
                    Ok(summary) => IntegrationOperationState::Succeeded(summary),
                    Err(error) => IntegrationOperationState::resulting(&error),
                },
            );
        });
    }

    fn set_writes(&self, definition: RemoteIntegrationDefinition, enabled: bool) {
        if enabled {
            self.set_authorizing(definition.id());
            self.set_operation(
                definition.id(),
                IntegrationOperationState::Working(format!("Checking {} access…", definition.display_name())),
            );
        }
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.interaction_ref().integrations.set_writes(
            enabled,
            &definition,
            Some(self.device_code_prompt(definition.id())),
            Box::new(move |result| {
                let _ = sender.send(result);
            }),
        );
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let result = receiver.await.unwrap_or(Err(IntegrationError::OAuth(OAuthError::Cancelled)));
            let Some(this) = Self::upgrade(&weak) else { return };
            match result {
                Ok(enabled) => {
                    this.set_writes_shown(definition.id(), enabled);
                    this.set_operation(definition.id(), IntegrationOperationState::Idle);
                }
                Err(error) => {
                    this.set_writes_shown(definition.id(), false);
                    this.set_operation(definition.id(), IntegrationOperationState::resulting(&error));
                }
            }
        });
    }

    pub(super) fn route_settings_pages(&self, event: &ShellEvent) -> bool {
        match event {
            ShellEvent::VoiceKeyGet { service: chosen } => {
                if let Some(capture) = self.inner.voice_keys.borrow().clone() {
                    capture.get_key(service(*chosen));
                }
            }
            ShellEvent::VoiceKeySubmit { text } => {
                if let Some(capture) = self.inner.voice_keys.borrow().clone() {
                    capture.submit(text);
                }
            }
            ShellEvent::VoiceKeyStop => {
                if let Some(capture) = self.inner.voice_keys.borrow().clone() {
                    capture.stop();
                }
            }
            ShellEvent::VoiceKeyRemove { service: chosen } => self.remove_voice_key(service(*chosen)),
            ShellEvent::VoiceSelect { id } => self.select_voice(id),
            ShellEvent::VoicePreview { voice_id } => {
                let engine = current_engine(self.inner.platform.defaults.as_ref());
                let voice = Some(voice_id.as_str()).filter(|id| !id.is_empty());
                self.interaction_ref().voice.preview("Hi, I’m Perry.", engine, voice);
            }
            ShellEvent::RealtimeKeySave { key } => {
                if let Err(error) = self.interaction_ref().voice.save_realtime_key(key) {
                    self.set_status(&error.to_string());
                }
                self.write_voices();
            }
            ShellEvent::InstallKokoro => self.install_kokoro(),
            ShellEvent::MicMeterStart { device_id } => self.start_meter(*device_id),
            ShellEvent::MicMeterStop => self.stop_meter(),
            ShellEvent::IntegrationSignIn { service_id, client_id, client_secret } => {
                match catalog::definition(service_id) {
                    Some(definition) => self.sign_in(definition, client_id, client_secret),
                    None => return false,
                }
            }
            ShellEvent::IntegrationDisconnect { service_id } => match catalog::definition(service_id) {
                Some(definition) => self.disconnect(definition),
                None => return false,
            },
            ShellEvent::IntegrationTest { service_id } => match catalog::definition(service_id) {
                Some(definition) => self.test_connection(definition),
                None => return false,
            },
            ShellEvent::IntegrationPreview { service_id, action_id } => match catalog::definition(service_id) {
                Some(definition) => self.preview(definition, action_id),
                None => return false,
            },
            ShellEvent::IntegrationSetWrites { service_id, enabled } => match catalog::definition(service_id) {
                Some(definition) => self.set_writes(definition, *enabled),
                None => return false,
            },
            _ => return false,
        }
        true
    }
}
