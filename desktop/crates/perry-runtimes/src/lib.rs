//! PerryRuntimes, ported from `Packages/PerryRuntimes` of the macOS app.

pub mod action_policy_table;
pub mod agent_runtime;
pub mod byok_agent_endpoint;
pub mod cli_runtime;
pub mod codex_runtime;
pub mod direct_ai_provider;
pub mod do_supervisor;
pub mod errors;
pub mod execution_approval_grant;
pub mod execution_approval_registry;
pub mod execution_plan;
pub mod file_url;
pub mod runtime_status;
pub mod runtime_types;
pub mod strict_json;
pub mod swift_text;
pub mod workspace_file_plan_fabricator;
pub mod workspace_file_runtime;
pub mod workspace_path;

pub use errors::{
    CliUnavailableError, ExecutablePlanError, ExecutionApprovalError, ExecutionError, PlanError, RuntimeError,
};
pub use tokio_util::sync::CancellationToken;

/// A boxed future, for the async methods of object-safe traits.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
