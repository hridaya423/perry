//! `EnvironmentProbe`: permissions, driver health and the window a task should act on.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use perry_core::permission_probe::PermissionSnapshot;
use perry_core::trust_guard::WindowContext;
use perry_drivers::models::screen::{ScreenDriverHealth, ScreenTargetHint, ScreenWindowTarget};
use perry_drivers::screen_worker::ScreenWorker;
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_guide::memory_store::MemoryStore;
use perry_platform::PermissionProbe;
use perry_platform::workspace::Workspace;
use perry_runtimes::runtime_types::{ScreenContext, ScreenshotCoordinateSpace};
use uuid::Uuid;

use crate::shortcuts::spatial_input::SpatialSelection;

#[derive(Debug, Clone, PartialEq)]
pub struct CapturedContext {
    pub context: ScreenContext,
    pub target: Option<ScreenWindowTarget>,
}

pub type PermissionSnapshotLoader = Rc<dyn Fn() -> LocalBoxFuture<'static, PermissionSnapshot>>;
pub type ScreenHealthLoader = Rc<dyn Fn() -> LocalBoxFuture<'static, ScreenDriverHealth>>;
pub type ScreenContextLoader =
    Rc<dyn Fn(Arc<dyn ScreenWorker>, ScreenTargetHint) -> LocalBoxFuture<'static, CapturedContext>>;
pub type IntegrationContext = Rc<dyn Fn() -> LocalBoxFuture<'static, String>>;

/// What the probe reads outside the engine.
#[derive(Clone)]
pub struct ProbeServices {
    pub permissions: Arc<dyn PermissionProbe>,
    pub workspace: Arc<dyn Workspace>,
    pub memory: Arc<MemoryStore>,
    pub skills: Arc<AppSkillLibrary>,
    /// The worker service's `health()`.
    pub screen_health: ScreenHealthLoader,
    /// `remoteIntegrationPromptContext()`, from the integrations module.
    pub integration_context: IntegrationContext,
    pub spatial_selection: Rc<dyn Fn() -> Option<SpatialSelection>>,
    pub permission_snapshot_loader: Option<PermissionSnapshotLoader>,
    pub screen_context_loader: Option<ScreenContextLoader>,
}

pub struct EnvironmentProbe {
    services: ProbeServices,
    invocation_target: RefCell<Option<ScreenTargetHint>>,
}

impl EnvironmentProbe {
    pub fn new(services: ProbeServices) -> Self {
        Self { services, invocation_target: RefCell::new(None) }
    }

    pub async fn permission_snapshot(&self) -> PermissionSnapshot {
        match &self.services.permission_snapshot_loader {
            Some(loader) => loader().await,
            None => PermissionSnapshot::probe(self.services.permissions.as_ref()),
        }
    }

    pub async fn screen_health(&self) -> ScreenDriverHealth {
        (self.services.screen_health)().await
    }

    pub fn capture_is_usable(context: &ScreenContext) -> bool {
        context
            .screenshot_reference_id
            .as_deref()
            .is_some_and(|reference| reference.starts_with("screen:") && !reference.starts_with("screen:failed:"))
    }

