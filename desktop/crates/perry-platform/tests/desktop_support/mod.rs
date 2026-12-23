use perry_platform::workspace::ProtectedCheck;

/// The product check, `perry_core::protected_apps::protected_check`, with
/// `extra` identifiers for tests that need a protected app they can start.
pub fn protected_check(extra: &[&str]) -> ProtectedCheck {
    perry_core::protected_apps::protected_check_adding(extra)
}
