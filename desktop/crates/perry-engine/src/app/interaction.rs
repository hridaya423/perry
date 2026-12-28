//! The voice half of `AppSubsystems`: the voice controller, Talk, the MCP socket and remote
//! integrations.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt;
use perry_brain::model_types::{ModelCapabilities, ModelTier};
use perry_brain::router::provider_router::RouteRequirement;
use perry_core::keychain_store::KeychainStore;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_guide::guide_plan::{GuideError, GuideObservation};
use perry_platform::audio_input::AudioInput;
use perry_platform::audio_output::AudioOutput;
use perry_platform::auth_session::AuthSession;
use perry_platform::image_codec::RustImageCodec;
use perry_platform::language::LanguageDetector;
use perry_platform::local_socket::LocalSocket;
use perry_platform::speech_to_text::SpeechToText;
use perry_platform::text_insertion::TextInsertion;
use perry_platform::text_to_speech::TextToSpeech;
use perry_platform::window_capture::WindowCapture;

use crate::agent::mcp_socket::{McpScopeRelay, McpSocketLifecycle, McpSocketParts, PerryMcpSocket};
use crate::app::core::Core;
use crate::app::subsystems::{EngineConfig, Platform};
use crate::home::controller::HomeController;
use crate::integrations::connections::IntegrationConnections;
use crate::integrations::oauth::OAuthCoordinator;
use crate::session::controller::SessionController;
use crate::talk::capture::TalkObservationCapture;
use crate::talk::observer::LocalTalkObserver;
use crate::talk::pointer_trace::PointerTraceRecorder;
use crate::talk::session::{TalkOutput, TalkServices, TalkSession, VoiceConversationInput};
use crate::talk::speech::{DictationSpeechInput, SharedTalkOutput};
use crate::voice::controller::{Hooks as VoiceHooks, VoiceController, VoiceEnvironment};
use crate::voice::dictation::{DictationAudio, DictationCallbacks, DictationController};
use perry_voice::realtime::talk_voice::{
    RealtimeTalkVoice, RealtimeTalkVoiceOptions, TalkSpeechInput, TalkSpeechOutput, TalkSpeechOutputRouter,
};

/// The audio, insertion, capture, sign-in and socket services the voice half runs on.
#[derive(Clone)]
pub struct VoicePlatform {
    pub audio_input: Arc<dyn AudioInput>,
    pub speech_to_text: Arc<dyn SpeechToText>,
    pub languages: Arc<dyn LanguageDetector>,
    pub audio_output: Arc<dyn AudioOutput>,
    pub system_speech: Arc<dyn TextToSpeech>,
    pub text_insertion: Arc<dyn TextInsertion>,
    pub window_capture: Arc<dyn WindowCapture>,
    pub auth: Arc<dyn AuthSession>,
    pub local_socket: Arc<dyn LocalSocket>,
}

pub type RealtimeTalk = Rc<dyn Fn() -> Option<RealtimeTalkVoice>>;

pub struct Interaction {
    pub voice: VoiceController,
    pub realtime_talk: RealtimeTalk,
    /// `KokoroInstaller.downloading`, shared with the voice controller's Kokoro setup.
    pub kokoro_downloading: Rc<std::cell::Cell<bool>>,
    pub talk: TalkSession,
    pub mcp: Rc<McpSocketLifecycle>,
    pub oauth: Arc<OAuthCoordinator>,
    pub integrations: IntegrationConnections,
}

pub struct InteractionParts<'a> {
    pub platform: &'a Platform,
    pub config: &'a EngineConfig,
    pub session: Rc<RefCell<SessionController>>,
    pub core: Rc<Core>,
    pub home: HomeController,
    pub guide: crate::guide::coordinator::GuideSessionCoordinator,
    pub voice_hooks: VoiceHooks,
    pub talk_output: Rc<dyn TalkOutput>,
    pub target_hint: Rc<dyn Fn() -> ScreenTargetHint>,
    pub app_bundle_id: crate::talk::capture::BundleIdLookup,
    pub report_failure: Rc<dyn Fn(String)>,
    pub may_start_mcp: Rc<dyn Fn() -> bool>,
    pub perry_windows: Box<dyn Fn() -> Vec<crate::talk::pointer_trace::PerryWindow>>,
}

