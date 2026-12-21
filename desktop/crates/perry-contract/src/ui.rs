//! Commands from the engine to one window, and the shell's window kinds.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Notch,
    PermissionHelper,
}

/// Focus changes a Mac view made through `@FocusState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiCommand {
    FocusComposer,
    FocusSearch,
    ScrollToLatest,
    FocusSteeringField,
    FocusPhraseField,
}

/// `SoundPlayer.Cue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Cue {
    Wake,
    Send,
    Receive,
    Done,
    Fail,
}

/// One item of the tray or "more" menu, built by `AppController.buildMenu`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MenuItem {
    Action { id: String, title: String, enabled: bool, key_equivalent: Option<String> },
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct MenuModel {
    pub items: Vec<MenuItem>,
}
