
use perry_contract::event::ShellEvent;
use perry_contract::ui::{MenuItem, MenuModel};
use tauri::image::Image;
use tauri::menu::{Menu, MenuEvent, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{App, AppHandle, Manager, Wry};

use crate::bridge::TauriShell;
use crate::host::Host;

const TRAY_ID: &str = "perry";

/// Plan section 8, decision 6: a tray icon for Quit and Settings. On Linux it
/// shows only where a StatusNotifierItem host runs, and only with
/// libayatana-appindicator installed; without it Perry runs without a tray.
pub fn create(app: &App, shell: &TauriShell) {
    app.on_menu_event(post);
    if !perry_platform::status_notifier::available() {
        eprintln!("perry: no tray icon: install libayatana-appindicator3-1 for one");
        return;
    }
    let handle = app.handle().clone();
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(&handle)));
    match built {
        Ok(Ok(_)) => {
            if let Some(menu) = shell.menu() {
                apply(&handle, &menu);
            }
        }
        Ok(Err(error)) => eprintln!("perry: no tray icon: {error}"),
        Err(_) => eprintln!("perry: no tray icon: the system has no status notifier library"),
    }
}

fn build(app: &AppHandle) -> tauri::Result<TrayIcon> {
    let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Perry")
        .show_menu_on_left_click(true)
        .build(app)
}

/// Every menu's items, the tray's and each popup's, carry the serialized `ShellEvent` they send.
fn post(app: &AppHandle, event: MenuEvent) {
    match serde_json::from_str::<ShellEvent>(event.id().as_ref()) {
        Ok(shell_event) => {
            let _ = app.state::<Host>().post(shell_event);
        }
        Err(error) => eprintln!("perry: menu item {} is not an event: {error}", event.id().as_ref()),
    }
}

/// The engine's menu, item by item. Each action's id is the serialized
/// `ShellEvent` the item sends.
pub fn apply(app: &AppHandle, model: &MenuModel) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    match menu(app, model) {
        Ok(menu) => {
            let _ = tray.set_menu(Some(menu));
        }
        Err(error) => eprintln!("perry: tray menu not built: {error}"),
    }
}

pub fn menu(app: &AppHandle, model: &MenuModel) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for item in &model.items {
        match item {
            MenuItem::Action { id, title, enabled, .. } => {
                menu.append(&MenuItemBuilder::with_id(id.as_str(), title).enabled(*enabled).build(app)?)?;
            }
            MenuItem::Separator => menu.append(&PredefinedMenuItem::separator(app)?)?,
        }
    }
    Ok(menu)
}
