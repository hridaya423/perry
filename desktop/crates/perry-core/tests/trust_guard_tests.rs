use perry_core::TrustTier;
use perry_core::trust_guard::{ActionDescriptor, ActionKind, GuardDecision, TrustGuard, WindowContext};

fn guard() -> TrustGuard {
    TrustGuard::default()
}

fn classify(kind: ActionKind, summary: &str) -> TrustTier {
    guard().classify(&ActionDescriptor::new(kind, summary))
}

fn blocked() -> GuardDecision {
    GuardDecision::Deny { reason: "target window is on the blocked list".into() }
}

#[test]
fn test_green_tier_for_read_only_kinds() {
    assert_eq!(classify(ActionKind::MovePointer, "glide"), TrustTier::Green);
    assert_eq!(classify(ActionKind::HighlightElement, "highlight"), TrustTier::Green);
    assert_eq!(classify(ActionKind::ReadWindow, "read"), TrustTier::Green);
}

#[test]
fn test_yellow_tier_for_reversible_writes() {
    assert_eq!(classify(ActionKind::TypeText, "type"), TrustTier::Yellow);
    assert_eq!(classify(ActionKind::ClickControl, "click"), TrustTier::Yellow);
    assert_eq!(classify(ActionKind::CreateFile, "create"), TrustTier::Yellow);
    assert_eq!(classify(ActionKind::RenameFile, "rename"), TrustTier::Yellow);
}

#[test]
fn test_orange_tier_for_irreversible_writes() {
    assert_eq!(classify(ActionKind::SendEmailOrMessage, "send"), TrustTier::Orange);
    assert_eq!(classify(ActionKind::MoveToTrash, "trash"), TrustTier::Orange);
    assert_eq!(classify(ActionKind::OverwriteFile, "overwrite"), TrustTier::Orange);
}

#[test]
fn test_red_tier_for_dangerous_kinds() {
    assert_eq!(classify(ActionKind::EmptyTrash, "empty"), TrustTier::Red);
    assert_eq!(classify(ActionKind::MakePurchase, "buy"), TrustTier::Red);
    assert_eq!(classify(ActionKind::AccessCredentials, "keychain"), TrustTier::Red);
}

#[test]
fn test_shell_command_tier_depends_on_workspace_scope() {
    let sandboxed = ActionDescriptor {
        shell_executable_path: Some("/bin/ls".into()),
        path_inside_workspace: true,
        ..ActionDescriptor::new(ActionKind::RunShellCommand, "ls")
    };
    let outside = ActionDescriptor {
        shell_executable_path: Some("/bin/rm".into()),
        path_inside_workspace: false,
        ..ActionDescriptor::new(ActionKind::RunShellCommand, "rm")
    };
    assert_eq!(guard().classify(&sandboxed), TrustTier::Yellow);
    assert_eq!(guard().classify(&outside), TrustTier::Red);
}

#[test]
fn test_shell_command_defaults_outside_workspace() {
    let action = ActionDescriptor::new(ActionKind::RunShellCommand, "run command");

    assert_eq!(guard().classify(&action), TrustTier::Red);
}

#[test]
fn test_banking_bundle_id_blocks_any_action() {
    let decision = guard().decide(
        &ActionDescriptor::new(ActionKind::ReadWindow, "peek"),
        Some(&WindowContext::new("com.agilebits.onepassword-osx", "1Password")),
    );
    assert_eq!(decision, blocked());
}

#[test]
fn test_checkout_title_keyword_blocks_any_action() {
    let decision = guard().decide(
        &ActionDescriptor::new(ActionKind::ClickControl, "click Buy"),
        Some(&WindowContext::new("com.apple.Safari", "Apple Store: Checkout")),
    );
    assert_eq!(decision, blocked());
}

#[test]
fn test_nil_window_never_blocked() {
    let decision = guard().decide(&ActionDescriptor::new(ActionKind::ReadWindow, "read"), None);
    assert_eq!(decision, GuardDecision::AllowAutonomous { tier: TrustTier::Green });
}

#[test]
fn test_orange_requires_confirmation() {
    let decision = guard().decide(
        &ActionDescriptor::new(ActionKind::MoveToTrash, "move 34 files to Trash"),
        Some(&WindowContext::new("com.apple.finder", "Desktop")),
    );
    let GuardDecision::RequireConfirmation { tier, .. } = decision else {
        panic!("expected confirmation, got {decision:?}");
    };
    assert_eq!(tier, TrustTier::Orange);
}

#[test]
fn test_custom_blocklist_is_honored() {
    let custom = TrustGuard::new(["com.example.secretapp"], Vec::<String>::new());
    let decision = custom.decide(
        &ActionDescriptor::new(ActionKind::HighlightElement, "point"),
        Some(&WindowContext::new("com.example.SecretApp", "Vault")),
    );
    assert_eq!(decision, blocked());
}

#[test]
fn test_blocklist_matching_is_case_insensitive_on_both_sides() {
    let decision = guard().decide(
        &ActionDescriptor::new(ActionKind::ReadWindow, "peek"),
        Some(&WindowContext::new("COM.LASTPASS.LASTPASS", "Vault")),
    );
    assert_eq!(decision, blocked());
}
