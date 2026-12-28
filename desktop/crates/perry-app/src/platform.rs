use std::path::PathBuf;
use std::sync::Arc;

use perry_drivers::worker::{BundledDrivers, ScreenWorkerService};
use perry_engine::app::interaction::VoicePlatform;
use perry_engine::app::launch_overrides::LaunchOverrides;
use perry_engine::app::subsystems::{EngineConfig, Platform};
use perry_platform::StdFileSystem;
use perry_platform::child_process::SystemProcessLauncher;
use perry_platform::code_identity::SystemCodeIdentity;
use perry_platform::defaults::{Defaults, JsonFileDefaults, MemoryDefaults};
use perry_platform::displays::{Displays, SystemDisplays};
use perry_platform::focus_mode::SystemFocusMode;
use perry_platform::language::WhatlangDetector;
use perry_platform::local_socket::SystemLocalSocket;
use perry_platform::permissions::PermissionProbe;
use perry_platform::secrets::UnavailableSecretStore;
use perry_platform::service::{Events, ServiceResult};
use perry_platform::speech_to_text::{HelperSpeechToText, SpeechHelper};
use perry_platform::testing;
use perry_platform::text_to_speech::{HelperTextToSpeech, SpeechPcm, TextToSpeech, Voice};
use perry_platform::url_opener::{SystemUrlOpener, UrlOpener};

use crate::auth::SystemAuthSession;
use perry_platform::workspace::Workspace;

/// What Perry gets in place of a system service it could not start. Each refuses with the
/// cause: none of them reports success for work it did not do.
mod unavailable {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use perry_platform::accessibility::{Accessibility, AppChange, FocusedElement, MenuItem, NearbyElement};
    use perry_platform::audio_input::AudioFrames;
    use perry_platform::geometry::Point;
    use perry_platform::global_hotkeys::{Chord, GlobalHotkeys, HotkeyEvent};
    use perry_platform::input::{InputEvent, InputKind, InputMonitor};
    use perry_platform::notifier::{Notification, NotificationResponse, Notifier};
    use perry_platform::pdf_text::PdfText;
    use perry_platform::service::{Events, ServiceError, ServiceResult};
    use perry_platform::speech_to_text::{Recognition, SpeechToText};
    use perry_platform::text_insertion::{InsertionMethod, TextInsertion};
    use perry_platform::workspace::AppRef;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    /// An event stream that stays open and never delivers, so its listener just waits.
    struct Quiet<T>(Mutex<Vec<UnboundedSender<T>>>);

    impl<T> Default for Quiet<T> {
        fn default() -> Self {
            Self(Mutex::default())
        }
    }

    impl<T> Quiet<T> {
        fn subscribe(&self) -> Events<T> {
            let (sender, events) = unbounded_channel();
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(sender);
            events
        }
    }

    macro_rules! refusing {
        ($name:ident, $what:literal) => {
            pub struct $name(String);

            impl $name {
                pub fn new(cause: impl std::fmt::Display) -> Self {
                    Self(format!(concat!($what, " (", "{})"), cause))
                }

                fn refuse<T>(&self) -> ServiceResult<T> {
                    Err(ServiceError::NotAvailable(self.0.clone()))
                }
            }
        };
    }

    #[cfg(target_os = "linux")]
    pub struct NoClipboard;

    #[cfg(target_os = "linux")]
    impl perry_platform::clipboard::Clipboard for NoClipboard {
        fn get_text(&self) -> Option<String> {
            None
        }

        fn set_text(&self, _text: &str) -> bool {
            false
        }

        fn change_count(&self) -> u64 {
            0
        }
    }

    refusing!(NoNotificationService, "Perry can’t show notifications here");

    pub struct NoNotifier(NoNotificationService, Quiet<NotificationResponse>);

    impl NoNotifier {
        pub fn new(cause: impl std::fmt::Display) -> Self {
            Self(NoNotificationService::new(cause), Quiet::default())
        }
    }

    impl Notifier for NoNotifier {
        fn post(&self, _notification: Notification) -> ServiceResult<()> {
            self.0.refuse()
        }

        fn responses(&self) -> Events<NotificationResponse> {
            self.1.subscribe()
        }
    }

