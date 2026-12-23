use std::path::Path;
use std::sync::Arc;

use perry_core::activity_log::{ActivityEntry, ActivityLog, ActivityOutcome};
use perry_core::keychain_store::{DEFAULT_SERVICE, ERR_SEC_DECODE, KeychainError, KeychainStore};
use perry_core::permission_probe::PermissionSnapshot;
use perry_core::symbolic_hotkeys::conflicts;
use perry_core::voice_configuration::{Dictionary, VoiceDictionaryStore};
use perry_core::{PersistenceError, TrustTier};
use perry_platform::permissions::PlatformPermissions;
use perry_platform::testing::{FixedPermissionProbe, FixedSystemHotkeys, MemoryFileSystem, MemorySecretStore};
use perry_platform::{FileSystem, PermissionStatus, SymbolicHotkey, SystemHotkeys};

#[test]
fn keychain_round_trips_and_lists_sorted_unique_accounts() {
    let secrets = Arc::new(MemorySecretStore::default());
    let keychain = KeychainStore::new(DEFAULT_SERVICE, secrets.clone());
    keychain.save("s3cret", "openai").unwrap();
    keychain.save("other", "anthropic").unwrap();
    keychain.save("replaced", "openai").unwrap();
    KeychainStore::new("another.service", secrets.clone()).save("x", "elsewhere").unwrap();

    assert_eq!(keychain.read_checked("openai").unwrap().as_deref(), Some("replaced"));
    assert_eq!(keychain.read_checked("missing").unwrap(), None);
    assert_eq!(keychain.accounts().unwrap(), vec!["anthropic", "openai"]);
    keychain.delete_checked("openai").unwrap();
    keychain.delete_checked("openai").unwrap();
    assert_eq!(keychain.read_checked("openai").unwrap(), None);
}

#[test]
fn keychain_reports_undecodable_items_and_store_failures() {
    let secrets = Arc::new(MemorySecretStore::default());
    let keychain = KeychainStore::new(DEFAULT_SERVICE, secrets.clone());
    secrets.insert_raw(DEFAULT_SERVICE, "binary", &[0xff, 0xfe]);
    assert_eq!(keychain.read_checked("binary"), Err(KeychainError::Unhandled(ERR_SEC_DECODE)));
    secrets.insert_raw(DEFAULT_SERVICE, "", b"x");
    assert_eq!(keychain.accounts(), Err(KeychainError::Unhandled(ERR_SEC_DECODE)));
    secrets.fail_with(Some(-25308));
    assert_eq!(keychain.save("x", "y"), Err(KeychainError::Unhandled(-25308)));
    assert_eq!(keychain.delete_checked("y"), Err(KeychainError::Unhandled(-25308)));
}

#[test]
fn permission_snapshot_requires_accessibility_and_screen_recording() {
    let granted = FixedPermissionProbe {
        accessibility: true,
        screen_recording: PermissionStatus::Granted,
        input_monitoring: false,
        microphone: PermissionStatus::NotDetermined,
        microphone_request_result: true,
        platform: PlatformPermissions::Unknown,
    };
    let snapshot = PermissionSnapshot::probe(&granted);
    assert!(snapshot.required_permissions_granted());
    assert_eq!(snapshot.microphone, PermissionStatus::NotDetermined);
    assert!(!snapshot.input_monitoring);
    let denied = FixedPermissionProbe { screen_recording: PermissionStatus::Denied, ..granted };
    assert!(!PermissionSnapshot::probe(&denied).required_permissions_granted());
    let untrusted = FixedPermissionProbe { accessibility: false, ..granted };
    assert!(!PermissionSnapshot::probe(&untrusted).required_permissions_granted());
    assert_eq!(PermissionStatus::NotDetermined.raw_value(), "notDetermined");
}

#[test]
fn system_hotkeys_feed_conflict_checks() {
    let source = FixedSystemHotkeys(vec![SymbolicHotkey { key_code: 49, modifiers: 1_048_576 }]);
    assert!(conflicts(49, 1_048_576, &source.reserved()));
    assert!(!conflicts(49, 0, &source.reserved()));
}

#[test]
fn stores_work_on_the_in_memory_file_system() {
    let file_system: Arc<dyn FileSystem> = Arc::new(MemoryFileSystem::default());
    let root = Path::new("/perry");
    let mut log = ActivityLog::with_file_system(Some(root), file_system.clone());
    assert!(log.record(ActivityEntry::new("one", None, TrustTier::Green, ActivityOutcome::Allowed, true)));
    assert!(log.record(ActivityEntry::new("two", None, TrustTier::Green, ActivityOutcome::Allowed, true)));
    assert!(file_system.exists(&root.join("activity-log.json.backup")));
    file_system.write_atomic(&root.join("activity-log.json"), b"garbage").unwrap();
    let recovered = ActivityLog::with_file_system(Some(root), file_system.clone());
    assert_eq!(recovered.snapshot().len(), 1);
    assert!(matches!(recovered.last_persistence_error(), Some(PersistenceError::RecoveredCorruptFile { .. })));

    let voice = VoiceDictionaryStore::with_file_system(Some(root), file_system.clone());
    voice.set("perry", "Perry").unwrap();
    assert_eq!(voice.entries().unwrap(), Dictionary::from([("perry".into(), "Perry".into())]));
}
