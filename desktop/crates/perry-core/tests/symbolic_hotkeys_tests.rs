use perry_core::symbolic_hotkeys::{conflicts, entries};
use perry_platform::SymbolicHotkey;
use serde_json::{Map, Value, json};

fn plist() -> Map<String, Value> {
    let Value::Object(plist) = json!({
        "AppleSymbolicHotKeys": {
            "61": {
                "enabled": 1,
                "value": { "type": "standard", "parameters": [32, 49, 1572864] },
            },
            "64": {
                "enabled": 0,
                "value": { "type": "standard", "parameters": [32, 49, 1572864] },
            },
            "200": { "enabled": 1 },
        },
    }) else {
        unreachable!()
    };
    plist
}

#[test]
fn test_entries_parses_enabled_hotkeys_only() {
    let entries = entries(&plist());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries.first(), Some(&SymbolicHotkey { key_code: 49, modifiers: 1572864 }));
}

#[test]
fn test_conflicts_matches_key_code_and_modifiers() {
    let entries = entries(&plist());
    assert!(conflicts(49, 1572864, &entries));
    assert!(!conflicts(49, 262144, &entries));
    assert!(!conflicts(48, 1572864, &entries));
}

#[test]
fn test_entries_from_missing_or_empty_plist() {
    assert!(entries(&Map::new()).is_empty());
    let Value::Object(nope) = json!({ "AppleSymbolicHotKeys": "nope" }) else { unreachable!() };
    assert!(entries(&nope).is_empty());
}
