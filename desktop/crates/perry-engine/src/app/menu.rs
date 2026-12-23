//! `StatusMenuController`: the tray menu. Each item's id is the `ShellEvent` it sends, as JSON.

use perry_contract::event::ShellEvent;
use perry_contract::state::home::Selection;
use perry_contract::ui::{MenuItem, MenuModel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuState {
    pub background_task_count: usize,
    pub is_recording: bool,
    pub has_updater: bool,
}

fn action(event: &ShellEvent, title: &str, key: Option<&str>) -> MenuItem {
    MenuItem::Action {
        id: serde_json::to_string(event).unwrap_or_default(),
        title: title.to_owned(),
        enabled: true,
        key_equivalent: key.map(str::to_owned),
    }
}

pub fn menu(state: MenuState) -> MenuModel {
    let mut items =
        vec![action(&ShellEvent::Wake, "Talk to Perry", None), action(&ShellEvent::TypeGesture, "Ask Perry…", None)];
    if state.background_task_count > 0 {
        items.push(action(
            &ShellEvent::Select { selection: Some(Selection::Tasks) },
            &format!("Tasks ({})", state.background_task_count),
            None,
        ));
    }
    items.push(action(
        &ShellEvent::RoutineToggleRecording,
        if state.is_recording { "Stop recording" } else { "Record a routine…" },
        None,
    ));
    items.push(MenuItem::Separator);
    items.push(action(&ShellEvent::OpenSettings { page: None }, "Settings…", Some(",")));
    items.push(MenuItem::Separator);
    if state.has_updater {
        items.push(action(&ShellEvent::CheckForUpdates, "Update Perry", None));
    }
    items.push(action(&ShellEvent::Quit, "Quit Perry", Some("q")));
    MenuModel { items }
}
