//! The `permission_guide` slice: `PermissionGuideCoordinator`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// `PermissionHelperView.Phase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HelperPhase {
    #[default]
    Instruction,
    Retry,
    SettingsClosed,
    WrongLocation,
    Restart,
    Granted,
}

/// What the permission helper window shows; `None` while it is closed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct PermissionGuideSlice {
    pub phase: Option<HelperPhase>,
}
