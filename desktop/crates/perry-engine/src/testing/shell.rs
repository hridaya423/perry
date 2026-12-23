use std::cell::RefCell;

use perry_contract::bridge::StateUpdate;
use perry_contract::ui::{Cue, MenuModel, UiCommand, WindowKind};
use perry_platform::geometry::Rect;
use perry_platform::workspace::AppRef;

use crate::shell::Shell;

/// One call to the shell, as `RecordingShell` saw it.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellCall {
    ShowNotch { screen: Option<String>, activate: bool, peek: bool },
    HideNotch,
    PlaceNotch(Rect),
    FocusNotchWithoutActivating,
    Reactivate(AppRef),
    OpenWindow(WindowKind),
    CloseWindow(WindowKind),
    PlayCue(Cue),
    SetTrayMenu(MenuModel),
    Ui(WindowKind, UiCommand),
    Quit,
    Relaunch,
    SaveFile { name: String, contents: Vec<u8> },
    OpenPath(std::path::PathBuf),
    RevealPath(std::path::PathBuf),
    Publish(StateUpdate),
}

/// Records every call, in order.
#[derive(Debug, Default)]
pub struct RecordingShell {
    pub calls: RefCell<Vec<ShellCall>>,
}

impl RecordingShell {
    pub fn calls(&self) -> Vec<ShellCall> {
        self.calls.borrow().clone()
    }

    /// The published updates, in order.
    pub fn published(&self) -> Vec<StateUpdate> {
        self.calls
            .borrow()
            .iter()
            .filter_map(|call| match call {
                ShellCall::Publish(update) => Some(update.clone()),
                _ => None,
            })
            .collect()
    }

    /// Every call except state publication.
    pub fn commands(&self) -> Vec<ShellCall> {
        self.calls.borrow().iter().filter(|call| !matches!(call, ShellCall::Publish(_))).cloned().collect()
    }

    fn record(&self, call: ShellCall) {
        self.calls.borrow_mut().push(call);
    }
}

impl Shell for RecordingShell {
    fn show_notch(&self, screen: Option<&str>, activate: bool, peek: bool) {
        self.record(ShellCall::ShowNotch { screen: screen.map(str::to_owned), activate, peek });
    }

    fn hide_notch(&self) {
        self.record(ShellCall::HideNotch);
    }

    fn place_notch(&self, frame: Rect) {
        self.record(ShellCall::PlaceNotch(frame));
    }

    fn focus_notch_without_activating(&self) {
        self.record(ShellCall::FocusNotchWithoutActivating);
    }

    fn reactivate(&self, app: &AppRef) {
        self.record(ShellCall::Reactivate(app.clone()));
    }

    fn open_window(&self, kind: WindowKind) {
        self.record(ShellCall::OpenWindow(kind));
    }

    fn close_window(&self, kind: WindowKind) {
        self.record(ShellCall::CloseWindow(kind));
    }

    fn play_cue(&self, cue: Cue) {
        self.record(ShellCall::PlayCue(cue));
    }

    fn set_tray_menu(&self, menu: MenuModel) {
        self.record(ShellCall::SetTrayMenu(menu));
    }

    fn ui(&self, window: WindowKind, command: UiCommand) {
        self.record(ShellCall::Ui(window, command));
    }

    fn quit(&self) {
        self.record(ShellCall::Quit);
    }

    fn relaunch(&self) {
        self.record(ShellCall::Relaunch);
    }

    fn save_file(&self, suggested_name: &str, contents: Vec<u8>) {
        self.record(ShellCall::SaveFile { name: suggested_name.to_owned(), contents });
    }

    fn open_path(&self, path: &std::path::Path) {
        self.record(ShellCall::OpenPath(path.to_path_buf()));
    }

    fn reveal_path(&self, path: &std::path::Path) {
        self.record(ShellCall::RevealPath(path.to_path_buf()));
    }

    fn publish(&self, update: StateUpdate) {
        self.record(ShellCall::Publish(update));
    }
}
