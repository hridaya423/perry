use std::sync::Arc;

use perry_core::keychain_store::KeychainStore;
use perry_platform::SecretStore;
use perry_platform::testing::MemorySecretStore;

fn round_trip(backing: Arc<dyn SecretStore>, service: &str) {
    let store = KeychainStore::new(service, backing);
    struct Cleanup<'a>(&'a KeychainStore);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = self.0.delete_checked("test-key");
        }
    }
    let _cleanup = Cleanup(&store);

    store.save("secret-one", "test-key").unwrap();
    assert_eq!(store.read_checked("test-key").unwrap().as_deref(), Some("secret-one"));

    store.save("secret-two", "test-key").unwrap();
    assert_eq!(store.read_checked("test-key").unwrap().as_deref(), Some("secret-two"));

    store.delete_checked("test-key").unwrap();
    assert_eq!(store.read_checked("test-key").unwrap(), None);
}

#[test]
fn test_keychain_round_trip() {
    round_trip(Arc::new(MemorySecretStore::default()), "dev.perry.tests");
}

#[cfg(windows)]
#[test]
#[ignore = "live: needs Credential Manager in the logged-in session"]
fn live_keychain_round_trip_credential_manager() {
    let overflow = tempfile::tempdir().unwrap();
    let store = perry_platform::secrets::CredentialManagerStore::with_overflow_dir(overflow.path());
    round_trip(Arc::new(store), &format!("dev.perry.tests/{}", uuid::Uuid::new_v4().simple()));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "live: needs an unlocked Secret Service on the session bus"]
fn live_keychain_round_trip_secret_service() {
    let store = perry_platform::secrets::SecretServiceStore::connect().expect("Secret Service on the session bus");
    round_trip(Arc::new(store), &format!("dev.perry.tests/{}", uuid::Uuid::new_v4().simple()));
}
