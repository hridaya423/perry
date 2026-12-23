//! The window identities perry-platform builds match `perry_core::protected_apps`
//! on the system the tests run on, through the check the app wires in.

mod desktop_support;

use std::sync::Arc;

use desktop_support::protected_check;
use perry_platform::service::ServiceError;
use perry_platform::workspace::{ProtectedCheck, WindowIdentity, guard};

fn denied(ids: &[&str], title: &str) -> bool {
    let identity = WindowIdentity::with_ids(ids.iter().copied(), title, 4242);
    match guard(&identity, &protected_check(&[])) {
        Err(ServiceError::Denied(_)) => true,
        Ok(()) => false,
        Err(other) => panic!("unexpected {other:?}"),
    }
}

#[test]
fn test_identity_ids_are_trimmed_and_unique_ignoring_case() {
    let identity = WindowIdentity::with_ids(["  Notepad.exe ", "notepad.EXE", "", "Notepad"], "Untitled", 7);
    assert_eq!(identity.app_ids, ["Notepad.exe", "Notepad"]);
    assert_eq!(identity.process_id, 7);
}

#[test]
fn test_everyday_apps_are_readable() {
    assert!(!denied(&["notepad.exe", "Notepad"], "perry-live.txt - Notepad"));
    assert!(!denied(
        &["org.xfce.mousepad.desktop", "org.xfce.mousepad", "mousepad", "Mousepad"],
        "perry-live.txt - Mousepad"
    ));
    assert!(
        !denied(&[], "Sign in to your account"),
        "sensitive-title keywords are the guard's job, not the platform's"
    );
}

#[test]
fn test_a_window_whose_owner_cannot_be_told_is_refused_whatever_the_check_says() {
    let allow_all: ProtectedCheck = Arc::new(|_: &WindowIdentity| false);
    let mut identity = WindowIdentity::with_ids(["Chrome_WidgetWin_1"], "Vault", 4242);
    assert_eq!(guard(&identity, &allow_all), Ok(()));
    identity.unidentified = true;
    assert!(matches!(guard(&identity, &allow_all), Err(ServiceError::Denied(_))));
}

#[test]
fn test_the_product_check_denies_every_protected_id_and_title_of_this_system() {
    let product = perry_core::protected_apps::protected_check();
    for id in perry_core::protected_apps::current_protected_app_ids() {
        let id = id.replace('*', "-desktop");
        let identity = WindowIdentity::with_ids([id.as_str()], "Vault", 1);
        assert!(guard(&identity, &product).is_err(), "{id}");
    }
    for title in perry_core::protected_apps::current_protected_titles() {
        let identity = WindowIdentity::with_ids(["explorer.exe"], &format!("Control Panel - {title}"), 1);
        assert!(guard(&identity, &product).is_err(), "{title}");
    }
    assert!(guard(&WindowIdentity::with_ids(["notepad.exe"], "Untitled", 1), &product).is_ok());
}

#[cfg(windows)]
#[test]
fn test_windows_keepass_and_keepassxc_are_protected() {
    assert!(denied(&["KeePass.exe", "WindowsForms10.Window.8.app.0.1"], "Database.kdbx - KeePass"));
    assert!(denied(&[r"C:\Program Files\KeePassXC\KeePassXC.exe", "Qt5QWindowIcon"], "Passwords - KeePassXC"));
}

#[cfg(target_os = "linux")]
#[test]
fn test_linux_keepass_and_keepassxc_are_protected() {
    assert!(denied(&["org.keepassxc.KeePassXC.desktop"], "Passwords - KeePassXC"));
    assert!(denied(&["keepassxc", "KeePassXC"], "Passwords - KeePassXC"), "by WM_CLASS");
    assert!(denied(&["keepass2", "KeePass2"], "Database.kdbx - KeePass"));
}

#[cfg(windows)]
#[test]
fn test_windows_protected_apps_match_by_executable_class_or_title() {
    assert!(denied(&["1Password.exe", "Chrome_WidgetWin_1"], "1Password"));
    assert!(denied(&["BITWARDEN.EXE"], "Bitwarden"));
    assert!(denied(&["KeeperPasswordManager.exe"], "Keeper"));
    assert!(denied(&["CredentialUIBroker.exe", "Credential Dialog Xaml Host"], "Windows Security"));
    assert!(denied(&["consent.exe"], "User Account Control"));
    assert!(denied(&["explorer.exe", "CabinetWClass"], "Credential Manager"));
    assert!(!denied(&["explorer.exe", "CabinetWClass"], "Documents"));
}

#[cfg(target_os = "linux")]
#[test]
fn test_linux_protected_apps_match_by_any_known_identifier() {
    assert!(denied(&["org.gnome.seahorse.Application.desktop"], "Passwords and Keys"));
    assert!(denied(&["electron", "1password", "1Password"], "1Password"), "by WM_CLASS instance");
    assert!(denied(&["com.bitwarden.desktop"], "Bitwarden"), "by Wayland app_id");
    assert!(denied(&["seahorse", "Seahorse"], "Passwords"), "by AT-SPI name or WM_CLASS");
    assert!(denied(&["kwalletd6"], "KDE Wallet"));
    assert!(denied(&["gnome-shell"], "Authentication Required"), "by title");
    assert!(denied(&["gcr-prompter"], "Unlock Keyring"));
}

#[test]
fn test_guard_answers_denied_with_no_app_details() {
    let identity = WindowIdentity::with_ids(["anything"], "secret title", 1);
    let always: ProtectedCheck = Arc::new(|_| true);
    let error = guard(&identity, &always).unwrap_err();
    assert_eq!(error, ServiceError::Denied("this window belongs to a protected app".into()));
    assert!(!error.to_string().contains("secret"));
    let never: ProtectedCheck = Arc::new(|_| false);
    assert_eq!(guard(&identity, &never), Ok(()));
}
