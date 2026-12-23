use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use perry_contract::bridge::{DispatchError, Snapshot, StateUpdate};
use perry_contract::event::ShellEvent;
use perry_contract::state::{SliceId, SliceValue};
use perry_contract::ui::{Cue, MenuModel, UiCommand, WindowKind};
use perry_engine::shell::Shell;
use perry_platform::geometry::Rect;
use perry_platform::workspace::AppRef;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::host::Host;
use crate::notch;

pub const STATE_EVENT: &str = "perry:state";
pub const UI_EVENT: &str = "perry:ui";
pub const NOTICE_EVENT: &str = "perry:notice";

pub fn label(kind: WindowKind) -> &'static str {
    match kind {
        WindowKind::Notch => "notch",
        WindowKind::PermissionHelper => "permission_helper",
    }
}

const CUE_VOLUME: f32 = 0.45;

/// The engine's `Shell` over Tauri. Every method returns at once; window work
/// runs on Tauri's main thread. Clones share one shell.
#[derive(Clone)]
pub struct TauriShell {
    app: AppHandle,
    subscriptions: Arc<Mutex<BTreeMap<String, BTreeSet<SliceId>>>>,
    menu: Arc<Mutex<Option<MenuModel>>>,
    overlay: Option<std::sync::mpsc::Sender<crate::overlay::Message>>,
    state_log: Option<Arc<crate::lab::StateLog>>,
    audio: Arc<dyn perry_platform::audio_output::AudioOutput>,
}

impl TauriShell {
    pub fn new(app: AppHandle, overlay: Option<std::sync::mpsc::Sender<crate::overlay::Message>>) -> Self {
        Self {
            app,
            subscriptions: Arc::default(),
            menu: Arc::default(),
            overlay,
            state_log: crate::lab::StateLog::open().map(Arc::new),
            audio: match crate::lab::LabSpeaker::configured() {
                Some(speaker) => Arc::new(speaker),
                None => Arc::new(perry_platform::audio_output::SystemAudioOutput::default()),
            },
        }
    }

    pub fn notice(&self, text: &str) {
        if let Err(error) = self.app.emit_to(label(WindowKind::Notch), NOTICE_EVENT, text) {
            eprintln!("perry: notice not sent: {error}");
        }
    }

    fn subscribe(&self, window: &str, slices: &[SliceId]) {
        self.subscriptions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(window.to_owned(), slices.iter().copied().collect());
    }

    pub fn menu(&self) -> Option<MenuModel> {
        self.menu.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    fn on_main(&self, work: impl FnOnce(&AppHandle) + Send + 'static) {
        let app = self.app.clone();
        if let Err(error) = self.app.run_on_main_thread(move || work(&app)) {
            eprintln!("perry: the window thread is gone: {error}");
        }
    }

    fn window(app: &AppHandle, kind: WindowKind) -> Option<WebviewWindow> {
        app.get_webview_window(label(kind))
    }
}

impl Shell for TauriShell {
    fn show_notch(&self, screen: Option<&str>, activate: bool, peek: bool) {
        let screen = screen.map(str::to_owned);
        self.on_main(move |app| notch::show(app, screen.as_deref(), activate, peek));
    }

    fn hide_notch(&self) {
        self.on_main(notch::hide);
    }

    fn place_notch(&self, frame: Rect) {
        self.on_main(move |app| notch::place(app, frame));
    }

    fn focus_notch_without_activating(&self) {
        self.on_main(notch::focus_without_activating);
    }

    fn reactivate(&self, app: &AppRef) {
        let Some(workspace) = self.app.try_state::<Arc<dyn perry_platform::workspace::Workspace>>() else { return };
        let (workspace, app) = (workspace.inner().clone(), app.clone());
        std::thread::spawn(move || {
            if let Err(error) = workspace.activate(&app) {
                eprintln!("perry: {} did not come back to the front: {error}", app.name);
            }
        });
    }

    fn open_window(&self, kind: WindowKind) {
        self.on_main(move |app| {
            if kind == WindowKind::PermissionHelper {
                notch::open_permission_helper(app);
            } else if let Some(window) = Self::window(app, kind) {
                let _ = window.show();
            }
        });
    }

    fn close_window(&self, kind: WindowKind) {
        self.on_main(move |app| {
            if let Some(window) = Self::window(app, kind) {
                if kind == WindowKind::PermissionHelper {
                    let _ = window.close();
                } else {
                    let _ = window.hide();
                }
            }
        });
    }

