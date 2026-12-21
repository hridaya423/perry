mod common;

use std::path::Path;

use common::*;
use perry_core::PersistenceError;
use perry_core::json;
use perry_core::voice_configuration::{
    DictationLanguageMode, DictationPreferences, Dictionary, TERMINAL_APP_IDS, TERMINAL_BUNDLE_IDS,
    VoiceDictionaryStore, insertion_text, is_terminal, normalize,
};

fn dictionary(pairs: &[(&str, &str)]) -> Dictionary {
    pairs.iter().map(|(spoken, replacement)| (spoken.to_string(), replacement.to_string())).collect()
}

fn quarantined_file(directory: &Path) -> Option<std::path::PathBuf> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.file_name().unwrap().to_string_lossy().starts_with("voice-dictionary.json.corrupt-"))
}

#[test]
fn test_dictionary_store_round_trips_and_cleans_entries() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join(uuid::Uuid::new_v4().to_string());
    let store = VoiceDictionaryStore::new(Some(&directory));

    store.save(&dictionary(&[("  perry  ", " Perry "), ("", "ignored"), ("empty", "  ")])).unwrap();

    assert_eq!(store.entries().unwrap(), dictionary(&[("perry", "Perry")]));
    let object = json_object(&directory.join("voice-dictionary.json"));
    assert_eq!(object["schemaVersion"].as_i64(), Some(1));
}

#[test]
fn test_dictionary_store_loads_legacy_dictionary_and_migrates_on_write() {
    let directory = tempfile::tempdir().unwrap();
    let file_path = directory.path().join("voice-dictionary.json");
    write(&file_path, &json::encode(&dictionary(&[("perry", "Perry")]), json::Format::COMPACT).unwrap());
    let store = VoiceDictionaryStore::new(Some(directory.path()));

    assert_eq!(store.entries().unwrap(), dictionary(&[("perry", "Perry")]));
    store.set("cua", "CUA").unwrap();

    let object = json_object(&file_path);
    assert_eq!(object["schemaVersion"].as_i64(), Some(1));
    assert_eq!(object["entries"].as_object().map(|entries| entries.len()), Some(2));
}

#[test]
fn test_dictionary_store_quarantines_corrupt_data_and_surfaces_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let file_path = directory.path().join("voice-dictionary.json");
    let corrupt = b"not-json".to_vec();
    write(&file_path, &corrupt);
    let store = VoiceDictionaryStore::new(Some(directory.path()));

    match store.entries() {
        Err(PersistenceError::RecoveredCorruptFile { quarantine_path, .. }) => {
            assert_eq!(std::fs::read(&quarantine_path).ok(), Some(corrupt));
        }
        other => panic!("expected recovered corrupt file, got {other:?}"),
    }
    assert!(!exists(&file_path));
    assert_eq!(store.entries().unwrap(), Dictionary::new());
}

