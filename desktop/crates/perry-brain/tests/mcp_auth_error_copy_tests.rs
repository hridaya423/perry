use perry_brain::mcp::authorization::McpAuthError;

#[test]
fn test_every_message_speaks_in_the_first_person() {
    let all = [
        McpAuthError::DiscoveryFailed,
        McpAuthError::PkceUnsupported,
        McpAuthError::NoClientRegistration,
        McpAuthError::RegistrationFailed,
        McpAuthError::StateMismatch,
        McpAuthError::IssuerMismatch,
        McpAuthError::Denied,
        McpAuthError::TokenExchangeFailed,
        McpAuthError::SignInRequired,
        McpAuthError::CredentialNotSaved,
        McpAuthError::BrowserUnavailable,
        McpAuthError::TimedOut,
    ];
    for error in all {
        let message = error.error_description();
        assert!(!message.is_empty());
        assert!(!message.contains("Perry"), "{message}");
    }
    assert_eq!(McpAuthError::DiscoveryFailed.error_description(), "I couldn’t find how to sign in to this server.");
    assert_eq!(McpAuthError::BrowserUnavailable.error_description(), "I couldn’t open your browser.");
}
