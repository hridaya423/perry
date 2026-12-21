use perry_core::network_endpoint_policy::{NetworkEndpointError, require_safe};

#[test]
fn test_allows_encrypted_remote_endpoints() {
    require_safe("https://api.example.com/v1").unwrap();
    require_safe("wss://api.example.com/realtime").unwrap();
}

#[test]
fn test_allows_plaintext_loopback_endpoints() {
    require_safe("http://localhost:8080").unwrap();
    require_safe("ws://127.0.0.1:9000").unwrap();
    require_safe("http://[::1]:8080").unwrap();
}

#[test]
fn test_rejects_plaintext_remote_endpoints() {
    assert_eq!(require_safe("http://api.example.com"), Err(NetworkEndpointError::InsecureRemoteEndpoint));
    assert_eq!(require_safe("ws://192.168.1.20:9000"), Err(NetworkEndpointError::InsecureRemoteEndpoint));
}

#[test]
fn test_rejects_unsupported_schemes() {
    assert_eq!(require_safe("ftp://example.com"), Err(NetworkEndpointError::UnsupportedScheme("ftp".into())));
}

#[test]
fn test_percent_encoded_hosts_are_read_decoded() {
    require_safe("http://%31%32%37.0.0.1:8080/x").unwrap();
    require_safe("http://%6Cocalhost").unwrap();
    require_safe("http://%3A%3A1").unwrap();
    assert_eq!(require_safe("http://[%3A%3A1]"), Err(NetworkEndpointError::InsecureRemoteEndpoint));
    assert_eq!(require_safe("http://%31%32%37.0.0.1.evil.com"), Err(NetworkEndpointError::InsecureRemoteEndpoint));
    assert_eq!(require_safe("http://%00127.0.0.1"), Err(NetworkEndpointError::InsecureRemoteEndpoint));
    for malformed in ["http://%zz", "http://%4", "http://%+1", "http://%FF", "https://%"] {
        assert_eq!(require_safe(malformed), Err(NetworkEndpointError::MissingHost), "{malformed}");
    }
}
