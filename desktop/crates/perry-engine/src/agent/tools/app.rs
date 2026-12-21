//! `AppTools`: app.launch.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_core::TrustTier;

use crate::onboarding::InstalledApp;
use futures::FutureExt;
use futures::future::BoxFuture;
use perry_platform::service::{ServiceError, ServiceResult};
use perry_platform::workspace::{AppRef, Workspace};

/// Starts an installed app that is not running, given the name or app id the model passed, and
/// resolves once it runs. `None` when nothing installed matches.
pub type AppLauncher =
    Arc<dyn Fn(Option<&str>, Option<&str>) -> Option<BoxFuture<'static, ServiceResult<AppRef>>> + Send + Sync>;

const LAUNCH_WAIT: Duration = Duration::from_secs(10);

fn matches_entry(entry: &InstalledApp, name: Option<&str>, app_id: Option<&str>) -> bool {
    let file_name = entry.entry.file_name().map(|file| file.to_string_lossy().into_owned()).unwrap_or_default();
    name.is_some_and(|name| entry.name.eq_ignore_ascii_case(name))
        || app_id.is_some_and(|id| {
            file_name.eq_ignore_ascii_case(id) || file_name.eq_ignore_ascii_case(&format!("{id}.desktop"))
        })
}

fn spawned(command: &mut std::process::Command) -> std::io::Result<()> {
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn start(entry: &std::path::Path) -> ServiceResult<()> {
    let started = if cfg!(windows) {
        spawned(std::process::Command::new("explorer.exe").arg(entry))
    } else {
        spawned(std::process::Command::new("gtk-launch").arg(entry.file_stem().unwrap_or_default())).or_else(|error| {
            match error.kind() {
                std::io::ErrorKind::NotFound => spawned(std::process::Command::new("gio").arg("launch").arg(entry)),
                _ => Err(error),
            }
        })
    };
    started.map_err(|error| ServiceError::Failed(error.to_string()))
}

/// Opens the matching Start menu shortcut or desktop entry, then waits for a new process of that
/// app to appear in the workspace.
pub fn installed_app_launcher(workspace: Arc<dyn Workspace>, installed: fn() -> Vec<InstalledApp>) -> AppLauncher {
    Arc::new(move |name, app_id| {
        let entry = installed().into_iter().find(|entry| matches_entry(entry, name, app_id))?;
        let workspace = workspace.clone();
        let app_id = app_id.map(str::to_owned);
        Some(
            async move {
                let before: Vec<u32> = workspace.running_apps().iter().map(|app| app.process_id).collect();
                start(&entry.entry)?;
                let deadline = Instant::now() + LAUNCH_WAIT;
                loop {
                    let started = find_running(&workspace.running_apps(), Some(&entry.name), app_id.as_deref())
                        .filter(|app| !before.contains(&app.process_id));
                    if let Some(app) = started {
                        return Ok(app);
                    }
                    if Instant::now() >= deadline {
                        return Err(ServiceError::Failed(format!("{} didn’t start", entry.name)));
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
            .boxed(),
        )
    })
}

pub struct AppTools {
    pub workspace: Arc<dyn Workspace>,
    pub launcher: Option<AppLauncher>,
}

impl AppTools {
    pub fn executors(self) -> Vec<Arc<dyn ToolExecutor>> {
        let schema = JsonValue::object([
            ("type", JsonValue::string("object")),
            (
                "properties",
                JsonValue::object([
                    ("name", JsonValue::object([("type", JsonValue::string("string"))])),
                    ("bundleID", JsonValue::object([("type", JsonValue::string("string"))])),
                ]),
            ),
        ]);
        vec![Arc::new(Launch {
            spec: ToolSpec::new("app.launch", "Launch or activate an app by name or bundle identifier.", schema)
                .tier(TrustTier::Yellow)
                .surfaces(&[ToolSurface::Agent]),
            tools: self,
        })]
    }
}

/// `findApp(named:)` over the running apps: a name equal to, or containing, the query, ignoring case.
pub fn find_running(apps: &[AppRef], name: Option<&str>, app_id: Option<&str>) -> Option<AppRef> {
    if let Some(id) = app_id
        && let Some(app) = apps.iter().find(|app| app.id.to_lowercase() == id.to_lowercase())
    {
        return Some(app.clone());
    }
    let query = name?.to_lowercase();
    apps.iter()
        .find(|app| {
            let stem = app.name.to_lowercase();
            stem == query || stem.contains(&query)
        })
        .cloned()
}

struct Launch {
    spec: ToolSpec,
    tools: AppTools,
}

#[async_trait]
impl ToolExecutor for Launch {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let name = call.arguments.get("name").and_then(JsonValue::as_str);
        let app_id = call.arguments.get("bundleID").and_then(JsonValue::as_str);
        if name.is_none() && app_id.is_none() {
            return Ok(ToolResult::text(call.id, "app.launch: pass a name or bundleID", true));
        }
        let workspace = &self.tools.workspace;
        let launched = match find_running(&workspace.running_apps(), name, app_id) {
            Some(app) => workspace.activate(&app).map(|()| app),
            None => match self.tools.launcher.as_ref().and_then(|launch| launch(name, app_id)) {
                Some(launching) => launching.await,
                None => return Ok(ToolResult::text(call.id, "app.launch: no app matches", true)),
            },
        };
        let app = match launched {
            Ok(app) => app,
            Err(error) => return Ok(ToolResult::text(call.id, format!("app.launch failed: {error}"), true)),
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while !has_window(workspace.as_ref(), app.process_id) && Instant::now() < deadline {
            cancel::sleep(Duration::from_millis(50)).await?;
        }
        Ok(ToolResult::text(call.id, format!(r#"{{"launched":"{}","bundleID":"{}"}}"#, app.name, app.id), false))
    }
}

fn has_window(workspace: &dyn Workspace, process_id: u32) -> bool {
    workspace.windows().iter().any(|window| window.is_on_screen && window.app.process_id == process_id)
}
