use perry_core::protected_apps::{PROTECTED_APPS, current_protected_app_ids, normalized_app_id};
use perry_core::trust_guard::{TrustGuard, WindowContext};

fn blocked(app_id: &str, title: &str) -> bool {
    TrustGuard::default().is_window_blocked(Some(&WindowContext::new(app_id, title)))
}

const MACOS: [&str; 7] = [
    "com.apple.KeychainAccess",
    "com.agilebits.onepassword-osx",
    "com.agilebits.onepassword7",
    "com.lastpass.LastPass",
    "com.bitwarden.desktop",
    "com.dashlane.dashlanephonehome",
    "com.keepersecurity.KeeperDesktop",
];

#[cfg(windows)]
const WINDOWS: [&str; 11] = [
    "1Password.exe",
    "Bitwarden.exe",
    "lastpass.exe",
    "LastPassBroker.exe",
    "keeperpasswordmanager.exe",
    "Keeper Password Manager.exe",
    "CredentialUIBroker.exe",
    "consent.exe",
    "SecHealthUI.exe",
    "KeePass.exe",
    "KeePassXC.exe",
];

#[cfg(target_os = "linux")]
const LINUX: [&str; 37] = [
    "org.gnome.Seahorse.desktop",
    "org.gnome.Seahorse",
    "org.gnome.seahorse.Application.desktop",
    "org.gnome.seahorse.Application",
    "seahorse",
    "1password.desktop",
    "1password",
    "1Password",
    "com.onepassword.OnePassword.desktop",
    "com.onepassword.OnePassword",
    "bitwarden.desktop",
    "bitwarden",
    "Bitwarden",
    "com.bitwarden.desktop.desktop",
    "com.bitwarden.desktop",
    "bitwarden_bitwarden.desktop",
    "bitwarden_bitwarden",
    "keepersecurity_keepersecurity.desktop",
    "keepersecurity",
    "keeperpasswordmanager.desktop",
    "org.kde.kwalletmanager.desktop",
    "org.kde.kwalletmanager",
    "kwalletmanager5-kwalletd.desktop",
    "org.kde.kwalletmanager5.desktop",
    "org.kde.kwalletmanager5",
    "kwalletmanager5",
    "kwalletd5",
    "kwalletd6",
    "gcr-prompter.desktop",
    "gcr-prompter",
    "Gcr-prompter",
    "org.kde.polkit-kde-authentication-agent-1.desktop",
    "polkit-kde-authentication-agent-1",
    "org.keepassxc.KeePassXC.desktop",
    "keepassxc",
    "keepass2.desktop",
    "KeePass2",
];

#[test]
#[cfg(not(any(windows, target_os = "linux")))]
fn the_macos_list_is_the_swift_default() {
    assert_eq!(current_protected_app_ids(), MACOS);
}

#[test]
#[cfg(windows)]
fn every_windows_protected_app_is_blocked() {
    for id in WINDOWS {
        assert!(blocked(id, "Vault"), "{id}");
        assert!(blocked(&id.to_uppercase(), "Vault"), "{id} in upper case");
        assert!(blocked(&format!(r"C:\Program Files\Vendor\{id}"), "Vault"), "{id} as a full path");
    }
    for title in ["Credential Manager", "Control Panel\\User Accounts\\Credential Manager"] {
        assert!(blocked("explorer.exe", title), "{title}");
    }
    let entries: std::collections::BTreeSet<&str> = current_protected_app_ids().into_iter().collect();
    let want = [
        "1Password.exe",
        "Bitwarden.exe",
        "lastpass*",
        "keeperpasswordmanager.exe",
        "keeper*",
        "CredentialUIBroker.exe",
        "consent.exe",
        "SecHealthUI.exe",
        "KeePass.exe",
        "KeePassXC.exe",
    ];
    assert_eq!(entries, want.into_iter().collect());
}