    /// Cues play natively, as `NSSound` does on the Mac: an `<audio>` element would start
    /// GStreamer in the page, and its first plugin-registry scan freezes the page for seconds.
    fn play_cue(&self, cue: Cue) {
        let sound: &'static [u8] = match cue {
            Cue::Wake => include_bytes!("../sounds/wake.wav"),
            Cue::Send => include_bytes!("../sounds/send.wav"),
            Cue::Receive => include_bytes!("../sounds/receive.wav"),
            Cue::Done => include_bytes!("../sounds/done.wav"),
            Cue::Fail => include_bytes!("../sounds/fail.wav"),
        };
        let output = self.audio.clone();
        std::thread::spawn(move || {
            let Some((samples, rate)) = perry_platform::audio_output::decode_wav(sound) else { return };
            let samples = samples.into_iter().map(|sample| sample * CUE_VOLUME).collect();
            if let Err(error) = output.play(samples, rate) {
                eprintln!("perry: cue {cue:?} did not play: {error}");
            }
        });
    }

    fn set_tray_menu(&self, menu: MenuModel) {
        *self.menu.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(menu.clone());
        self.on_main(move |app| crate::tray::apply(app, &menu));
    }

    fn ui(&self, window: WindowKind, command: UiCommand) {
        if let Err(error) = self.app.emit_to(label(window), UI_EVENT, command) {
            eprintln!("perry: ui command not sent: {error}");
        }
    }

    fn quit(&self) {
        self.app.exit(0);
    }

    fn relaunch(&self) {
        self.app.restart();
    }

    fn save_file(&self, suggested_name: &str, contents: Vec<u8>) {
        let shell = self.clone();
        let name = suggested_name.to_owned();
        let owner = owner_handle(Self::window(&self.app, WindowKind::Notch).as_ref());
        std::thread::spawn(move || match crate::save::ask_and_write(owner, &name, &contents) {
            Ok(Some(_)) => shell.notice("Redacted diagnostics exported."),
            Ok(None) => {}
            Err(error) => shell.notice(&format!("Perry couldn’t save {name}: {error}")),
        });
    }

    fn open_path(&self, path: &std::path::Path) {
        let path = path.to_owned();
        std::thread::spawn(move || crate::files::open(&path));
    }

    fn reveal_path(&self, path: &std::path::Path) {
        let path = path.to_owned();
        std::thread::spawn(move || crate::files::reveal(&path));
    }

    fn publish(&self, update: StateUpdate) {
        if let Some(log) = &self.state_log {
            log.write(&update);
        }
        if let Some(overlay) = &self.overlay {
            let message = match &update.value {
                SliceValue::Overlay(state) => Some(crate::overlay::Message::State(state.clone())),
                SliceValue::Notch(notch) => {
                    Some(crate::overlay::Message::RestingEyes(notch.resting_eyes && !notch.open))
                }
                _ => None,
            };
            if let Some(message) = message {
                let _ = overlay.send(message);
            }
        }
        let slice = update.value.id();
        let windows: Vec<String> = self
            .subscriptions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .filter(|(_, slices)| slices.contains(&slice))
            .map(|(window, _)| window.clone())
            .collect();
        for window in windows {
            if let Err(error) = self.app.emit_to(window.as_str(), STATE_EVENT, &update) {
                eprintln!("perry: state for {window} not sent: {error}");
            }
        }
    }
}

/// `perry_snapshot`: subscribes the calling window to `slices` and returns
/// their values at one revision. Plan 2.6 rule 3: the page then applies only
/// `perry:state` events with a higher revision.
#[tauri::command]
pub async fn perry_snapshot(
    window: WebviewWindow,
    slices: Vec<SliceId>,
    host: State<'_, Host>,
    shell: State<'_, Arc<TauriShell>>,
) -> Result<Snapshot, DispatchError> {
    shell.subscribe(window.label(), &slices);
    perry_engine::maintenance::perf_log::mark(&format!("launch.snapshot.{}", window.label()));
    host.snapshot(slices).await
}

/// The engine's app menu (`set_tray_menu`), for the workspace's More button.
#[tauri::command]
pub fn perry_menu(shell: State<'_, Arc<TauriShell>>) -> Option<MenuModel> {
    shell.menu()
}

/// `perry_popup_menu`: a native menu at `(x, y)` in the calling window's logical points, as
/// SwiftUI's `Menu` pops an `NSMenu` under its button, free of the panel's bounds.
#[tauri::command]
pub fn perry_popup_menu(window: WebviewWindow, model: MenuModel, x: f64, y: f64) -> Result<(), String> {
    let menu = crate::tray::menu(window.app_handle(), &model).map_err(|error| error.to_string())?;
    window.popup_menu_at(&menu, tauri::LogicalPosition::new(x, y)).map_err(|error| error.to_string())
}

/// `perry_dispatch`: queues the event for the engine and returns before it is handled.
#[tauri::command]
pub fn perry_dispatch(event: ShellEvent, host: State<'_, Host>) -> Result<(), DispatchError> {
    host.post(event)
}

/// `perry_open_url`: a web or mail link from an answer, opened in the person's browser;
/// any other scheme is refused.
#[tauri::command]
pub fn perry_open_url(url: String) -> Result<(), String> {
    use perry_platform::url_opener::{SystemUrlOpener, UrlOpener};
    SystemUrlOpener.open(&url).map_err(|error| error.to_string())
}

