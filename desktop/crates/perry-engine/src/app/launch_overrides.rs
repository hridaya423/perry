//! `LaunchOverrides`: test and lab replacements for what the engine would otherwise build itself.

use std::path::PathBuf;
use std::sync::Arc;

use perry_brain::model_types::ModelProvider;
use perry_brain::tools::tool_host::ToolExecutor;
use perry_guide::guide_plan::GuidePlanner;
use perry_platform::on_device_model::OnDeviceModel;

use crate::guide::coordinator::{FullGuideCaptureLoader, FullGuideContinuationBarrier};
use crate::tasks::environment::{PermissionSnapshotLoader, ScreenContextLoader, ScreenHealthLoader};

#[derive(Default, Clone)]
pub struct LaunchOverrides {
    pub storage_directory: Option<PathBuf>,
    pub full_guide_capture_loader: Option<FullGuideCaptureLoader>,
    pub full_guide_continuation_barrier: Option<FullGuideContinuationBarrier>,
    pub guide_planner: Option<Arc<dyn GuidePlanner>>,
    /// Every agent turn uses this model instead of the brain's route.
    pub model_provider: Option<Arc<dyn ModelProvider>>,
    /// The agent's tools, instead of the screen, UI, document, app and draw tools.
    pub tools: Option<Vec<Arc<dyn ToolExecutor>>>,
    pub on_device_model: Option<Arc<dyn OnDeviceModel>>,
    pub screen_health: Option<ScreenHealthLoader>,
    pub permission_snapshot_loader: Option<PermissionSnapshotLoader>,
    pub screen_context_loader: Option<ScreenContextLoader>,
}
