use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use perry_core::TrustTier;

use crate::error::BrainError;
use crate::fs_util::{replace_item, write_atomic};
use crate::tools::tool_host::{ApprovalHandler, ToolApproval};

/// `ToolConsentStore`: per-thread "always allow" grants, in `tool-consent.json`.
pub struct ToolConsentStore {
    grants: Mutex<BTreeMap<String, BTreeSet<String>>>,
    file: Option<PathBuf>,
}

impl ToolConsentStore {
    pub fn new(directory: Option<PathBuf>) -> Self {
        let file = directory.map(|directory| directory.join("tool-consent.json"));
        let grants = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|data| serde_json::from_slice::<BTreeMap<String, Vec<String>>>(&data).ok())
            .map(|grants| grants.into_iter().map(|(thread, tools)| (thread, tools.into_iter().collect())).collect())
            .unwrap_or_default();
        Self { grants: Mutex::new(grants), file }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeSet<String>>> {
        self.grants.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_granted(&self, tool: &str, thread_id: &str) -> bool {
        self.lock().get(thread_id).is_some_and(|tools| tools.contains(tool))
    }

    pub fn grant_always(&self, tool: &str, thread_id: &str) -> Result<(), BrainError> {
        let mut grants = self.lock();
        grants.entry(thread_id.to_owned()).or_default().insert(tool.to_owned());
        self.persist(&grants)
    }

    pub fn revoke(&self, thread_id: &str, tool: Option<&str>) -> Result<(), BrainError> {
        let mut grants = self.lock();
        match tool {
            Some(tool) => {
                if let Some(tools) = grants.get_mut(thread_id) {
                    tools.remove(tool);
                    if tools.is_empty() {
                        grants.remove(thread_id);
                    }
                }
            }
            None => {
                grants.remove(thread_id);
            }
        }
        self.persist(&grants)
    }

    /// Approves below red without asking when the thread has a grant for the tool.
    pub fn approving(self: &Arc<Self>, thread_id: Option<String>, ask: ApprovalHandler) -> ApprovalHandler {
        let store = self.clone();
        Arc::new(move |call, spec| {
            let granted = spec.tier < TrustTier::Red
                && thread_id.as_deref().is_some_and(|thread_id| store.is_granted(&call.name, thread_id));
            if granted {
                return async { ToolApproval::ApprovedOnce }.boxed();
            }
            ask(call, spec)
        })
    }

    /// The bytes written: compact, sorted, as `JSONEncoder` with slashes escaped.
    pub fn encode(grants: &BTreeMap<String, BTreeSet<String>>) -> Vec<u8> {
        perry_core::json::encode(grants, perry_core::json::Format { pretty: false, sorted_keys: true })
            .unwrap_or_default()
    }

    fn persist(&self, grants: &BTreeMap<String, BTreeSet<String>>) -> Result<(), BrainError> {
        let Some(file) = &self.file else { return Ok(()) };
        let directory = file.parent().map(PathBuf::from).unwrap_or_default();
        std::fs::create_dir_all(&directory)?;
        let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let temporary = directory.join(format!(".{name}.tmp"));
        write_atomic(&temporary, &Self::encode(grants))?;
        replace_item(file, &temporary)?;
        Ok(())
    }
}