#[test]
fn test_dictionary_store_rejects_unsupported_version() {
    let directory = tempfile::tempdir().unwrap();
    let file_path = directory.path().join("voice-dictionary.json");
    write(&file_path, br#"{"schemaVersion":99,"entries":{}}"#);
    let store = VoiceDictionaryStore::new(Some(directory.path()));

    match store.entries() {
        Err(PersistenceError::RecoveredCorruptFile { reason, .. }) => {
            assert!(reason.contains("unsupported voice dictionary version 99"));
        }
        other => panic!("expected unsupported version recovery, got {other:?}"),
    }
}

#[test]
fn test_dictionary_store_does_not_overwrite_corrupt_data_on_save() {
    let directory = tempfile::tempdir().unwrap();
    let file_path = directory.path().join("voice-dictionary.json");
    let corrupt = b"not-json".to_vec();
    write(&file_path, &corrupt);
    let store = VoiceDictionaryStore::new(Some(directory.path()));

    assert!(store.save(&dictionary(&[("perry", "Perry")])).is_err());
    assert!(!exists(&file_path));
    let quarantined_path = quarantined_file(directory.path()).expect("a quarantined file");
    assert_eq!(read(&quarantined_path), corrupt);
}

#[test]
fn test_dictionary_store_backs_up_previous_envelope() {
    let directory = tempfile::tempdir().unwrap();
    let store = VoiceDictionaryStore::new(Some(directory.path()));
    store.save(&dictionary(&[("perry", "Perry")])).unwrap();
    let original = read(&directory.path().join("voice-dictionary.json"));

    store.save(&dictionary(&[("cua", "CUA")])).unwrap();

    assert_eq!(read(&directory.path().join("voice-dictionary.json.backup")), original);
}

#[test]
fn test_dictionary_store_restores_valid_backup_after_primary_corruption() {
    let directory = tempfile::tempdir().unwrap();
    let store = VoiceDictionaryStore::new(Some(directory.path()));
    store.save(&dictionary(&[("perry", "Perry")])).unwrap();
    store.save(&dictionary(&[("cua", "CUA")])).unwrap();
    let file_path = directory.path().join("voice-dictionary.json");
    let backup_data = read(&directory.path().join("voice-dictionary.json.backup"));
    let corrupt_data = b"truncated-dictionary".to_vec();
    write(&file_path, &corrupt_data);

    let restored = store.entries().unwrap();

    assert_eq!(restored, dictionary(&[("perry", "Perry")]));
    assert_eq!(read(&file_path), backup_data);
    let quarantined_path = quarantined_file(directory.path()).expect("a quarantined file");
    assert_eq!(read(&quarantined_path), corrupt_data);
}

#[test]
fn test_voice_text_policy_applies_longest_dictionary_replacement() {
    let normalized =
        normalize("open perry workspace", None, &dictionary(&[("perry", "Perry"), ("perry workspace", "PerryDemo")]));

    assert_eq!(normalized, "open PerryDemo");
}

#[test]
fn test_insertion_text_collapses_terminal_newlines() {
    let text = insertion_text("type first line\nsecond line", Some("com.apple.Terminal"), &Dictionary::new(), true);

    assert_eq!(text.as_deref(), Some("first line second line"));
}

#[test]
fn test_dictation_preferences_normalize_custom_words() {
    let encoded = json::encode(
        &DictationPreferences::new(
            DictationLanguageMode::Fixed { identifier: "en-GB".into() },
            ["Perry", "perry", " "],
            Some(42),
        ),
        json::Format::COMPACT,
    )
    .unwrap();
    let decoded: DictationPreferences = json::decode(&encoded).unwrap();

    assert_eq!(decoded.custom_words, vec!["Perry"]);
    assert_eq!(decoded.language, DictationLanguageMode::Fixed { identifier: "en-GB".into() });
    assert_eq!(decoded.input_device_id, Some(42));
}

#[test]
fn test_longer_phrase_replaces_before_its_prefix() {
    let normalized = normalize("fly to new york", None, &dictionary(&[("new", "old"), ("new york", "NYC")]));

    assert_eq!(normalized, "fly to NYC");
}

#[test]
fn test_windows_and_linux_terminals_join_lines() {
    let terminals = [
        "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
        "WindowsTerminal.exe",
        "windowsterminal.exe",
        "conhost.exe",
        "powershell.exe",
        "pwsh.exe",
        "Code.exe",
        "org.gnome.Terminal",
        "org.gnome.Terminal.desktop",
        "gnome-terminal-server",
        "Gnome-terminal",
        "org.kde.konsole.desktop",
        "konsole",
        "xfce4-terminal",
        "XTerm",
        "kitty",
        "Alacritty",
        "org.wezfurlong.wezterm",
        "code",
    ];
    for terminal in terminals {
        assert!(is_terminal(terminal), "{terminal}");
        assert_eq!(
            insertion_text("type first line\nsecond line", Some(terminal), &Dictionary::new(), true).as_deref(),
            Some("first line second line"),
            "{terminal}"
        );
    }
    for app in TERMINAL_APP_IDS.iter().chain(&TERMINAL_BUNDLE_IDS) {
        assert!(is_terminal(app), "{app}");
    }
}

#[test]
fn test_other_apps_keep_newlines() {
    for app in ["notepad.exe", "org.gnome.TextEditor", "com.apple.terminal", "Terminal", "explorer.exe", ".desktop", ""]
    {
        assert!(!is_terminal(app), "{app}");
        assert_eq!(normalize("first line\nsecond line", Some(app), &Dictionary::new()), "first line\nsecond line");
    }
}