/// Where the Kokoro voice lives: the helper beside Perry's executable, and
/// `Perry/Voices/Kokoro` beside Perry's support folder.
pub struct KokoroPaths {
    pub helper: std::path::PathBuf,
    pub models: std::path::PathBuf,
}

pub(crate) fn kokoro_paths(config: &EngineConfig) -> Option<KokoroPaths> {
    let support = config.support_directory.as_ref()?;
    let helper = perry_platform::host_directory().join(perry_platform::text_to_speech::VOICE_HELPER_NAME);
    let models = perry_voice::tts::kokoro::models_directory(support.parent().unwrap_or(support));
    Some(KokoroPaths { helper, models })
}

pub(crate) fn kokoro_setup(
    paths: &KokoroPaths,
    downloading: Rc<std::cell::Cell<bool>>,
) -> crate::voice::controller::KokoroSetup {
    use perry_voice::tts::kokoro;
    let launcher: Arc<dyn perry_platform::child_process::ProcessLauncher> =
        Arc::new(perry_platform::child_process::SystemProcessLauncher);
    crate::voice::controller::KokoroSetup {
        helper: kokoro::KokoroHelper::new(kokoro::linked_spawn(
            launcher,
            paths.helper.clone(),
            paths.models.clone(),
            perry_platform::speech_to_text::helper::minimal_environment(),
        )),
        models: paths.models.clone(),
        file_system: Arc::new(perry_platform::StdFileSystem),
        downloading,
        machine: Arc::new(perry_platform::machine_probe::SystemMachineProbe),
    }
}

pub(crate) fn dictation_audio(voice: &VoicePlatform) -> DictationAudio {
    DictationAudio {
        input: voice.audio_input.clone(),
        engine: voice.speech_to_text.clone(),
        languages: voice.languages.clone(),
        supported_languages: voice.speech_to_text.supported_languages(),
        preferred_languages: vec![perry_platform::locale_time::current_locale().replace('_', "-")],
    }
}

