use std::collections::HashSet;

use perry_core::integration_descriptor::CredentialReference;
use perry_core::json;

#[test]
fn test_credential_reference_codable_state_contains_only_lookup_coordinates() {
    let reference = CredentialReference { service: "dev.perry.tests".into(), account: "example".into() };

    let data = json::encode(&reference, json::Format::COMPACT).unwrap();
    let object: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&data).unwrap();
    assert!(object.values().all(serde_json::Value::is_string));
    let decoded: CredentialReference = json::decode(&data).unwrap();

    assert_eq!(object.keys().map(String::as_str).collect::<HashSet<_>>(), HashSet::from(["service", "account"]));
    assert_eq!(decoded, reference);
    assert!(!String::from_utf8(data).unwrap().contains("secret"));
}
