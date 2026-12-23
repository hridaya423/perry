use perry_guide::ax_models::AXSnapshot;
use perry_guide::guide_plan::{GuideObservation, GuidePlannerError, GuideTargetValidator};

fn refused(app_id: &str, title: &str) -> bool {
    let observation = GuideObservation::new(AXSnapshot::new(app_id, title, Vec::new()));
    match GuideTargetValidator::require_unprotected(&observation) {
        Err(GuidePlannerError::ProtectedWindow) => true,
        Ok(()) => false,
        Err(other) => panic!("unexpected {other:?}"),
    }
}

fn protected_on_this_system() -> (Vec<&'static str>, Vec<&'static str>) {
    if cfg!(windows) {
        (
            vec![
                "1Password.exe",
                "Bitwarden.exe",
                "LastPass.exe",
                "keeperpasswordmanager.exe",
                "CredentialUIBroker.exe",
                "consent.exe",
                "SecHealthUI.exe",
            ],
            vec!["Credential Manager"],
        )
    } else if cfg!(target_os = "linux") {
        (
            vec![
                "org.gnome.Seahorse",
                "org.gnome.seahorse.Application.desktop",
                "1password.desktop",
                "1Password",
                "com.onepassword.OnePassword",
                "bitwarden.desktop",
                "com.bitwarden.desktop.desktop",
                "bitwarden_bitwarden.desktop",
                "keepersecurity",
                "org.kde.kwalletmanager.desktop",
                "org.kde.kwalletmanager5.desktop",
                "kwalletd6",
                "Gcr-prompter",
                "polkit-kde-authentication-agent-1",
            ],
            vec!["Authentication Required", "Unlock Login Keyring"],
        )
    } else {
        (vec!["com.agilebits.onepassword-osx", "com.bitwarden.desktop", "com.keepersecurity.KeeperDesktop"], vec![])
    }
}

#[test]
fn guide_refuses_every_protected_app_of_this_system() {
    let (apps, titles) = protected_on_this_system();
    for app in apps {
        assert!(refused(app, "Vault"), "{app}");
    }
    for title in titles {
        assert!(refused("explorer.exe", title), "{title}");
        assert!(refused("gnome-shell", title), "{title}");
    }
}

#[test]
fn guide_still_works_in_ordinary_apps() {
    for app in ["explorer.exe", "chrome.exe", "org.gnome.Nautilus", "gnome-shell", "com.apple.finder"] {
        assert!(!refused(app, "Documents"), "{app}");
    }
}