    pub async fn capture_screen_context(
        &self,
        worker: Arc<dyn ScreenWorker>,
        target_hint: Option<ScreenTargetHint>,
    ) -> CapturedContext {
        let hint = target_hint.unwrap_or_else(|| self.current_target_hint());
        if let Some(loader) = &self.services.screen_context_loader {
            return loader(worker, hint).await;
        }
        let integration_context = (self.services.integration_context)().await;
        let selection = (self.services.spatial_selection)();
        match worker.capture(Some(&hint), true).await {
            Ok(capture) => {
                let bundle_id = capture.target.bundle_id.clone();
                let title = if capture.target.title.is_empty() {
                    hint.window_title.clone()
                } else {
                    Some(capture.target.title.clone())
                };
                CapturedContext {
                    context: ScreenContext {
                        front_app_bundle_id: Some(bundle_id.clone()),
                        front_window_title: title,
                        accessibility_snapshot: capture.accessibility_snapshot.clone(),
                        screenshot_reference_id: Some(format!(
                            "screen:{}:{}:{}",
                            capture.target.connection_generation,
                            Uuid::new_v4().to_string().to_uppercase(),
                            capture.snapshot_id.as_deref().unwrap_or("window")
                        )),
                        screenshot_jpeg_data: Some(capture.screenshot_data.clone()),
                        screenshot_mime_type: capture.screenshot_mime_type.clone(),
                        screenshot_coordinate_space: ScreenshotCoordinateSpace::WindowPixels,
                        spatial_region_description: selection.map(|selection| selection.description()),
                        app_skill_context: self.services.skills.prompt_context(Some(&bundle_id)),
                        memory_context: self.services.memory.prompt_context(Some(&bundle_id), None, 12),
                        remote_integration_context: Some(integration_context),
                        ..ScreenContext::empty()
                    },
                    target: Some(capture.target),
                }
            }
            Err(_) => CapturedContext {
                context: ScreenContext {
                    front_app_bundle_id: hint.bundle_id.clone(),
                    front_window_title: hint.window_title.clone(),
                    screenshot_reference_id: Some(format!(
                        "screen:failed:{}",
                        Uuid::new_v4().to_string().to_uppercase()
                    )),
                    screenshot_coordinate_space: ScreenshotCoordinateSpace::WindowPixels,
                    spatial_region_description: selection.map(|selection| selection.description()),
                    app_skill_context: self.services.skills.prompt_context(hint.bundle_id.as_deref()),
                    memory_context: self.services.memory.prompt_context(hint.bundle_id.as_deref(), None, 12),
                    remote_integration_context: Some(integration_context),
                    ..ScreenContext::empty()
                },
                target: None,
            },
        }
    }

    pub async fn resolve_task_window(
        &self,
        worker: Arc<dyn ScreenWorker>,
        target_hint: Option<ScreenTargetHint>,
    ) -> CapturedContext {
        let hint = target_hint.unwrap_or_else(|| self.current_target_hint());
        if let Some(loader) = &self.services.screen_context_loader {
            return loader(worker, hint).await;
        }
        match worker.probe_target(Some(&hint)).await {
            Ok(target) => CapturedContext {
                context: ScreenContext {
                    front_app_bundle_id: Some(target.bundle_id.clone()),
                    front_window_title: Some(target.title.clone()),
                    screenshot_reference_id: Some(format!(
                        "screen:{}:{}:window",
                        target.connection_generation,
                        Uuid::new_v4().to_string().to_uppercase()
                    )),
                    ..ScreenContext::empty()
                },
                target: Some(target),
            },
            Err(_) => CapturedContext {
                context: ScreenContext {
                    front_app_bundle_id: hint.bundle_id,
                    front_window_title: hint.window_title,
                    ..ScreenContext::empty()
                },
                target: None,
            },
        }
    }

    /// The running app with this identifier, active first; the frontmost app without one.
    pub fn process_id(&self, bundle_id: Option<&str>) -> Option<i32> {
        let workspace = &self.services.workspace;
        let Some(bundle_id) = bundle_id else {
            return workspace.frontmost().and_then(|app| i32::try_from(app.process_id).ok());
        };
        let frontmost = workspace.frontmost().filter(|app| app.id == bundle_id).map(|app| app.process_id);
        frontmost
            .or_else(|| workspace.running_apps().into_iter().find(|app| app.id == bundle_id).map(|app| app.process_id))
            .and_then(|pid| i32::try_from(pid).ok())
    }

