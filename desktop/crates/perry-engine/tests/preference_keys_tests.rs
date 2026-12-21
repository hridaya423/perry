use perry_contract::state::settings::PreferenceKey;
use perry_engine::preferences::{key_name, set, snapshot};
use perry_platform::defaults::{Defaults, MemoryDefaults};
use serde_json::{Value, json};

fn every_key() -> Vec<PreferenceKey> {
    let typescript = perry_contract::typescript();
    let line = typescript.lines().find(|line| line.starts_with("export type PreferenceKey = ")).unwrap();
    line.split('"').skip(1).step_by(2).map(|name| serde_json::from_value(Value::from(name)).unwrap()).collect()
}

#[test]
fn every_preference_key_writes_the_defaults_key_it_names() {
    let keys = every_key();
    assert!(keys.len() > 40);
    for key in keys {
        let defaults = MemoryDefaults::default();
        let probe = json!({ "probe": 1 });
        match set(&defaults, key, &probe) {
            Ok(()) => assert_eq!(defaults.object(&key_name(key)), Some(probe), "{key:?}"),
            Err(message) => {
                assert!(message.starts_with(&format!("{} cannot hold", key_name(key))), "{key:?}: {message}")
            }
        }
    }
}

#[test]
fn null_resets_a_preference_to_its_fallback() {
    let defaults = MemoryDefaults::default();
    set(&defaults, PreferenceKey::SoundsEnabled, &Value::from(false)).unwrap();
    assert!(!snapshot(&defaults).sounds_enabled);
    set(&defaults, PreferenceKey::SoundsEnabled, &Value::Null).unwrap();
    assert!(snapshot(&defaults).sounds_enabled);
    assert_eq!(defaults.object("perry.sounds.enabled"), None);
}
