fn escape_service(service: &str) -> String {
    let mut escaped = String::with_capacity(service.len());
    for character in service.chars() {
        match character {
            '%' => escaped.push_str("%25"),
            '/' => escaped.push_str("%2F"),
            '*' => escaped.push_str("%2A"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// The Credential Manager target name of a Keychain-style item:
/// `service/account`, with `%`, `/` and `*` in the service percent-escaped so
/// every pair has its own target and `service/*` lists exactly one service.
pub fn credential_target(service: &str, account: &str) -> String {
    format!("{}/{account}", escape_service(service))
}

/// The `CredEnumerateW` filter that lists every target of `service`.
pub fn credential_filter(service: &str) -> String {
    format!("{}/*", escape_service(service))
}

/// The account of `target` when it belongs to `service`.
pub fn credential_account<'a>(service: &str, target: &'a str) -> Option<&'a str> {
    target.strip_prefix(&escape_service(service))?.strip_prefix('/')
}

/// The Secret Service attributes of a Keychain-style item, as `secret-tool`
/// reads them: `secret-tool lookup service <service> account <account>`.
pub fn secret_service_attributes<'a>(service: &'a str, account: &'a str) -> Vec<(&'static str, &'a str)> {
    vec![("service", service), ("account", account)]
}

/// The label a keyring manager (Seahorse, KWalletManager) shows for an item.
pub fn secret_service_label(service: &str, account: &str) -> String {
    format!("{service}: {account}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_target_joins_service_and_account() {
        assert_eq!(credential_target("dev.perry.keys", "openai"), "dev.perry.keys/openai");
        assert_eq!(credential_filter("dev.perry.keys"), "dev.perry.keys/*");
    }

    #[test]
    fn credential_targets_never_collide_across_services() {
        assert_ne!(credential_target("a/b", "c"), credential_target("a", "b/c"));
        assert_ne!(credential_target("a%2Fb", "c"), credential_target("a/b", "c"));
        assert_eq!(credential_target("a/b*%", "c/d"), "a%2Fb%2A%25/c/d");
        assert_eq!(credential_filter("a*"), "a%2A/*");
    }

    #[test]
    fn credential_account_reads_back_only_its_own_service() {
        assert_eq!(credential_account("a/b", &credential_target("a/b", "c/d")), Some("c/d"));
        assert_eq!(credential_account("a", &credential_target("a/b", "c")), None);
        assert_eq!(credential_account("a", &credential_target("ab", "c")), None);
        assert_eq!(credential_account("a", &credential_target("a", "")), Some(""));
    }

    #[test]
    fn secret_service_names_match_secret_tool() {
        assert_eq!(
            secret_service_attributes("dev.perry.keys", "openai"),
            vec![("service", "dev.perry.keys"), ("account", "openai")]
        );
        assert_eq!(secret_service_label("dev.perry.keys", "openai"), "dev.perry.keys: openai");
    }
}
