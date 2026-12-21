//! Approval grants bind a plan's exact bytes (through its digest) to a time window and a scope.

use std::collections::BTreeSet;

use perry_core::Date;
use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::errors::{ExecutionApprovalError, RuntimeError};
use crate::execution_plan::{ExecutableAction, ExecutionPlan};
use crate::strict_json::{DecodeResult, Fields, FromJson, enum_payload, serde_value};
use crate::swift_text::same_text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantScope {
    Action(ActionId),
    Plan,
}

impl GrantScope {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Action(id) => json!({"action": {"_0": id.raw_value()}}),
            Self::Plan => json!({"plan": {}}),
        }
    }

    fn matches(&self, other: &GrantScope) -> bool {
        match (self, other) {
            (Self::Action(a), Self::Action(b)) => same_text(a.raw_value(), b.raw_value()),
            (Self::Plan, Self::Plan) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionApprovalGrant {
    pub id: Uuid,
    pub task_id: TaskId,
    pub plan_id: Uuid,
    pub plan_digest: String,
    pub scope: GrantScope,
    pub issued_at: Date,
    pub expires_at: Date,
    pub requires_reapproval: bool,
}

fn valid_duration(issued_at: Date, expires_at: Date) -> bool {
    let duration = expires_at.seconds_since(issued_at);
    duration.is_finite() && duration > 0.0 && duration <= ExecutionApprovalGrant::MAXIMUM_VALIDITY_DURATION
}

fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl ExecutionApprovalGrant {
    pub const MAXIMUM_VALIDITY_DURATION: f64 = 5.0 * 60.0;
    const LEGACY_VALIDITY_DURATION: f64 = 5.0 * 60.0;

    pub fn new(plan: &ExecutionPlan, scope: GrantScope) -> Result<Self, ExecutionApprovalError> {
        Self::issue(plan, scope, Date::now(), None)
    }

    pub fn issue(
        plan: &ExecutionPlan,
        scope: GrantScope,
        issued_at: Date,
        expires_at: Option<Date>,
    ) -> Result<Self, ExecutionApprovalError> {
        if !issued_at.since_reference.is_finite() {
            return Err(ExecutionApprovalError::MalformedGrant);
        }
        let expires_at = expires_at.unwrap_or_else(|| issued_at.adding(Self::MAXIMUM_VALIDITY_DURATION));
        if !expires_at.since_reference.is_finite() {
            return Err(ExecutionApprovalError::MalformedGrant);
        }
        if !valid_duration(issued_at, expires_at) {
            return Err(ExecutionApprovalError::InvalidDuration);
        }
        match &scope {
            GrantScope::Action(action_id) => {
                let action = plan.action(action_id).ok_or(ExecutionApprovalError::ActionMissing)?;
                if action.approval_requirement != ApprovalScope::Action {
                    return Err(ExecutionApprovalError::ScopeMismatch);
                }
            }
            GrantScope::Plan => {
                if !plan.actions().iter().any(|action| action.approval_requirement == ApprovalScope::Plan) {
                    return Err(ExecutionApprovalError::ScopeMismatch);
                }
            }
        }
        Ok(Self {
            id: Uuid::new_v4(),
            task_id: plan.task_id().clone(),
            plan_id: plan.plan_id(),
            plan_digest: plan.approval_digest(),
            scope,
            issued_at,
            expires_at,
            requires_reapproval: false,
        })
    }

    pub fn authorized_action(
        &self,
        plan: &ExecutionPlan,
        action_id: &ActionId,
        revoked_grant_ids: &BTreeSet<Uuid>,
    ) -> Result<ExecutableAction, ExecutionApprovalError> {
        self.validate_for_execution(Date::now())?;
        if revoked_grant_ids.contains(&self.id) {
            return Err(ExecutionApprovalError::Revoked);
        }
        if !same_text(self.task_id.raw_value(), plan.task_id().raw_value())
            || self.plan_id != plan.plan_id()
            || self.plan_digest != plan.approval_digest()
        {
            return Err(ExecutionApprovalError::PlanMismatch);
        }
        let action = plan.action(action_id).ok_or(ExecutionApprovalError::ActionMissing)?;
        match (&self.scope, action.approval_requirement) {
            (GrantScope::Action(approved), ApprovalScope::Action)
                if same_text(approved.raw_value(), action_id.raw_value()) =>
            {
                Ok(action.clone())
            }
            (GrantScope::Plan, ApprovalScope::Plan) => Ok(action.clone()),
            _ => Err(ExecutionApprovalError::ScopeMismatch),
        }
    }

    pub fn validate_for_execution(&self, now: Date) -> Result<(), ExecutionApprovalError> {
        if !valid_duration(self.issued_at, self.expires_at) {
            return Err(ExecutionApprovalError::InvalidDuration);
        }
        if self.issued_at > now {
            return Err(ExecutionApprovalError::Future);
        }
        if self.expires_at <= now {
            return Err(ExecutionApprovalError::Expired);
        }
        Ok(())
    }

    pub fn scope_matches(&self, scope: &GrantScope) -> bool {
        self.scope.matches(scope)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": perry_core::uuid_string(self.id),
            "taskID": self.task_id.raw_value(),
            "planID": perry_core::uuid_string(self.plan_id),
            "planDigest": self.plan_digest,
            "scope": self.scope.to_json(),
            "issuedAt": self.issued_at.since_reference,
            "expiresAt": self.expires_at.since_reference,
        })
    }

    /// The bytes `JSONEncoder()` writes, keys in declaration order.
    pub fn encode(&self) -> Vec<u8> {
        perry_core::json::encode_value(&self.to_json(), perry_core::json::Format::COMPACT)
    }

    pub fn decode(data: &[u8]) -> DecodeResult<Self> {
        Self::from_json(&crate::strict_json::parse(data)?)
    }
}