#[test]
#[cfg(target_os = "linux")]
fn every_linux_protected_app_is_blocked() {
    for id in LINUX {
        assert!(blocked(id, "Vault"), "{id}");
    }
    for title in ["Authentication Required", "Authentication required", "Unlock Keyring", "Unlock Login Keyring"] {
        assert!(blocked("gnome-shell", title), "{title}");
    }
    let entries: std::collections::BTreeSet<&str> = current_protected_app_ids().into_iter().collect();
    let want = [
        "org.gnome.Seahorse.desktop",
        "org.gnome.Seahorse",
        "org.gnome.seahorse.Application.desktop",
        "org.gnome.seahorse.Application",
        "seahorse",
        "1password.desktop",
        "1password",
        "com.onepassword.OnePassword.desktop",
        "com.onepassword.OnePassword",
        "bitwarden.desktop",
        "bitwarden",
        "com.bitwarden.desktop.desktop",
        "com.bitwarden.desktop",
        "bitwarden_bitwarden.desktop",
        "bitwarden_bitwarden",
        "keeper*",
        "org.kde.kwalletmanager.desktop",
        "org.kde.kwalletmanager",
        "kwalletmanager5-kwalletd.desktop",
        "org.kde.kwalletmanager5.desktop",
        "org.kde.kwalletmanager5",
        "kwalletmanager5",
        "kwalletd5",
        "kwalletd6",
        "gcr-prompter.desktop",
        "gcr-prompter",
        "org.kde.polkit-kde-authentication-agent-1.desktop",
        "org.kde.polkit-kde-authentication-agent-1",
        "polkit-kde-authentication-agent-1.desktop",
        "polkit-kde-authentication-agent-1",
        "keepass2.desktop",
        "keepass2",
        "org.keepassxc.KeePassXC.desktop",
        "org.keepassxc.KeePassXC",
        "keepassxc.desktop",
        "keepassxc",
    ];
    assert_eq!(entries, want.into_iter().collect());
}

#[test]
fn macos_defaults_stay_blocked_on_every_system() {
    for id in MACOS {
        assert!(blocked(id, "Vault"), "{id}");
    }
}

#[test]
fn ordinary_apps_and_titles_are_not_blocked() {
    for id in [
        "explorer.exe",
        "notepad.exe",
        "chrome.exe",
        "Code.exe",
        "mspaint.exe",
        "org.gnome.Nautilus",
        "gnome-shell",
        "org.kde.dolphin",
        "code.desktop",
        "firefox",
        "polkit",
        "1password-cli",
        "kwallet",
    ] {
        assert!(!blocked(id, "Documents"), "{id}");
    }
}

#[test]
fn the_other_systems_names_do_not_leak_into_this_one() {
    if cfg!(windows) {
        assert!(!blocked("gcr-prompter", "Documents"));
        assert!(!blocked("explorer.exe", "Authentication Required"));
    } else if cfg!(target_os = "linux") {
        assert!(!blocked("consent.exe", "Documents"));
        assert!(!blocked("nautilus", "Credential Manager"));
    } else {
        assert!(!blocked("1Password.exe", "Documents"));
        assert!(!blocked("gcr-prompter", "Documents"));
    }
}

#[test]
fn every_macos_default_has_a_row() {
    let rows: Vec<&str> = PROTECTED_APPS.iter().filter_map(|app| app.macos).collect();
    assert_eq!(rows, MACOS);
}

#[test]
fn identifiers_compare_without_case_and_windows_paths_reduce_to_the_file_name() {
    assert_eq!(normalized_app_id("1Password"), "1password");
    let path = normalized_app_id(r"C:\Users\me\AppData\Local\1Password\app\8\1Password.exe");
    if cfg!(windows) {
        assert_eq!(path, "1password.exe");
    } else {
        assert_eq!(path, r"c:\users\me\appdata\local\1password\app\8\1password.exe");
    }
}

#[test]
fn a_pattern_matches_only_its_prefix() {
    let guard = TrustGuard::new(["vault*"], Vec::<String>::new());
    assert!(guard.is_window_blocked(Some(&WindowContext::new("VaultApp.exe", ""))));
    assert!(!guard.is_window_blocked(Some(&WindowContext::new("myvault.exe", ""))));
    assert!(!guard.is_window_blocked(Some(&WindowContext::new("vaul", ""))));
}
