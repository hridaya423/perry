use perry_engine::settings::SettingsPage;

#[test]
fn test_every_old_tab_opens_its_new_page() {
    let expected = [
        ("general", SettingsPage::General),
        ("voice", SettingsPage::Voice),
        ("runtimes", SettingsPage::Brain),
        ("integrations", SettingsPage::Apps),
        ("memory", SettingsPage::You),
        ("safety", SettingsPage::Privacy),
    ];
    for (old, page) in expected {
        assert_eq!(SettingsPage::from_stored(old), page, "{old}");
    }
    assert_eq!(SettingsPage::from_stored("unknown"), SettingsPage::General);
    for page in SettingsPage::ALL {
        assert_eq!(SettingsPage::from_stored(page.raw_value()), page);
    }
}

#[test]
fn test_perry_tool_pages_open_the_matching_page() {
    assert_eq!(SettingsPage::from_perry_page(Some("voice")), SettingsPage::Voice);
    assert_eq!(SettingsPage::from_perry_page(Some("apps")), SettingsPage::Apps);
    assert_eq!(SettingsPage::from_perry_page(Some("memory")), SettingsPage::You);
    assert_eq!(SettingsPage::from_perry_page(Some("brain")), SettingsPage::Brain);
    assert_eq!(SettingsPage::from_perry_page(Some("perrys")), SettingsPage::Brain);
    assert_eq!(SettingsPage::from_perry_page(None), SettingsPage::General);
}

#[test]
fn test_the_sidebar_lists_every_page_once_in_plan_order() {
    let pages: Vec<SettingsPage> = SettingsPage::GROUPS.iter().flat_map(|(_, pages)| pages.iter().copied()).collect();
    assert_eq!(
        pages,
        [
            SettingsPage::General,
            SettingsPage::You,
            SettingsPage::Voice,
            SettingsPage::Dictation,
            SettingsPage::Shortcuts,
            SettingsPage::Brain,
            SettingsPage::Apps,
            SettingsPage::Privacy
        ]
    );
    let titles: Vec<Option<&str>> = SettingsPage::GROUPS.iter().map(|(title, _)| *title).collect();
    assert_eq!(titles, [None, Some("Talk"), Some("Connect"), Some("Trust")]);
}

#[test]
fn test_recovery_links_name_the_new_page() {
    assert_eq!(SettingsPage::Brain.recovery_title(), "Open Brain settings");
    assert_eq!(SettingsPage::Privacy.recovery_title(), "Open Privacy settings");
}