/// `perry_open_terminal`: `BrainSettingsPage`'s Open Terminal, the person's terminal in their
/// home folder.
#[tauri::command]
pub fn perry_open_terminal() -> Result<(), String> {
    perry_platform::terminal::open().map_err(|error| error.to_string())
}

fn owner_handle(window: Option<&WebviewWindow>) -> Option<isize> {
    #[cfg(windows)]
    return window.and_then(|window| window.hwnd().ok()).map(|handle| handle.0 as isize);
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// `PrivacySettingsPage.chooseWorkspace`: the system folder picker over the calling window, opening in
/// `start`; the chosen folder, or `None` when the person cancels.
#[tauri::command]
pub async fn perry_choose_folder(window: WebviewWindow, start: Option<String>) -> Result<Option<String>, String> {
    let owner = owner_handle(Some(&window));
    tauri::async_runtime::spawn_blocking(move || choose_folder(owner, start.map(std::path::PathBuf::from)))
        .await
        .map_err(|error| error.to_string())?
        .map(|folder| folder.map(|path| path.to_string_lossy().into_owned()))
}

#[cfg(windows)]
fn choose_folder(
    owner: Option<isize>,
    start: Option<std::path::PathBuf>,
) -> Result<Option<std::path::PathBuf>, String> {
    perry_platform::file_dialog::choose_folder(owner, "Choose a work folder", "Use as work folder", start.as_deref())
}

#[cfg(not(windows))]
fn choose_folder(
    _owner: Option<isize>,
    start: Option<std::path::PathBuf>,
) -> Result<Option<std::path::PathBuf>, String> {
    let start = start
        .filter(|folder| folder.is_dir())
        .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    run_folder_picker(folder_pickers(&start))
}

#[cfg(not(windows))]
fn folder_pickers(start: &std::path::Path) -> [std::process::Command; 2] {
    let mut zenity = std::process::Command::new("zenity");
    let mut inside = std::ffi::OsString::from("--filename=");
    inside.push(start.join(""));
    zenity.args(["--file-selection", "--directory", "--title=Choose a work folder"]).arg(inside);
    let mut kdialog = std::process::Command::new("kdialog");
    kdialog.args(["--title", "Choose a work folder", "--getexistingdirectory"]).arg(start);
    [zenity, kdialog]
}

/// Asks with the first picker that is installed. Both exit with status 1 when the person cancels.
#[cfg(not(windows))]
fn run_folder_picker(
    pickers: impl IntoIterator<Item = std::process::Command>,
) -> Result<Option<std::path::PathBuf>, String> {
    use std::os::unix::ffi::OsStringExt;
    for mut picker in pickers {
        perry_platform::child_process::end_with_this_process(&mut picker);
        let output = match picker.output() {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("The folder picker did not start: {error}")),
        };
        let mut chosen = output.stdout;
        if chosen.last() == Some(&b'\n') {
            chosen.pop();
        }
        return match output.status.code() {
            Some(0) if !chosen.is_empty() => Ok(Some(std::ffi::OsString::from_vec(chosen).into())),
            Some(0 | 1) => Ok(None),
            _ => Err(format!("The folder picker failed: {}", String::from_utf8_lossy(&output.stderr).trim())),
        };
    }
    Err("Perry needs zenity or kdialog to choose a folder. Install one and try again.".into())
}

/// `perry_app_icon`: the icon of the app with this id, for routine rows; `None` when the
/// system has none to give.
#[tauri::command]
pub fn perry_app_icon(id: String) -> Option<(String, Vec<u8>)> {
    perry_platform::workspace::app_icon(&id).map(|icon| (icon.media_type.to_owned(), icon.bytes))
}

/// `CompactTargetChooser.applicationName`: the running app with this process,
/// else the running app with this id; `None` when neither runs.
#[tauri::command]
pub fn perry_application_name(
    process_id: Option<u32>,
    bundle_id: Option<String>,
    workspace: tauri::State<'_, Arc<dyn perry_platform::workspace::Workspace>>,
) -> Option<String> {
    let apps = workspace.running_apps();
    process_id
        .and_then(|pid| apps.iter().find(|app| app.process_id == pid))
        .or_else(|| bundle_id.as_deref().and_then(|id| apps.iter().find(|app| app.id.eq_ignore_ascii_case(id))))
        .map(|app| app.name.clone())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use std::process::Command;

    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn the_first_installed_picker_answers_and_a_cancel_is_not_an_error() {
        let missing = || Command::new("/nonexistent/perry-picker");
        assert_eq!(run_folder_picker([missing(), shell("echo '/home/a/My Work'")]), Ok(Some("/home/a/My Work".into())));
        assert_eq!(run_folder_picker([shell("exit 1"), shell("echo /other")]), Ok(None));
        assert!(run_folder_picker([shell("echo broken >&2; exit 5")]).unwrap_err().ends_with("broken"));
        assert!(run_folder_picker([missing()]).unwrap_err().contains("zenity or kdialog"));
    }
}
