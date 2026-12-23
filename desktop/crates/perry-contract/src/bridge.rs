//! The Tauri bridge's payloads: `perry_snapshot`, `perry:state` and `perry_dispatch` errors.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::state::SliceValue;

/// The answer to `perry_snapshot(slices)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Snapshot {
    pub revision: u64,
    pub slices: Vec<SliceValue>,
}

/// One `perry:state` event. A webview drops any update whose revision is not
/// higher than the last one it applied for that slice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct StateUpdate {
    pub revision: u64,
    #[serde(flatten)]
    pub value: SliceValue,
}

/// Why `perry_dispatch` refused an event. It never reports how the engine handled one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DispatchError {
    EngineStopped,
    Malformed { message: String },
}

/// What a webview keeps: the state from `perry_snapshot`, then every
/// `perry:state` update newer than the last one it applied for that slice.
/// `desktop/ui` does the same in TypeScript.
#[derive(Debug, Clone, PartialEq)]
pub struct Mirror {
    pub state: crate::state::AppState,
    applied: std::collections::BTreeMap<crate::state::SliceId, u64>,
}

impl Mirror {
    pub fn new(mut state: crate::state::AppState, snapshot: Snapshot) -> Self {
        let mut applied = std::collections::BTreeMap::new();
        for id in crate::state::SliceId::ALL {
            applied.insert(id, snapshot.revision);
        }
        for value in snapshot.slices {
            state.apply(value);
        }
        Self { state, applied }
    }

    /// Applies `update` unless it is not newer than what this slice shows. Returns whether it applied.
    pub fn apply(&mut self, update: StateUpdate) -> bool {
        let id = update.value.id();
        if update.revision <= self.applied[&id] {
            return false;
        }
        self.applied.insert(id, update.revision);
        self.state.apply(update.value);
        true
    }
}
