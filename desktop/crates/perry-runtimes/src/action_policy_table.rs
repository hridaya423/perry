//! The one table that derives an operation's trust tier, approval floor, reversibility and
//! resource claims, and the publication gate built on it.

use std::collections::BTreeSet;
use std::path::PathBuf;

use perry_core::TrustTier;
use perry_core::action_policy::{ApprovalScope, IdempotencyPolicy};
use perry_platform::identity::{AnchoredFileSystem, SystemAnchoredFileSystem};

use crate::errors::ExecutablePlanError;
use crate::execution_plan::{ExecutionPlan, FileTransform, Operation, SandboxedCommand};
use crate::file_url::FileUrl;
use crate::workspace_path::PathStyle;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ResourceClaim {
    Workspace(FileUrl),
    Application { bundle_id: String },
    Integration { account_id: String },
}

impl PartialOrd for FileUrl {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FileUrl {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.absolute_string().cmp(other.absolute_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionPolicy {
    pub trust_tier: TrustTier,
    pub minimum_approval: ApprovalScope,
    pub reversible: bool,
    pub claims: BTreeSet<ResourceClaim>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OperationKind {
    Computer,
    Integration,
    Shell,
    Transform,
    AskUser,
}

impl OperationKind {
    pub const ALL: [OperationKind; 5] =
        [Self::Computer, Self::Integration, Self::Shell, Self::Transform, Self::AskUser];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Computer => "computer",
            Self::Integration => "integration",
            Self::Shell => "shell",
            Self::Transform => "transform",
            Self::AskUser => "askUser",
        }
    }
}

impl Operation {
    pub fn policy(&self) -> ActionPolicy {
        let policy = |trust_tier, minimum_approval, reversible, claims: Vec<ResourceClaim>| ActionPolicy {
            trust_tier,
            minimum_approval,
            reversible,
            claims: claims.into_iter().collect(),
        };
        match self {
            Self::Computer { window, .. } => policy(
                TrustTier::Yellow,
                ApprovalScope::Plan,
                false,
                vec![ResourceClaim::Application { bundle_id: window.bundle_id.to_lowercase() }],
            ),
            Self::Integration { account_id, .. } => policy(
                TrustTier::Orange,
                ApprovalScope::Action,
                false,
                vec![ResourceClaim::Integration { account_id: account_id.clone() }],
            ),
            Self::Shell { workspace, .. } => {
                policy(TrustTier::Yellow, ApprovalScope::Plan, false, vec![ResourceClaim::Workspace(workspace.clone())])
            }
            Self::Transform { workspace, command } => match command {
                FileTransform::MoveToTrash { .. } | FileTransform::RestoreFromTrash { .. } => policy(
                    TrustTier::Orange,
                    ApprovalScope::Action,
                    false,
                    vec![ResourceClaim::Workspace(workspace.clone())],
                ),
                _ => policy(
                    TrustTier::Yellow,
                    ApprovalScope::Plan,
                    true,
                    vec![ResourceClaim::Workspace(workspace.clone())],
                ),
            },
            Self::AskUser { .. } => policy(TrustTier::Green, ApprovalScope::Action, true, Vec::new()),
        }
    }

    pub fn kind(&self) -> OperationKind {
        match self {
            Self::Computer { .. } => OperationKind::Computer,
            Self::Integration { .. } => OperationKind::Integration,
            Self::Shell { .. } => OperationKind::Shell,
            Self::Transform { .. } => OperationKind::Transform,
            Self::AskUser { .. } => OperationKind::AskUser,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Capabilities {
    pub supported_operations: BTreeSet<OperationKind>,
    pub workspace: Option<FileUrl>,
    pub integration_accounts: BTreeSet<String>,
    pub max_action_timeout: f64,
}

impl Capabilities {
    pub fn new(supported_operations: impl IntoIterator<Item = OperationKind>) -> Self {
        Self {
            supported_operations: supported_operations.into_iter().collect(),
            workspace: None,
            integration_accounts: BTreeSet::new(),
            max_action_timeout: 600.0,
        }
    }

    pub fn with_workspace(mut self, workspace: FileUrl) -> Self {
        self.workspace = Some(workspace);
        self
    }

    pub fn with_integration_accounts<S: Into<String>>(mut self, accounts: impl IntoIterator<Item = S>) -> Self {
        self.integration_accounts = accounts.into_iter().map(Into::into).collect();
        self
    }
}

/// `url.resolvingSymlinksInPath().standardizedFileURL.path`, through the given file system
/// when the URL names a local path of this system.
pub fn resolved_path(url: &FileUrl, file_system: &dyn AnchoredFileSystem) -> String {
    match url.to_native(PathStyle::NATIVE) {
        Some(native) => file_system.resolve(&native).to_string_lossy().into_owned(),
        None => url.standardized_path(),
    }
}

pub struct ExecutionPlanValidator;

impl ExecutionPlanValidator {
    pub fn validate(plan: &ExecutionPlan, capabilities: &Capabilities) -> Result<(), ExecutablePlanError> {
        Self::validate_with(plan, capabilities, &SystemAnchoredFileSystem)
    }

    pub fn validate_with(
        plan: &ExecutionPlan,
        capabilities: &Capabilities,
        file_system: &dyn AnchoredFileSystem,
    ) -> Result<(), ExecutablePlanError> {
        let allowed_workspace: Option<PathBuf> =
            capabilities.workspace.as_ref().map(|workspace| resolved_path(workspace, file_system).into());
        for action in plan.actions() {
            let kind = action.operation.kind();
            if !capabilities.supported_operations.contains(&kind) {
                return Err(ExecutablePlanError::invalid(format!(
                    "operation {} is not supported by this executor",
                    kind.raw_value()
                )));
            }
            if action.timeout > capabilities.max_action_timeout {
                return Err(ExecutablePlanError::invalid(format!(
                    "action timeout exceeds the {}s bound",
                    capabilities.max_action_timeout as i64
                )));
            }
            if let Operation::Shell { command: SandboxedCommand::RegisteredCommand { .. }, .. } = action.operation {
                return Err(ExecutablePlanError::invalid("registered commands have no executor"));
            }
            let policy = action.policy();
            if !policy.reversible && action.idempotency == IdempotencyPolicy::Idempotent {
                return Err(ExecutablePlanError::invalid("a non-reversible action cannot be declared idempotent"));
            }
            for claim in &policy.claims {
                match claim {
                    ResourceClaim::Workspace(workspace) => {
                        let claimed = PathBuf::from(resolved_path(workspace, file_system));
                        if Some(claimed) != allowed_workspace {
                            return Err(ExecutablePlanError::invalid(
                                "action claims a workspace outside this executor's binding",
                            ));
                        }
                    }
                    ResourceClaim::Integration { account_id } => {
                        if !capabilities.integration_accounts.contains(account_id) {
                            return Err(ExecutablePlanError::invalid(
                                "action writes through an unconfigured integration account",
                            ));
                        }
                    }
                    ResourceClaim::Application { .. } => {}
                }
            }
        }
        Ok(())
    }
}
