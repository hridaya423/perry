//! `AppToolHost.make`: every tool the app offers the agent, in one host.

use std::path::PathBuf;
use std::sync::Arc;

use perry_brain::geometry::CgPoint;
use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::perrys::perry_store::PerryStore;
use perry_brain::talk::pronunciation::PronunciationStore;
use perry_brain::tools::file_tools::{LocalWorkspaceFiles, file_tool_executors};
use perry_brain::tools::integration_tools::{IntegrationBackend, integration_tool_executors};
use perry_brain::tools::memory_tools::memory_tool_executors;
use perry_brain::tools::perry_tools::{OpenSettings, perry_tool_executors};
use perry_brain::tools::tool_host::{PerryToolHost, ToolExecutor};
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_platform::PermissionProbe;
use perry_platform::accessibility::Accessibility;
use perry_platform::clipboard::Clipboard;
use perry_platform::geometry::Point;
use perry_platform::image_codec::ImageCodec;
use perry_platform::pdf_text::PdfText;
use perry_platform::workspace::Workspace;

use crate::agent::observations::AgentObservationStore;
use crate::agent::tools::app::{AppLauncher, AppTools};
use crate::agent::tools::document::DocumentTools;
use crate::agent::tools::draw::{DrawTools, OverlayEdit, OverlaySink};
use crate::agent::tools::screen::ScreenTools;
use crate::agent::tools::ui::{LocateTarget, OnActuation, UiTools};
use crate::agent::worker_context::ToolWorkerContext;
use crate::agent::worker_lease::{ForegroundWorkerLease, ScreenWorkers};
use crate::browser::lane::BrowserLane;
use crate::browser::tools::{BrowserOpener, BrowserTools};

/// What [`make`] wires together.
pub struct AppToolHostParts {
    pub overlay: OverlaySink,
    pub workers: Arc<dyn ScreenWorkers>,
    pub lease: Arc<ForegroundWorkerLease>,
    pub observations: Arc<AgentObservationStore>,
    pub permissions: Arc<dyn PermissionProbe>,
    pub workspace: Arc<dyn Workspace>,
    pub clipboard: Arc<dyn Clipboard>,
    pub accessibility: Arc<dyn Accessibility>,
    pub pdf: Arc<dyn PdfText>,
    pub codec: Arc<dyn ImageCodec>,
    pub skills: Option<Arc<AppSkillLibrary>>,
    pub browser: Arc<BrowserLane>,
    pub browser_opener: Option<BrowserOpener>,
    pub launcher: Option<AppLauncher>,
    pub support_directory: Option<PathBuf>,
    pub integration_backend: Arc<dyn IntegrationBackend>,
    pub perry_store: Option<PerryStore>,
    pub locate: Option<LocateTarget>,
    pub open_settings: Option<OpenSettings>,
}

pub fn make(parts: AppToolHostParts) -> PerryToolHost {
    let worker = ToolWorkerContext {
        workers: parts.workers.clone(),
        lease: Some(parts.lease.clone()),
        observations: parts.observations.clone(),
        permissions: parts.permissions.clone(),
    };
    let ghost = parts.overlay.clone();
    let on_actuation: OnActuation = Arc::new(move |point: CgPoint, label: Option<String>| {
        let _ = ghost.send(OverlayEdit::GhostCursor { point: Point::new(point.x, point.y), label });
    });
    let mut executors: Vec<Arc<dyn ToolExecutor>> = Vec::new();
    executors.extend(DrawTools { overlay: parts.overlay, observations: parts.observations.clone() }.executors());
    executors.extend(
        ScreenTools {
            worker: worker.clone(),
            skills: parts.skills,
            codec: parts.codec.clone(),
            clipboard: parts.clipboard.clone(),
        }
        .executors(),
    );
    executors.extend(
        UiTools {
            worker: worker.clone(),
            workspace: parts.workspace.clone(),
            codec: parts.codec,
            on_actuation: Some(on_actuation),
            locate: parts.locate,
        }
        .executors(),
    );
    executors.extend(
        DocumentTools { worker: worker.clone(), accessibility: parts.accessibility, pdf: parts.pdf }.executors(),
    );
    executors.extend(AppTools { workspace: parts.workspace.clone(), launcher: parts.launcher }.executors());
    executors.extend(
        BrowserTools {
            lane: parts.browser,
            worker,
            workspace: parts.workspace,
            opener: parts.browser_opener,
            clipboard: Some(parts.clipboard),
        }
        .executors(),
    );
    executors.extend(package_executors(
        parts.support_directory,
        parts.integration_backend,
        parts.perry_store,
        parts.open_settings,
    ));
    PerryToolHost::new(executors)
}

fn package_executors(
    support_directory: Option<PathBuf>,
    integration_backend: Arc<dyn IntegrationBackend>,
    perry_store: Option<PerryStore>,
    open_settings: Option<OpenSettings>,
) -> Vec<Arc<dyn ToolExecutor>> {
    let Some(support) = support_directory else { return Vec::new() };
    let mut executors = Vec::new();
    if let Ok(files) = LocalWorkspaceFiles::new(&support.join("workspace")) {
        executors.extend(file_tool_executors(files));
    }
    executors.extend(memory_tool_executors(
        MemoryFiles::new(support.join("memory")),
        Some(Arc::new(PronunciationStore::new(Some(&support)))),
    ));
    executors.extend(integration_tool_executors(integration_backend));
    if let Some(store) = perry_store {
        executors.extend(perry_tool_executors(store, open_settings));
    }
    executors
}