    /// `availableTargets()`: every titled window of another app, front to back, then every
    /// other app with no window listed, each with its app's name for the chooser.
    pub fn available_targets(&self) -> Vec<(ScreenTargetHint, String)> {
        let workspace = &self.services.workspace;
        let own = workspace.current_process_id();
        let mut windows: Vec<_> = workspace
            .windows()
            .into_iter()
            .filter(|window| window.is_on_screen && window.app.process_id != own && !window.title.trim().is_empty())
            .collect();
        windows.sort_by_key(|window| window.z);
        let represented: std::collections::HashSet<u32> = windows.iter().map(|window| window.app.process_id).collect();
        let mut targets: Vec<(ScreenTargetHint, String)> = windows
            .into_iter()
            .map(|window| {
                let target = ScreenTargetHint {
                    bundle_id: Some(window.app.id.clone()),
                    process_id: i32::try_from(window.app.process_id).ok(),
                    window_id: i64::try_from(window.id).ok(),
                    window_title: Some(window.title),
                };
                (target, window.app.name)
            })
            .collect();
        targets.extend(
            workspace
                .running_apps()
                .into_iter()
                .filter(|app| app.process_id != own && !represented.contains(&app.process_id))
                .map(|app| {
                    let target = ScreenTargetHint {
                        bundle_id: Some(app.id),
                        process_id: i32::try_from(app.process_id).ok(),
                        window_id: None,
                        window_title: None,
                    };
                    (target, app.name)
                }),
        );
        targets
    }

    pub fn pin_invocation_target(&self, target: Option<ScreenTargetHint>) {
        let target = target.unwrap_or_else(|| self.frontmost_target());
        *self.invocation_target.borrow_mut() = Some(target);
    }

    pub fn clear_invocation_target(&self) {
        *self.invocation_target.borrow_mut() = None;
    }

    pub fn pin_invocation_target_if_needed(&self) {
        if self.invocation_target.borrow().is_none() {
            self.pin_invocation_target(None);
        }
    }

    fn spatial_target(&self) -> Option<ScreenTargetHint> {
        let window = (self.services.spatial_selection)()?.window?;
        Some(ScreenTargetHint {
            bundle_id: Some(window.app_bundle_id.clone()),
            process_id: self.process_id(Some(&window.app_bundle_id)),
            window_id: None,
            window_title: Some(window.title),
        })
    }

    pub fn current_target_hint(&self) -> ScreenTargetHint {
        self.spatial_target()
            .or_else(|| self.invocation_target.borrow().clone())
            .unwrap_or_else(|| self.frontmost_target())
    }

    pub fn presentation_target(&self) -> Option<ScreenTargetHint> {
        let own = i32::try_from(self.services.workspace.current_process_id()).ok();
        let foreground = self.frontmost_target();
        if foreground.process_id == own {
            return self.spatial_target().filter(|target| target.process_id != own);
        }
        foreground.process_id.map(|_| foreground)
    }

    fn frontmost_target(&self) -> ScreenTargetHint {
        let workspace = &self.services.workspace;
        let app = workspace.frontmost();
        let window = app.as_ref().and_then(|app| {
            workspace
                .windows()
                .into_iter()
                .filter(|window| window.app.process_id == app.process_id)
                .min_by_key(|window| window.z)
        });
        ScreenTargetHint {
            bundle_id: app.as_ref().map(|app| app.id.clone()),
            process_id: app.as_ref().and_then(|app| i32::try_from(app.process_id).ok()),
            window_id: window.as_ref().and_then(|window| i64::try_from(window.id).ok()),
            window_title: window.map(|window| window.title),
        }
    }

    pub fn target_window(&self, context: &ScreenContext) -> Option<WindowContext> {
        if let Some(bundle_id) = &context.front_app_bundle_id {
            return Some(WindowContext {
                app_bundle_id: bundle_id.clone(),
                title: context.front_window_title.clone().unwrap_or_else(|| "Frontmost window".into()),
            });
        }
        (self.services.spatial_selection)().and_then(|selection| selection.window)
    }
}