    refusing!(NoTextInsertion, "Perry can’t type into other apps here");

    impl TextInsertion for NoTextInsertion {
        fn insert(&self, _text: &str, _target: Option<&AppRef>) -> ServiceResult<InsertionMethod> {
            self.refuse()
        }
    }

    refusing!(NoAccessibilityService, "Perry can’t read or control other apps here");

    pub struct NoAccessibility(NoAccessibilityService, Quiet<AppChange>);

    impl NoAccessibility {
        pub fn new(cause: impl std::fmt::Display) -> Self {
            Self(NoAccessibilityService::new(cause), Quiet::default())
        }
    }

    impl Accessibility for NoAccessibility {
        fn focused_element(&self) -> ServiceResult<Option<FocusedElement>> {
            self.0.refuse()
        }

        fn focused_value(&self) -> ServiceResult<Option<String>> {
            self.0.refuse()
        }

        fn set_focused_value(&self, _value: &str) -> ServiceResult<()> {
            self.0.refuse()
        }

        fn focused_document_path(&self) -> ServiceResult<Option<PathBuf>> {
            self.0.refuse()
        }

        fn app_menu(&self, _app: &AppRef) -> ServiceResult<Vec<MenuItem>> {
            self.0.refuse()
        }

        fn elements_at(&self, _app: &AppRef, _point: Point) -> ServiceResult<Vec<NearbyElement>> {
            self.0.refuse()
        }

        fn app_change_events(&self) -> Events<AppChange> {
            self.1.subscribe()
        }
    }

    refusing!(NoInputService, "Perry can’t watch the keyboard or pointer here");

    pub struct NoInput(NoInputService);

    impl NoInput {
        pub fn new(cause: impl std::fmt::Display) -> Self {
            Self(NoInputService::new(cause))
        }
    }

    impl InputMonitor for NoInput {
        fn subscribe(&self, _kind: InputKind) -> ServiceResult<Events<InputEvent>> {
            self.0.refuse()
        }

        fn pointer_location(&self) -> Option<Point> {
            None
        }

        fn capture_keys(&self, _capture: bool) -> ServiceResult<()> {
            self.0.refuse()
        }
    }

    refusing!(NoHotkeyService, "Perry can’t register global shortcuts here");

    pub struct NoHotkeys(NoHotkeyService, Quiet<HotkeyEvent>);

    impl NoHotkeys {
        pub fn new(cause: impl std::fmt::Display) -> Self {
            Self(NoHotkeyService::new(cause), Quiet::default())
        }
    }

    impl GlobalHotkeys for NoHotkeys {
        fn register(&self, _id: &str, _chord: Chord) -> ServiceResult<()> {
            self.0.refuse()
        }

        fn unregister(&self, _id: &str) {}

        fn events(&self) -> Events<HotkeyEvent> {
            self.1.subscribe()
        }
    }

    pub struct NoSpeechToText;

    impl SpeechToText for NoSpeechToText {
        fn supports_on_device(&self) -> bool {
            false
        }

        fn supported_languages(&self) -> Vec<String> {
            Vec::new()
        }

        fn stream(
            &self,
            _audio: Events<AudioFrames>,
            _language: Option<&str>,
        ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
            Err(ServiceError::NotAvailable(
                "Speech recognition is missing from this installation. Reinstall Perry.".into(),
            ))
        }
    }

    pub struct NoPdfText;

