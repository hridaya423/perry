//! What the engine asks of the shell. `perry-app` implements it over Tauri;
//! tests use `testing::shell::RecordingShell`.

use perry_contract::bridge::StateUpdate;
use perry_contract::ui::{Cue, MenuModel, UiCommand, WindowKind};
use perry_platform::geometry::Rect;
use perry_platform::workspace::AppRef;

/// Called only on the main actor. Every method returns at once; the shell
/// carries the request out on its own thread.
pub trait Shell {
    /// `SessionPanelPresenter.show`: the notch window on `screen` (a
    /// `Display::id`, or the screen under the pointer when `None`).
    fn show_notch(&self, screen: Option<&str>, activate: bool, peek: bool);
    fn hide_notch(&self);
    fn place_notch(&self, frame: Rect);
    fn focus_notch_without_activating(&self);
    /// Gives focus back to the app that had it before Perry asked something.
    fn reactivate(&self, app: &AppRef);
    fn open_window(&self, kind: WindowKind);
    fn close_window(&self, kind: WindowKind);
    fn play_cue(&self, cue: Cue);
    fn set_tray_menu(&self, menu: MenuModel);
    fn ui(&self, window: WindowKind, command: UiCommand);
    fn quit(&self);
    fn relaunch(&self);
    /// Asks where to save `contents`, suggesting `suggested_name`, writes it there, and tells the
    /// person whether it worked. Shells without a save panel ignore it.
    fn save_file(&self, suggested_name: &str, contents: Vec<u8>) {
        let _ = (suggested_name, contents);
    }
    /// Opens a file or folder in its default app. The engine passes only paths it listed.
    fn open_path(&self, path: &std::path::Path) {
        let _ = path;
    }
    /// Shows `path` selected in File Explorer or the file manager.
    fn reveal_path(&self, path: &std::path::Path) {
        let _ = path;
    }
    /// Sends one slice's new value to the windows that subscribed to it.
    fn publish(&self, update: StateUpdate);
}
