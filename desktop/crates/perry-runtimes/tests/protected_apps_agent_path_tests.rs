use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_core::trust_guard::WindowContext;
use perry_runtimes::agent_runtime::{ActionExecutionResult, ExecutableActionExecutor};
use perry_runtimes::do_supervisor::{ConfirmationRequest, Confirmer, DoOutcome, DoSupervisor};
use perry_runtimes::execution_approval_grant::ApprovedExecutableAction;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_types::ScreenContext;
use perry_runtimes::{BoxFuture, CancellationToken, RuntimeError};

struct Approving;

impl Confirmer for Approving {
    fn request_confirmation<'a>(
        &'a self,
        _request: &'a ConfirmationRequest,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { true })
    }
}

#[derive(Default)]
struct Counting(AtomicUsize);

impl ExecutableActionExecutor for Counting {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Ok(ActionExecutionResult::new(&approved_action.action)) })
    }
}

fn plan() -> ExecutionPlan {
    let action = ExecutableAction::new(
        "write-report",
        "Write report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: FileUrl::from_path("/tmp/perry-protected-apps", false),
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "hello".into() },
        },
        Postcondition::FileContents("hello".into()),
    )
    .unwrap();
    ExecutionPlan::new(TaskId::new("protected-apps"), "Write report", vec![action], [ExecutionScope::WorkspaceWrite])
        .unwrap()
}

fn protected_on_this_system() -> Vec<(&'static str, &'static str)> {
    if cfg!(windows) {
        vec![
            ("1Password.exe", "Vault"),
            ("Bitwarden.exe", "Vault"),
            ("LastPass.exe", "Vault"),
            ("keeperpasswordmanager.exe", "Vault"),
            ("CredentialUIBroker.exe", "Windows Security"),
            ("consent.exe", "User Account Control"),
            ("SecHealthUI.exe", "Windows Security"),
            ("explorer.exe", "Credential Manager"),
        ]
    } else if cfg!(target_os = "linux") {
        vec![
            ("1password.desktop", "Vault"),
            ("Bitwarden", "Vault"),
            ("com.bitwarden.desktop", "Vault"),
            ("org.gnome.Seahorse", "Passwords"),
            ("keepersecurity", "Vault"),
            ("org.kde.kwalletmanager5", "Wallet"),
            ("gcr-prompter", "Prompt"),
            ("polkit-kde-authentication-agent-1", "Prompt"),
            ("gnome-shell", "Authentication Required"),
        ]
    } else {
        vec![("com.agilebits.onepassword-osx", "Vault"), ("com.keepersecurity.KeeperDesktop", "Vault")]
    }
}

#[tokio::test]
async fn the_agent_never_acts_in_a_protected_window_of_this_system() {
    for (app, title) in protected_on_this_system() {
        let supervisor = DoSupervisor::new(Arc::new(Approving));
        let executor = Counting::default();
        let window = WindowContext::new(app, title);
        let outcome = supervisor.run(&plan(), &ScreenContext::empty(), Some(&window), &executor).await;
        assert_eq!(outcome, DoOutcome::blocked("target window is on the blocked list"), "{app}");
        assert_eq!(executor.0.load(Ordering::SeqCst), 0, "{app}");
    }
}