    impl PdfText for NoPdfText {
        fn text(&self, _path: &Path) -> ServiceResult<String> {
            Err(ServiceError::NotAvailable("The PDF reader is missing from this installation. Reinstall Perry.".into()))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_missing_service_refuses_with_its_cause_instead_of_reporting_success() {
            let refused = ServiceError::NotAvailable("Perry can’t type into other apps here (no bus)".into());
            assert_eq!(NoTextInsertion::new("no bus").insert("hello", None), Err(refused));
            assert!(NoHotkeys::new("no bus").register("talk", Chord { key_code: 0, modifiers: 0 }).is_err());
            assert!(NoInput::new("no bus").capture_keys(true).is_err());
        }
    }
}

pub struct Built {
    pub platform: Platform,
    pub config: EngineConfig,
    pub doubles: Vec<&'static str>,
}

/// The services the shell uses as well as the engine, and the stand-ins among them.
#[derive(Clone)]
pub struct Shared {
    pub workspace: Arc<dyn Workspace>,
    pub auth: Arc<SystemAuthSession>,
    pub urls: Arc<dyn UrlOpener>,
    pub doubles: Vec<&'static str>,
}

pub fn shared() -> Shared {
    #[cfg(target_os = "linux")]
    let mut doubles = Vec::new();
    #[cfg(windows)]
    let doubles = Vec::new();
    #[cfg(target_os = "linux")]
    let workspace = real(
        "workspace",
        &mut doubles,
        perry_platform::workspace::SystemWorkspace::connect().map(|w| Arc::new(w) as Arc<dyn Workspace>),
        |_| Arc::new(testing::workspace::MemoryWorkspace::default()),
    );
    #[cfg(windows)]
    let workspace: Arc<dyn Workspace> = Arc::new(perry_platform::workspace::SystemWorkspace::new());
    let urls: Arc<dyn UrlOpener> = Arc::new(SystemUrlOpener);
    Shared { workspace, auth: Arc::new(SystemAuthSession::new(urls.clone())), urls, doubles }
}

fn real<T, E: std::fmt::Display>(
    name: &'static str,
    doubles: &mut Vec<&'static str>,
    built: Result<T, E>,
    stand_in: impl FnOnce(E) -> T,
) -> T {
    built.unwrap_or_else(|error| {
        eprintln!("perry: {name} unavailable, using a stand-in: {error}");
        doubles.push(name);
        stand_in(error)
    })
}

/// Perry's downloaded voice once it is installed, else the system's. Which one is decided on
/// every call, so a download takes effect without a restart.
struct DownloadedVoiceFirst {
    installed: Box<dyn Fn() -> bool + Send + Sync>,
    downloaded: Arc<dyn TextToSpeech>,
    system: Arc<dyn TextToSpeech>,
}

impl DownloadedVoiceFirst {
    fn current(&self) -> &dyn TextToSpeech {
        if (self.installed)() { self.downloaded.as_ref() } else { self.system.as_ref() }
    }
}

impl TextToSpeech for DownloadedVoiceFirst {
    fn voices(&self) -> Vec<Voice> {
        self.current().voices()
    }

    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>> {
        self.current().speak(text, voice, rate)
    }

