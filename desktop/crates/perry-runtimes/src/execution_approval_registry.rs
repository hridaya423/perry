use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use perry_core::action_policy::ActionId;
use uuid::Uuid;

use crate::errors::ExecutionApprovalError;
use crate::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use crate::execution_plan::{ExecutableAction, ExecutionPlan};

/// The grants this process issued. A grant decoded from disk authorizes nothing until a
/// registry restores it.
#[derive(Debug, Default)]
pub struct ExecutionApprovalRegistry {
    issued_grants: Mutex<HashMap<Uuid, ExecutionApprovalGrant>>,
}

impl ExecutionApprovalRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn restoring_owned_grants(grants: impl IntoIterator<Item = ExecutionApprovalGrant>) -> Self {
        Self { issued_grants: Mutex::new(grants.into_iter().map(|grant| (grant.id, grant)).collect()) }
    }

    pub fn issue(
        &self,
        plan: &ExecutionPlan,
        scope: GrantScope,
    ) -> Result<ExecutionApprovalGrant, ExecutionApprovalError> {
        let grant = ExecutionApprovalGrant::new(plan, scope)?;
        self.issued_grants.lock().unwrap().insert(grant.id, grant.clone());
        Ok(grant)
    }

    pub fn revoke(&self, id: Uuid) {
        self.issued_grants.lock().unwrap().remove(&id);
    }

    pub fn authorize(
        &self,
        grant_id: Uuid,
        plan: &ExecutionPlan,
        action_id: &ActionId,
    ) -> Result<ExecutableAction, ExecutionApprovalError> {
        let grant = self.issued_grants.lock().unwrap().get(&grant_id).cloned();
        grant.ok_or(ExecutionApprovalError::MalformedGrant)?.authorized_action(plan, action_id, &BTreeSet::new())
    }
}
