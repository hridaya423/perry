//! Perry for Windows and Linux: the Tauri shell around the engine. The shell
//! renders contract state in webviews and forwards input as `ShellEvent`s; it
//! holds no product logic.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod bridge;
mod files;
mod fixture;
mod host;
mod lab;
mod notch;
mod overlay;
mod platform;
mod save;
mod scripted;
mod tray;

use std::sync::Arc;

use perry_brain::model_types::ModelProvider;
use perry_engine::maintenance::perf_log;
use perry_platform::deep_links::{DeepLinks, PERRY_SCHEME, SystemDeepLinks};
use perry_platform::single_instance::{Instance, SingleInstance, SystemSingleInstance};
use tauri::Manager;

fn main() {
    perry_platform::updater::run_startup_hooks();
    perf_log::mark("launch.main");
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let support = perry_brain::mcp::server::socket_auth::support_directory();
    let forwarded = match SystemSingleInstance::new(&support).and_then(|instance| {
        instance.acquire(arguments.clone()).map_err(|error| std::io::Error::other(error.to_string()))
    }) {
        Ok(Instance::Primary(forwarded)) => forwarded,
        Ok(Instance::Forwarded) => return,
        Err(error) => {
            eprintln!("perry: single instance unavailable, running alone: {error}");
            tokio::sync::mpsc::unbounded_channel().1
        }
    };
    let executable = std::env::current_exe().unwrap_or_default();
    let deep_links = Arc::new(SystemDeepLinks::new("dev.perry.perry", &executable));
    if let Err(error) = deep_links.register(PERRY_SCHEME) {
        eprintln!("perry: could not register {PERRY_SCHEME}: {error}");
    }
    let links = deep_links.incoming();
    deep_links.deliver(&arguments);
    perf_log::mark("launch.deep_links");

    let launch = fixture::Launch::parse(&arguments);
    let scripted = arguments.iter().any(|argument| argument == "--perry-scripted-model") || std::env::var_os("PERRY_SCRIPTED_MODEL").is_some();
    let script = match std::env::var_os("PERRY_SCRIPTED_SCRIPT") {
        Some(path) => scripted::ScriptedModel::load_script(std::path::Path::new(&path)).unwrap_or_else(|error| {
            eprintln!("perry: scripted model: {error}");
            Vec::new()
        }),
        None => Vec::new(),
    };
    let guide = std::env::var("PERRY_SCRIPTED_GUIDE")
        .map(|labels| labels.split(',').map(|label| label.trim().to_owned()).filter(|label| !label.is_empty()).collect())
        .unwrap_or_default();
    let model: Option<Arc<dyn ModelProvider>> = scripted
        .then(|| Arc::new(scripted::ScriptedModel::new(std::env::var("PERRY_SCRIPTED_REPLY").ok(), script, guide)) as Arc<dyn ModelProvider>);

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            bridge::perry_snapshot,
            bridge::perry_dispatch,
            bridge::perry_menu,
            bridge::perry_popup_menu,
            bridge::perry_application_name,
            bridge::perry_app_icon,
            bridge::perry_open_url,
            bridge::perry_open_terminal,
            bridge::perry_choose_folder,
            notch::perry_notch_metrics,
            notch::perry_notch_focus,
        ])
        .setup(move |app| {
            perf_log::mark("launch.setup");
            let handle = app.handle().clone();
            let shell = bridge::TauriShell::new(handle.clone(), Some(overlay::start()));
            app.manage(Arc::new(shell.clone()));
            notch::create(app)?;
            perf_log::mark("launch.notch");
            tray::create(app, &shell);
            perf_log::mark("launch.tray");
            let shared = platform::shared();
            perf_log::mark("launch.platform");
            app.manage(shared.workspace.clone());
            let auth = shared.auth.clone();
            let host = host::Host::start(shell, launch, model, shared);
            app.manage(host.clone());
            perf_log::mark("launch.host");
            lab::follow_control(host.clone());
            host::forward_launches(host.clone(), forwarded, deep_links, links, auth);
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|error| panic!("the Tauri runtime failed: {error}"));
}