    fn warm(&self) {
        self.current().warm();
    }
}

fn downloaded_voice_first(helper: PathBuf, models: PathBuf, system: Arc<dyn TextToSpeech>) -> Arc<dyn TextToSpeech> {
    let downloaded = Arc::new(HelperTextToSpeech::new(Arc::new(SystemProcessLauncher), helper.clone(), models.clone()));
    let checked = downloaded.clone();
    Arc::new(DownloadedVoiceFirst {
        installed: Box::new(move || {
            helper.is_file() && models.join(perry_voice::tts::kokoro::MARKER).is_file() && checked.is_installed()
        }),
        downloaded,
        system,
    })
}

pub fn build(overrides: LaunchOverrides, shared: Shared) -> Built {
    let Shared { workspace, auth, urls, mut doubles } = shared;
    let protected = perry_core::protected_apps::protected_check();
    let support = perry_brain::mcp::server::socket_auth::support_directory();
    let defaults_path = JsonFileDefaults::user_path();
    let defaults: Arc<dyn Defaults> = match &defaults_path {
        Some(path) => Arc::new(JsonFileDefaults::new(path.clone(), Arc::new(StdFileSystem))),
        None => {
            doubles.push("defaults");
            Arc::new(MemoryDefaults::default())
        }
    };

    #[cfg(target_os = "linux")]
    let permissions: Arc<dyn PermissionProbe> = Arc::new(perry_platform::permissions::LinuxPermissionProbe);
    #[cfg(windows)]
    let permissions: Arc<dyn PermissionProbe> = Arc::new(perry_platform::permissions::WindowsPermissionProbe);

    #[cfg(target_os = "linux")]
    let secrets: Arc<dyn perry_platform::secrets::SecretStore> = real(
        "secrets",
        &mut doubles,
        perry_platform::secrets::SecretServiceStore::connect()
            .map(|s| Arc::new(s) as Arc<dyn perry_platform::secrets::SecretStore>),
        |error| Arc::new(UnavailableSecretStore::new(error)),
    );
    #[cfg(windows)]
    let secrets: Arc<dyn perry_platform::secrets::SecretStore> = real(
        "secrets",
        &mut doubles,
        perry_platform::secrets::CredentialManagerStore::new()
            .map(|s| Arc::new(s) as Arc<dyn perry_platform::secrets::SecretStore>),
        |error| Arc::new(UnavailableSecretStore::new(error)),
    );

    #[cfg(target_os = "linux")]
    let clipboard: Arc<dyn perry_platform::clipboard::Clipboard> = real(
        "clipboard",
        &mut doubles,
        perry_platform::clipboard::SystemClipboard::connect()
            .map(|c| Arc::new(c) as Arc<dyn perry_platform::clipboard::Clipboard>),
        |_| Arc::new(unavailable::NoClipboard),
    );
    #[cfg(windows)]
    let clipboard: Arc<dyn perry_platform::clipboard::Clipboard> =
        Arc::new(perry_platform::clipboard::SystemClipboard::new());

    #[cfg(target_os = "linux")]
    let accessibility_built = perry_platform::accessibility::SystemAccessibility::connect(protected.clone());
    #[cfg(windows)]
    let accessibility_built = perry_platform::accessibility::SystemAccessibility::start(protected.clone());
    let accessibility: Arc<dyn perry_platform::accessibility::Accessibility> = real(
        "accessibility",
        &mut doubles,
        accessibility_built.map(|a| Arc::new(a) as Arc<dyn perry_platform::accessibility::Accessibility>),
        |error| Arc::new(unavailable::NoAccessibility::new(error)),
    );

    #[cfg(target_os = "linux")]
    let notifier_built = perry_platform::notifier::SystemNotifier::new();
    #[cfg(windows)]
    let notifier_built = perry_platform::notifier::SystemNotifier::new("dev.perry.perry", "Perry");
    let notifier: Arc<dyn perry_platform::notifier::Notifier> = match crate::lab::LabNotifier::configured() {
        Some(lab) => {
            doubles.push("notifier (lab file)");
            Arc::new(lab)
        }
        None => real(
            "notifier",
            &mut doubles,
            notifier_built.map(|n| Arc::new(n) as Arc<dyn perry_platform::notifier::Notifier>),
            |error| Arc::new(unavailable::NoNotifier::new(error)),
        ),
    };

    let displays: Arc<dyn Displays> =
        real("displays", &mut doubles, SystemDisplays::start().map(|d| Arc::new(d) as Arc<dyn Displays>), |_| {
            Arc::new(testing::displays::FixedDisplays::default())
        });
    let executable = std::env::current_exe().unwrap_or_default();
    let host_directory = perry_platform::host_directory();
    let resources_directory = host_directory.join("resources");
    let workers = Arc::new(ScreenWorkerService::bundled(BundledDrivers {
        resources_directory: resources_directory.clone(),
        host_directory: host_directory.clone(),
        support_directory: Some(support.clone()),
        host_bundle_id: Some("dev.perry.perry".into()),
        workspace: workspace.clone(),
        code_identity: Arc::new(SystemCodeIdentity),
    }));

    let input: Arc<dyn perry_platform::input::InputMonitor> = real(
        "input",
        &mut doubles,
        perry_platform::input::SystemInputMonitor::start()
            .map(|i| Arc::new(i) as Arc<dyn perry_platform::input::InputMonitor>),
        |error| Arc::new(unavailable::NoInput::new(error)),
    );

    let speech_to_text: Arc<dyn perry_platform::speech_to_text::SpeechToText> =
        match SpeechHelper::beside_executable(Arc::new(SystemProcessLauncher)) {
            Some(helper) => Arc::new(HelperSpeechToText { helper }),
            None => {
                eprintln!(
                    "perry: speech_to_text unavailable: {} is not beside Perry",
                    perry_platform::speech_to_text::helper::HELPER_NAME
                );
                doubles.push("speech_to_text");
                Arc::new(unavailable::NoSpeechToText)
            }
        };
    #[cfg(target_os = "linux")]
    let insertion_built = perry_platform::text_insertion::SystemTextInsertion::connect(protected.clone());
    #[cfg(windows)]
    let insertion_built = perry_platform::text_insertion::SystemTextInsertion::start(protected.clone());
    let text_insertion: Arc<dyn perry_platform::text_insertion::TextInsertion> = real(
        "text_insertion",
        &mut doubles,
        insertion_built.map(|t| Arc::new(t) as Arc<dyn perry_platform::text_insertion::TextInsertion>),
        |error| Arc::new(unavailable::NoTextInsertion::new(error)),
    );
    let voices = perry_voice::tts::kokoro::models_directory(support.parent().unwrap_or(&support));
    #[cfg(windows)]
    let installed_voice: Arc<dyn TextToSpeech> = Arc::new(perry_platform::text_to_speech::WindowsTextToSpeech);
    #[cfg(not(windows))]
    let installed_voice: Arc<dyn TextToSpeech> =
        Arc::new(perry_platform::text_to_speech::LinuxSystemTextToSpeech::default());
    let system_speech = downloaded_voice_first(
        host_directory.join(perry_platform::text_to_speech::VOICE_HELPER_NAME),
        voices,
        installed_voice,
    );

    let voice = VoicePlatform {
        audio_input: match crate::lab::FedAudioInput::configured() {
            Some(fed) => {
                doubles.push("audio_input (lab samples)");
                Arc::new(fed)
            }
            None => Arc::new(perry_platform::audio_input::SystemAudioInput::new(permissions.clone())),
        },
        speech_to_text,
        languages: Arc::new(WhatlangDetector),
        audio_output: match crate::lab::LabSpeaker::configured() {
            Some(speaker) => {
                doubles.push("audio_output (lab speaker)");
                Arc::new(speaker)
            }
            None => Arc::new(perry_platform::audio_output::SystemAudioOutput::default()),
        },
        system_speech: crate::lab::LabSpeaker::voiced(system_speech),
        text_insertion,
        window_capture: Arc::new(perry_platform::window_capture::SystemWindowCapture::new(protected)),
        auth,
        local_socket: Arc::new(SystemLocalSocket),
    };
    #[cfg(target_os = "linux")]
    let calendar: Arc<dyn perry_platform::calendar::Calendar> =
        Arc::new(perry_platform::calendar::EdsCalendar::new(&support.join("calendar-consent")));
    #[cfg(windows)]
    let calendar: Arc<dyn perry_platform::calendar::Calendar> = Arc::new(match crate::lab::lab_calendar() {
        Some(name) => {
            perry_platform::calendar::AppointmentCalendar::new(&support.join("calendar-consent")).only_calendar(name)
        }
        None => perry_platform::calendar::AppointmentCalendar::new(&support.join("calendar-consent")),
    });
    let session_monitor: Arc<dyn perry_platform::session_monitor::SessionMonitor> = real(
        "session_monitor",
        &mut doubles,
        perry_platform::session_monitor::SystemSessionMonitor::start()
            .map(|m| Arc::new(m) as Arc<dyn perry_platform::session_monitor::SessionMonitor>),
        |_| Arc::new(testing::session_monitor::ScriptedSessionMonitor::default()),
    );
    let hotkeys: Arc<dyn perry_platform::global_hotkeys::GlobalHotkeys> = real(
        "hotkeys",
        &mut doubles,
        perry_platform::global_hotkeys::SystemGlobalHotkeys::start()
            .map(|h| Arc::new(h) as Arc<dyn perry_platform::global_hotkeys::GlobalHotkeys>),
        |error| Arc::new(unavailable::NoHotkeys::new(error)),
    );
    #[cfg(target_os = "linux")]
    let system_hotkeys: Arc<dyn perry_platform::SystemHotkeys> = Arc::new(perry_platform::hotkeys::LinuxSystemHotkeys);
    #[cfg(windows)]
    let system_hotkeys: Arc<dyn perry_platform::SystemHotkeys> =
        Arc::new(perry_platform::hotkeys::WindowsSystemHotkeys);
    #[cfg(target_os = "linux")]
    let login_item = perry_platform::login_item::SystemLoginItem::new("dev.perry.perry", &executable);
    #[cfg(windows)]
    let login_item = perry_platform::login_item::SystemLoginItem::new("Perry", &executable);
    let pdf_library = resources_directory.join("pdfium");
    let pdf_helper = host_directory.join(if cfg!(windows) { "perry-pdf-text.exe" } else { "perry-pdf-text" });
    let pdf: Arc<dyn perry_platform::pdf_text::PdfText> = if pdf_helper.is_file()
        && pdf_library.join(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" }).is_file()
    {
        Arc::new(perry_platform::pdf_text::PdfiumText::new(&pdf_helper, &pdf_library))
    } else {
        doubles.push("pdf_text");
        Arc::new(unavailable::NoPdfText)
    };
    let updater = update_feed().and_then(|feed| match perry_platform::updater::VelopackUpdater::new(&feed) {
        Ok(updater) => Some(Arc::new(updater) as Arc<dyn perry_platform::updater::Updater>),
        Err(error) => {
            eprintln!("perry: updates are off: {error}");
            None
        }
    });
    let platform = Platform {
        defaults,
        workspace,
        permissions,
        urls,
        focus: Arc::new(SystemFocusMode),
        secrets,
        clipboard,
        accessibility,
        pdf,
        notifier,
        workers,
        input,
        voice,
        calendar,
        displays,
        session_monitor,
        hotkeys,
        system_hotkeys,
        machine: Arc::new(perry_platform::machine_probe::SystemMachineProbe),
        updater: updater.clone(),
        login_item: Arc::new(login_item),
    };
    let home = home_directory();
    let temporary = std::env::temp_dir();
    let config = EngineConfig {
        caches_directory: Some(caches_directory(&home)),
        support_directory: Some(support),
        home_directory: home,
        temporary_directory: temporary,
        defaults_path,
        version: env!("CARGO_PKG_VERSION").into(),
        build: option_env!("PERRY_BUILD").unwrap_or("0").into(),
        platform_detail: platform_detail(),
        resources_directory: Some(resources_directory),
        has_updater: updater.is_some(),
        overrides,
    };
    Built { platform, config, doubles }
}

#[cfg(target_os = "linux")]
fn platform_detail() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map(|value| value.trim_matches('"').to_owned())
        .unwrap_or_else(|| "Linux".into());
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    format!("{name} (kernel {})", kernel.trim())
}

#[cfg(windows)]
fn platform_detail() -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd")
        .args(["/c", "ver"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .ok()
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "Windows".into())
}

fn update_feed() -> Option<perry_platform::updater::UpdateFeed> {
    let url = option_env!("PERRY_UPDATE_URL")?;
    let key = option_env!("PERRY_UPDATE_PUBLIC_KEY")?;
    let feed = perry_platform::updater::UpdateFeed::new(url, key);
    if feed.is_none() {
        eprintln!("perry: PERRY_UPDATE_URL or PERRY_UPDATE_PUBLIC_KEY is not a valid feed; updates are off");
    }
    feed
}

fn home_directory() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn caches_directory(home: &std::path::Path) -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"))
            .join("Perry")
            .join("Caches")
    } else {
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".cache")).join("perry")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use perry_platform::testing::text_to_speech::RecordingTextToSpeech;

    use super::*;

    #[test]
    fn a_voice_downloaded_while_perry_runs_is_used_without_a_restart() {
        let (downloaded, system) =
            (Arc::new(RecordingTextToSpeech::default()), Arc::new(RecordingTextToSpeech::default()));
        let installed = Arc::new(AtomicBool::new(false));
        let ready = installed.clone();
        let voice = DownloadedVoiceFirst {
            installed: Box::new(move || ready.load(Ordering::SeqCst)),
            downloaded: downloaded.clone(),
            system: system.clone(),
        };
        voice.speak("before", None, 1.0).unwrap();
        installed.store(true, Ordering::SeqCst);
        voice.speak("after", None, 1.0).unwrap();
        assert_eq!(system.spoken.lock().unwrap().iter().map(|said| said.0.as_str()).collect::<Vec<_>>(), ["before"]);
        assert_eq!(downloaded.spoken.lock().unwrap().iter().map(|said| said.0.as_str()).collect::<Vec<_>>(), ["after"]);
    }
}
