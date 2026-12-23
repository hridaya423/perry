use perry_brain::mcp::server::socket_auth;

fn directory() -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(uuid::Uuid::new_v4().to_string());
    (root, directory)
}

#[test]
fn test_ensure_token_creates0600() {
    let (_root, dir) = directory();
    let token = socket_auth::ensure_token(&dir).unwrap();
    assert_eq!(perry_core::text::character_count(&token), 64);
    let path = dir.join(socket_auth::TOKEN_FILE_NAME);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    #[cfg(windows)]
    assert!(perry_platform::private_file::is_owner_only(&path).unwrap());
}

#[test]
fn test_token_persists_across_reads() {
    let (_root, dir) = directory();
    let first = socket_auth::ensure_token(&dir).unwrap();
    assert_eq!(socket_auth::ensure_token(&dir).unwrap(), first);
}

#[test]
fn test_authorize() {
    let (_root, dir) = directory();
    let token = socket_auth::ensure_token(&dir).unwrap();
    assert!(socket_auth::authorize(&token, &dir));
    assert!(!socket_auth::authorize("wrong", &dir));
    assert!(!socket_auth::authorize("", &dir));
    assert!(!socket_auth::authorize(&"a".repeat(64), &dir.join("nope")));
}

#[test]
fn test_mint_token_rotates_and_retires_the_previous_token() {
    let (_root, dir) = directory();
    let first = socket_auth::mint_token(&dir).unwrap();
    let second = socket_auth::mint_token(&dir).unwrap();
    assert_ne!(first, second);
    assert!(socket_auth::authorize(&second, &dir));
    assert!(!socket_auth::authorize(&first, &dir));
}
