use std::sync::Arc;

use perry_guide::app_skill_library::{AppSkillError, AppSkillLibrary, AppSkillSource};
use perry_platform::defaults::MemoryDefaults;

#[test]
fn test_bundled_skills_cover_the_five_live_guide_apps() {
    let library = AppSkillLibrary::default();
    let bundle_ids =
        ["com.apple.finder", "com.apple.Preview", "com.apple.Notes", "com.apple.systempreferences", "com.apple.Safari"];
    assert_eq!(bundle_ids.iter().filter_map(|id| library.skill(Some(id))).count(), bundle_ids.len());
}

#[test]
fn test_bundled_skills_cover_the_scorecard_apps() {
    let library = AppSkillLibrary::default();
    let bundle_ids = [
        "com.blackmagic-design.DaVinciResolve",
        "com.figma.Desktop",
        "com.microsoft.Excel",
        "notion.id",
        "com.tinyspeck.slackmacgap",
        "com.google.Chrome",
        "com.apple.finder",
        "com.apple.iWork.Keynote",
        "com.apple.FinalCut",
        "com.apple.logic10",
        "com.apple.systempreferences",
    ];
    for bundle_id in bundle_ids {
        assert!(library.skill(Some(bundle_id)).is_some(), "missing bundled skill for {bundle_id}");
    }
}

#[test]
fn test_user_skill_overrides_the_bundled_skill() {
    let directory = tempfile::tempdir().unwrap();
    let library = AppSkillLibrary::with_storage(directory.path().join(uuid::Uuid::new_v4().to_string()));
    library.save("User Finder instructions", "com.apple.finder").unwrap();
    assert_eq!(library.skill(Some("com.apple.finder")).map(|s| s.source), Some(AppSkillSource::User));
    assert_eq!(library.prompt_context(Some("com.apple.finder")).as_deref(), Some("User Finder instructions"));
}

#[test]
fn test_user_skill_display_name_derives_from_bundle_id() {
    let directory = tempfile::tempdir().unwrap();
    let library = AppSkillLibrary::with_storage(directory.path().join(uuid::Uuid::new_v4().to_string()));
    library.save("custom notes", "com.example.Prompter").unwrap();
    assert_eq!(library.skill(Some("com.example.Prompter")).map(|s| s.display_name).as_deref(), Some("Prompter"));
}

#[test]
fn test_oversized_skill_is_rejected_on_save_and_ignored_on_load() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(uuid::Uuid::new_v4().to_string());
    let library = AppSkillLibrary::with_storage(&directory);
    let oversized = "x".repeat(AppSkillLibrary::MAXIMUM_SKILL_BYTES + 1);

    assert_eq!(library.save(&oversized, "com.example.big").err(), Some(AppSkillError::SkillTooLarge));

    let skills_directory = directory.join("AppSkills");
    std::fs::create_dir_all(&skills_directory).unwrap();
    std::fs::write(skills_directory.join("com.example.big.md"), &oversized).unwrap();
    assert!(library.skill(Some("com.example.big")).is_none());
}

#[test]
fn test_invalid_bundle_i_ds_cannot_escape_the_skill_directory() {
    let library = AppSkillLibrary::with_storage(std::env::temp_dir());
    assert!(library.skill(Some("../../secrets")).is_none());
    assert!(library.save("bad", "../../secrets").is_err());
}

#[test]
fn test_skill_activation_controls_prompt_injection() {
    let library = AppSkillLibrary::new(None, Arc::new(MemoryDefaults::default()));

    assert!(library.prompt_context(Some("com.apple.finder")).is_some());
    library.set_enabled(false, "com.apple.finder");
    assert!(library.prompt_context(Some("com.apple.finder")).is_none());

    library.set_enabled(true, "com.apple.finder");
    assert!(library.prompt_context(Some("com.apple.finder")).is_some());
}

#[test]
fn this_systems_app_names_find_their_bundled_skill() {
    let library = AppSkillLibrary::default();
    let names: &[&str] = if cfg!(windows) {
        &["chrome.exe", "CHROME.EXE", "Chrome.exe", "code.exe", "Slack.exe"]
    } else if cfg!(target_os = "linux") {
        &["google-chrome.desktop", "code.desktop", "slack.desktop"]
    } else {
        &["com.google.Chrome", "com.microsoft.VSCode"]
    };
    for name in names {
        let skill = library.skill(Some(name));
        assert!(skill.as_ref().is_some_and(|skill| skill.source == AppSkillSource::Bundled), "{name}");
    }
    assert!(library.skill(Some("notepad.exe")).is_none());
}

#[test]
fn test_settings_list_bundled_skills_under_this_systems_app_ids() {
    let library = AppSkillLibrary::new(None, Arc::new(MemoryDefaults::default()));
    let listed: Vec<(String, String)> =
        library.listed_skills().into_iter().map(|skill| (skill.bundle_id, skill.display_name)).collect();
    let chrome = perry_guide::app_identity::SKILL_APPS
        .iter()
        .find(|app| app.macos == "com.google.Chrome")
        .and_then(|app| app.current())
        .unwrap();
    assert!(listed.iter().any(|(id, name)| id == chrome && name == "Google Chrome"), "{listed:?}");
    if cfg!(target_os = "macos") {
        assert_eq!(listed.len(), library.all_skills().len());
    } else {
        assert!(!listed.iter().any(|(id, _)| id.starts_with("com.apple.")), "{listed:?}");
        assert!(listed.len() < library.all_skills().len());
        let ids: Vec<&str> = listed.iter().map(|(id, _)| id.as_str()).collect();
        let expected: &[&str] = if cfg!(windows) {
            &["Code.exe", "EXCEL.EXE", "Figma.exe", "Notion.exe", "Resolve.exe", "chrome.exe", "slack.exe"]
        } else {
            &["code.desktop", "com.blackmagicdesign.resolve.desktop", "google-chrome.desktop", "slack.desktop"]
        };
        assert_eq!(ids, expected);
    }
}