impl FromJson for ExecutionApprovalGrant {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let fields = Fields::new(value, &["id", "taskID", "planID", "planDigest", "scope", "issuedAt", "expiresAt"])?;
        let id = fields.decode::<Uuid>("id")?;
        let task_id: TaskId = serde_value(fields.value("taskID")?)?;
        let plan_id = fields.decode::<Uuid>("planID")?;
        let plan_digest = fields.decode::<String>("planDigest")?;
        let issued_at = fields.decode::<Date>("issuedAt")?;
        let now = Date::now();
        let expires_at =
            fields.optional::<Date>("expiresAt")?.unwrap_or_else(|| issued_at.adding(Self::LEGACY_VALIDITY_DURATION));
        let requires_reapproval = !(issued_at <= now && expires_at > now);
        let (name, payload) = enum_payload(fields.value("scope")?, &[("action", &["_0"]), ("plan", &[])])?;
        let scope = match name {
            "action" => GrantScope::Action(serde_value(payload.value("_0")?)?),
            _ => GrantScope::Plan,
        };
        if !issued_at.since_reference.is_finite() || !expires_at.since_reference.is_finite() {
            return Err(RuntimeError::Approval(ExecutionApprovalError::MalformedGrant));
        }
        if !valid_duration(issued_at, expires_at) {
            return Err(RuntimeError::Approval(ExecutionApprovalError::InvalidDuration));
        }
        if !is_digest(&plan_digest) {
            return Err(RuntimeError::Approval(ExecutionApprovalError::MalformedGrant));
        }
        Ok(Self { id, task_id, plan_id, plan_digest, scope, issued_at, expires_at, requires_reapproval })
    }
}

/// An action together with the grant that approves it, checked again before it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovedExecutableAction {
    pub action: ExecutableAction,
    pub grant: ExecutionApprovalGrant,
    pub plan_id: Uuid,
    pub plan_digest: String,
    plan: ExecutionPlan,
}

impl ApprovedExecutableAction {
    pub fn new(
        plan: &ExecutionPlan,
        action_id: &ActionId,
        grant: ExecutionApprovalGrant,
    ) -> Result<Self, ExecutionApprovalError> {
        let action = grant.authorized_action(plan, action_id, &BTreeSet::new())?;
        Ok(Self { action, grant, plan_id: plan.plan_id(), plan_digest: plan.approval_digest(), plan: plan.clone() })
    }

    pub fn validated_action(&self) -> Result<ExecutableAction, ExecutionApprovalError> {
        let authorized = self.grant.authorized_action(&self.plan, &self.action.id, &BTreeSet::new())?;
        if !same_text(authorized.id.raw_value(), self.action.id.raw_value())
            || authorized.operation != self.action.operation
        {
            return Err(ExecutionApprovalError::PlanMismatch);
        }
        Ok(authorized)
    }
}