pub fn build(parts: InteractionParts<'_>) -> Interaction {
    let InteractionParts {
        platform,
        config,
        session,
        core,
        home,
        guide,
        voice_hooks,
        talk_output,
        target_hint,
        app_bundle_id,
        report_failure,
        may_start_mcp,
        perry_windows,
    } = parts;
    let audio = &platform.voice;
    let kokoro_downloading = Rc::new(std::cell::Cell::new(false));
    let kokoro = kokoro_paths(config).map(|paths| kokoro_setup(&paths, kokoro_downloading.clone()));
    let keys = KeychainStore::new("dev.perry.keys", platform.secrets.clone());
    let composer_request = voice_hooks.composer_request.clone();
    let voice = VoiceController::new(
        core.overlay.clone(),
        VoiceEnvironment {
            defaults: platform.defaults.clone(),
            support_directory: config.support_directory.clone(),
            keychain: keys,
            clipboard: platform.clipboard.clone(),
            notifier: platform.notifier.clone(),
            workspace: platform.workspace.clone(),
            accessibility: platform.accessibility.clone(),
            text_insertion: audio.text_insertion.clone(),
            permissions: platform.permissions.clone(),
            input_monitor: Some(platform.input.clone()),
            audio_output: audio.audio_output.clone(),
            system_speech: audio.system_speech.clone(),
            dictation: dictation_audio(audio),
            kokoro,
            region: perry_platform::locale_time::current_locale()
                .split(['_', '-'])
                .nth(1)
                .map(|region| region.to_uppercase()),
        },
        voice_hooks,
    );
    let output = audio.audio_output.clone();
    voice.set_output_route(move || {
        let route = output.route();
        crate::voice::controller::OutputRoute {
            available: route.available,
            muted: route.muted,
            bluetooth: route.bluetooth,
        }
    });
    let (realtime_input, realtime_output) = (audio.audio_input.clone(), audio.audio_output.clone());
    voice.set_make_realtime_voice_session(move |configuration, key, on_event| {
        perry_voice::realtime::session::RealtimeVoiceSession::new(
            configuration,
            key,
            perry_voice::realtime::session::RealtimeAudio {
                input: realtime_input.clone(),
                output: realtime_output.clone(),
            },
            None,
            on_event,
        )
    });

    let codec: Arc<dyn perry_platform::image_codec::ImageCodec> = Arc::new(RustImageCodec);
    let capture = TalkObservationCapture {
        workers: platform.workers.clone(),
        target_hint: target_hint.clone(),
        app_bundle_id,
        read_tree: Rc::new(|worker, hint| {
            async move {
                let window = worker.capture(Some(&hint), true).await.map_err(GuideError::other)?;
                window
                    .accessibility_snapshot_model
                    .map(GuideObservation::new)
                    .ok_or_else(|| GuideError::other(std::io::Error::other("I couldn’t read that window.")))
            }
            .boxed_local()
        }),
        local: LocalTalkObserver::new(
            platform.workspace.clone(),
            platform.accessibility.clone(),
            audio.window_capture.clone(),
            codec.clone(),
        ),
        pointer: {
            let input = platform.input.clone();
            Rc::new(move || input.pointer_location())
        },
    };
    let talk_input = Rc::new(DictationSpeechInput::new(dictation_audio(audio), platform.permissions.clone()));
    let preferences_voice = voice.clone();
    *talk_input.preferences.borrow_mut() =
        Box::new(move || preferences_voice.current_dictation_preferences().unwrap_or_default());
    let level_overlay = voice.overlay();
    *talk_input.level.borrow_mut() = Box::new(move |level| level_overlay.borrow_mut().audio_power_level = level);
    let talk_fallback_output: Rc<dyn TalkSpeechOutput> = Rc::new(SharedTalkOutput::new(voice.clone()));
    let realtime_talk: RealtimeTalk = {
        let built: Rc<RefCell<Option<RealtimeTalkVoice>>> = Rc::default();
        let (voice, input, output) = (voice.clone(), talk_input.clone(), talk_fallback_output.clone());
        Rc::new(move || {
            if let Some(existing) = built.borrow().clone() {
                return Some(existing);
            }
            let mut options = RealtimeTalkVoiceOptions::new(input.clone());
            options.fallback_output = Some(output.clone());
            let made = voice.realtime_talk_voice(options)?;
            *built.borrow_mut() = Some(made.clone());
            Some(made)
        })
    };
    let accept_home = home.clone();
    let run_home = home.clone();
    let run_agent = core.agent.clone();
    let mut services = TalkServices::new(
        {
            let realtime_talk = realtime_talk.clone();
            Rc::new(move || match realtime_talk() {
                Some(realtime) => realtime.input() as Rc<dyn TalkSpeechInput>,
                None => talk_input.clone() as Rc<dyn TalkSpeechInput>,
            })
        },
        {
            let realtime_talk = realtime_talk.clone();
            Rc::new(TalkSpeechOutputRouter::new(
                move || realtime_talk().map(|realtime| realtime.output()),
                talk_fallback_output,
            ))
        },
        Rc::new(move || {
            let capture = capture.clone();
            async move { capture.capture().await.map_err(Into::into) }.boxed_local()
        }),
        Rc::new(move |text, thread_id, key| accept_home.accept_input(text, thread_id, key, None)),
        Rc::new(move |input, spatial| run_home.run_spoken_turn(input, spatial, &run_agent)),
    );
    services.target_hint = target_hint;
    services.composer_request = composer_request;
    services.mark = Rc::new(crate::maintenance::perf_log::mark);
    let spatial = core.spatial.clone();
    services.circled_area = Rc::new(move || {
        let rect = spatial.borrow().as_ref()?.selection()?.rect;
        Some(perry_brain::geometry::CgRect::new(rect.x, rect.y, rect.width, rect.height))
    });
    let wait_agent = core.agent.clone();
    services.wait_for_conversation = Rc::new(move |thread_id| {
        let agent = wait_agent.clone();
        async move { agent.wait_for_completion(thread_id).await }.boxed_local()
    });
    let guide_home = home.clone();
    services.guide = Some(Rc::new(move |input, spatial, full| {
        let id = input.thread_id;
        guide_home.model().update(|state| {
            state.sidebar_selection = Some(perry_contract::state::home::Selection::Thread { id });
            state.conversation_targets.insert(id, spatial.target());
        });
        drop(guide.start_guiding(&input.request.text, id, Some(spatial.target()), full, Some(input.request.id)));
    }));
    let warm_brain = core.brain.clone();
    let warm_agent = core.agent.clone();
    services.warm = Rc::new(move || {
        let brain = warm_brain.clone();
        let agent = warm_agent.clone();
        async move {
            if brain.model_choice() == perry_contract::state::brain::ModelChoice::ClaudeCode {
                // Not part of this future, which ends with the talk turn.
                tokio::task::spawn_local(async move { agent.prepare_spoken().await });
            }
            let requirement =
                RouteRequirement::new(ModelCapabilities::VISION | ModelCapabilities::STREAMING, ModelTier::Fast, None);
            if let Ok(decision) = brain.route(requirement).await {
                decision.provider.warm().await;
            }
        }
        .boxed_local()
    });
    let skills = core.skills.clone();
    services.skill = Rc::new(move |observation| skills.prompt_context(Some(&observation.snapshot.app_bundle_id)));
    let microphone = platform.permissions.clone();
    services.request_permission = Rc::new(move || {
        let microphone = microphone.clone();
        futures::future::ready(microphone.request_microphone()).boxed_local()
    });
    let click_audio = dictation_audio(audio);
    let click_voice = voice.clone();
    services.make_click_input = Rc::new(move |callbacks| {
        let input = DictationController::new(
            Some(click_audio.clone()),
            DictationCallbacks {
                on_transcript: callbacks.on_transcript,
                on_timeout_transcript: Some(callbacks.on_timeout_transcript),
                on_partial: callbacks.on_partial,
                on_level: callbacks.on_level,
                on_failure: callbacks.on_failure,
                ..DictationCallbacks::default()
            },
        );
        input.configure(&click_voice.current_dictation_preferences().unwrap_or_default());
        Rc::new(input) as Rc<dyn VoiceConversationInput>
    });
    let stop_agent = core.agent.clone();
    services.stop = Rc::new(move |thread_id| stop_agent.stop(thread_id));
    services.click_output = Some(Rc::new(SharedTalkOutput::new(voice.clone())));
    let audible = voice.clone();
    services.speech_audible = Rc::new(move || audible.is_speaking());
    let screen = platform.permissions.clone();
    services.screen_recording_granted =
        Rc::new(move || screen.check_screen_recording() == perry_platform::permissions::PermissionStatus::Granted);
    services.codec = codec;
    let talk = TalkSession::new(
        session,
        core.overlay.clone(),
        talk_output,
        services,
        PointerTraceRecorder::live(platform.input.clone(), platform.workspace.clone(), perry_windows),
    );

    let socket_parts = (
        core.host.clone(),
        audio.local_socket.clone(),
        platform.workers.clone(),
        core.lease.clone(),
        core.observations.clone(),
        core.browser.clone(),
        core.approver.clone(),
        config.version.clone(),
    );
    let mcp = McpSocketLifecycle::new(
        Box::new(move |directory| {
            let (host, socket, workers, lease, observations, browser, approver, version) = socket_parts.clone();
            PerryMcpSocket::new(McpSocketParts {
                host,
                directory,
                socket,
                workers,
                lease,
                observations,
                browser,
                approver,
                version,
            })
        }),
        move || may_start_mcp(),
        move |message| report_failure(message),
        Arc::new(McpScopeRelay::default()),
    );
    core.brain.set_tool_scopes(Some(mcp.scopes()));

    let oauth = core.oauth.clone();
    let integrations = IntegrationConnections::new(
        oauth.clone(),
        core.integration_client.clone(),
        core.integration_permissions.clone(),
        crate::integrations::sign_in::BundledOAuthClients::main(),
    );
    Interaction { voice, realtime_talk, kokoro_downloading, talk, mcp, oauth, integrations }
}
