//! The pure decisions behind the window, capture, accessibility, insertion and
//! clipboard services, on every system.

use perry_platform::accessibility::roles::{
    AtspiStates, atspi_is_editable, atspi_is_secure, atspi_state, document_path, uia_is_editable, uia_role,
};
use perry_platform::accessibility::{AppChange, app_changes};
use perry_platform::clipboard::formats::{
    ClipboardSnapshot, text_from_utf16_bytes, utf16_bytes, windows_format_restorable, x11_decode_text, x11_encode_text,
    x11_target_restorable, x11_text_target,
};
use perry_platform::service::ServiceError;
use perry_platform::text_insertion::{
    HIGH_INTEGRITY, Keystroke, MEDIUM_INTEGRITY, keystrokes, may_restore, uipi_blocks,
};
use perry_platform::window_capture::{OWN_WINDOW, bgra_to_rgba, refuse_own};
use perry_platform::workspace::AppRef;
use perry_platform::workspace::rules::{
    LinuxSession, atspi_window_id, desktop_entry_value, executable_name, linux_desktop_id, linux_session,
    parse_wm_class, windows_app_name, windows_listable,
};
use proptest::prelude::*;

fn app(id: &str, process_id: u32) -> AppRef {
    AppRef { id: id.into(), name: id.into(), process_id }
}

#[test]
fn test_windows_listable_keeps_app_windows_only() {
    assert!(windows_listable(true, false, 0x0000_0100, "Notepad", 800.0, 600.0));
    assert!(!windows_listable(false, false, 0, "Notepad", 800.0, 600.0), "hidden");
    assert!(!windows_listable(true, true, 0, "Notepad", 800.0, 600.0), "cloaked on another desktop");
    assert!(!windows_listable(true, false, 0x80, "Overlay", 800.0, 600.0), "tool window");
    assert!(!windows_listable(true, false, 0x0800_0000, "Overlay", 800.0, 600.0), "non-activating");
    assert!(
        windows_listable(true, false, 0x80 | 0x0004_0000, "Palette", 800.0, 600.0),
        "tool window asking for the task bar"
    );
    for shell in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        assert!(!windows_listable(true, false, 0, shell, 1920.0, 1080.0), "{shell}");
    }
    assert!(!windows_listable(true, false, 0, "Notepad", 0.0, 600.0), "empty");
}

#[test]
fn test_windows_app_identity_is_the_executable_file_name() {
    assert_eq!(executable_name(r"C:\Program Files\1Password\app\8\1Password.exe"), "1Password.exe");
    assert_eq!(executable_name("notepad.exe"), "notepad.exe");
    assert_eq!(windows_app_name(Some("Notepad"), r"C:\Windows\notepad.exe"), "Notepad");
    assert_eq!(windows_app_name(Some("  "), r"C:\Windows\notepad.EXE"), "notepad");
    assert_eq!(windows_app_name(None, "tool"), "tool");
}

#[test]
fn test_wm_class_has_instance_then_class() {
    assert_eq!(parse_wm_class(b"mousepad\0Mousepad\0"), (Some("mousepad".into()), Some("Mousepad".into())));
    assert_eq!(parse_wm_class(b"\0Only\0"), (None, Some("Only".into())));
    assert_eq!(parse_wm_class(b""), (None, None));
}

#[test]
fn test_desktop_id_from_hints_then_startup_wm_class() {
    let installed = [
        ("org.xfce.mousepad.desktop", "[Desktop Entry]\nName=Mousepad\nExec=mousepad %F\n"),
        ("1password.desktop", "[Desktop Entry]\nName=1Password\nStartupWMClass=1Password\n"),
        ("ignored.desktop", "[Other]\nStartupWMClass=Mousepad\n"),
    ];
    assert_eq!(
        linux_desktop_id(&["org.xfce.mousepad"], Some("Mousepad"), installed),
        Some("org.xfce.mousepad.desktop".into())
    );
    assert_eq!(linux_desktop_id(&["1password"], Some("1Password"), installed), Some("1password.desktop".into()));
    assert_eq!(linux_desktop_id(&["electron"], Some("1password"), installed), Some("1password.desktop".into()));
    assert_eq!(
        linux_desktop_id(&["mousepad"], Some("Mousepad"), installed),
        None,
        "a StartupWMClass outside [Desktop Entry] does not count"
    );
    assert_eq!(desktop_entry_value(installed[0].1, "Name"), Some("Mousepad"));
}

#[test]
fn test_linux_session_follows_the_session_type_then_the_sockets() {
    assert_eq!(linux_session(Some("wayland"), Some("wayland-0"), Some(":0")), Some(LinuxSession::Wayland));
    assert_eq!(linux_session(Some("x11"), Some("wayland-0"), Some(":97")), Some(LinuxSession::X11));
    assert_eq!(linux_session(Some("tty"), Some("wayland-0"), Some(":0")), Some(LinuxSession::Wayland));
    assert_eq!(linux_session(None, None, Some(":0")), Some(LinuxSession::X11));
    assert_eq!(linux_session(None, Some(" "), None), None);
}

#[test]
fn test_atspi_window_ids_are_stable_and_distinct() {
    let id = atspi_window_id(":1.42", "/org/a11y/atspi/accessible/3");
    assert_eq!(id, atspi_window_id(":1.42", "/org/a11y/atspi/accessible/3"));
    assert_ne!(id, atspi_window_id(":1.43", "/org/a11y/atspi/accessible/3"));
    assert_ne!(atspi_window_id(":1.4", "2/x"), atspi_window_id(":1.42", "/x"));
}

#[test]
fn test_uia_roles_match_the_dictation_roles() {
    assert_eq!(uia_role(50004), "edit");
    assert_eq!(uia_role(50030), "document");
    assert_eq!(uia_role(50003), "combo box");
    assert_eq!(uia_role(50020), "text");
    assert_eq!(uia_role(50000), "button");
    assert_eq!(uia_role(50040), "app bar");
    assert_eq!(uia_role(50041), "unknown");
    assert_eq!(uia_role(49999), "unknown");
}

#[test]
fn test_uia_editable_needs_a_writable_value_or_focusable_text() {
    assert!(uia_is_editable(50004, Some(true), false, false));
    assert!(!uia_is_editable(50004, Some(false), true, true), "a read-only value wins");
    assert!(uia_is_editable(50030, None, true, true));
    assert!(!uia_is_editable(50030, None, true, false));
    assert!(!uia_is_editable(50020, None, true, true), "static text");
}

#[test]
fn test_atspi_states_and_roles() {
    let states = AtspiStates::from_words(&[
        (1 << atspi_state::EDITABLE) | (1 << atspi_state::FOCUSED),
        1 << (atspi_state::READ_ONLY - 32),
    ]);
    assert!(states.contains(atspi_state::EDITABLE));
    assert!(states.contains(atspi_state::FOCUSED));
    assert!(states.contains(atspi_state::READ_ONLY));
    assert!(!states.contains(atspi_state::ACTIVE));
    let interfaces = vec!["org.a11y.atspi.Text".to_owned(), "org.a11y.atspi.EditableText".to_owned()];
    assert!(!atspi_is_editable(states, &interfaces), "read-only");
    let writable = AtspiStates::from_words(&[1 << atspi_state::EDITABLE]);
    assert!(atspi_is_editable(writable, &interfaces));
    assert!(!atspi_is_editable(writable, &interfaces[..1]), "no EditableText");
    assert!(atspi_is_secure("password text"));
    assert!(atspi_is_secure("Password Text"));
    assert!(!atspi_is_secure("text"));
}

#[test]
fn test_document_urls_become_paths() {
    assert_eq!(document_path("file:///home/me/My%20Notes.txt"), Some("/home/me/My Notes.txt".into()));
    assert_eq!(document_path("file://localhost/tmp/a.txt"), Some("/tmp/a.txt".into()));
    assert_eq!(document_path("https://example.com/a.txt"), None);
    assert_eq!(document_path("file://server/share"), None);
    assert_eq!(document_path("file:///bad%zz"), None);
}

#[test]
fn test_app_changes_report_launches_then_exits() {
    let before = [app("a", 1), app("b", 2)];
    let after = [app("b", 2), app("c", 3)];
    assert_eq!(
        app_changes(&before, &after),
        vec![AppChange::Launched(app("c", 3)), AppChange::Terminated(app("a", 1))]
    );
    assert!(app_changes(&after, &after).is_empty());
}

#[test]
fn test_windows_formats_that_hold_handles_are_not_restored() {
    for handle in [2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E, 0x200, 0x2FF, 0x300, 0x3FF] {
        assert!(!windows_format_restorable(handle), "{handle:#x}");
    }
    for synthesized in [1, 7, 16] {
        assert!(!windows_format_restorable(synthesized), "{synthesized} comes back from CF_UNICODETEXT");
    }
    for memory in [13, 8, 17, 15, 0xC000, 0xC1FF] {
        assert!(windows_format_restorable(memory), "{memory:#x}");
    }
    assert!(!windows_format_restorable(0));
}

#[test]
fn test_x11_targets_and_text() {
    for meta in ["TARGETS", "MULTIPLE", "TIMESTAMP", "SAVE_TARGETS"] {
        assert!(!x11_target_restorable(meta));
    }
    assert!(x11_target_restorable("image/png"));
    assert_eq!(x11_text_target(["STRING", "TARGETS", "UTF8_STRING"]), Some("UTF8_STRING"));
    assert_eq!(x11_text_target(["TEXT", "STRING"]), Some("STRING"));
    assert_eq!(x11_text_target(["image/png"]), None);
    assert_eq!(x11_decode_text("STRING", &[0x63, 0x61, 0x66, 0xE9]), "café");
    assert_eq!(x11_decode_text("UTF8_STRING", "café".as_bytes()), "café");
    assert_eq!(x11_encode_text("STRING", "café ✓"), vec![0x63, 0x61, 0x66, 0xE9, 0x20, b'?']);
    assert_eq!(x11_encode_text("UTF8_STRING", "✓"), "✓".as_bytes());
}

#[test]
fn test_utf16_clipboard_text_stops_at_nul() {
    let bytes = utf16_bytes("héllo 👋");
    assert_eq!(bytes.len() % 2, 0);
    assert_eq!(&bytes[bytes.len() - 2..], &[0, 0]);
    assert_eq!(text_from_utf16_bytes(&bytes), "héllo 👋");
    let mut padded = utf16_bytes("ab");
    padded.extend_from_slice(&[0x63, 0, 0, 0]);
    assert_eq!(text_from_utf16_bytes(&padded), "ab");
}

#[test]
fn test_snapshot_debug_never_shows_the_contents() {
    let snapshot = ClipboardSnapshot {
        items: vec![("13".into(), utf16_bytes("hunter2-secret")), ("UTF8_STRING".into(), b"hunter2-secret".to_vec())],
    };
    let shown = format!("{snapshot:?} {snapshot:#?}");
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(!shown.contains("104, 117"), "{shown}");
    assert!(shown.contains("UTF8_STRING"));
    assert_eq!(snapshot.total_len(), 30 + 14);
}

#[test]
fn test_uipi_blocks_higher_or_unreadable_targets() {
    assert!(!uipi_blocks(MEDIUM_INTEGRITY, Some(MEDIUM_INTEGRITY)));
    assert!(!uipi_blocks(MEDIUM_INTEGRITY, Some(0x1000)));
    assert!(uipi_blocks(MEDIUM_INTEGRITY, Some(HIGH_INTEGRITY)));
    assert!(uipi_blocks(MEDIUM_INTEGRITY, None));
    assert!(!uipi_blocks(HIGH_INTEGRITY, Some(HIGH_INTEGRITY)));
}

#[test]
fn test_keystrokes_turn_line_breaks_into_one_enter() {
    assert_eq!(
        keystrokes("a\r\nb\nc\rd\te", false),
        vec![
            Keystroke::Unit('a' as u32),
            Keystroke::Enter,
            Keystroke::Unit('b' as u32),
            Keystroke::Enter,
            Keystroke::Unit('c' as u32),
            Keystroke::Enter,
            Keystroke::Unit('d' as u32),
            Keystroke::Tab,
            Keystroke::Unit('e' as u32),
        ]
    );
    assert_eq!(keystrokes("👋", true), vec![Keystroke::Unit(0xD83D), Keystroke::Unit(0xDC4B)]);
    assert_eq!(keystrokes("👋", false), vec![Keystroke::Unit(0x1F44B)]);
}

#[test]
fn test_clipboard_is_restored_only_while_it_still_holds_perrys_text() {
    assert!(may_restore(7, 7));
    assert!(!may_restore(7, 8));
}

#[test]
fn test_own_windows_are_never_captured() {
    assert_eq!(refuse_own(std::process::id()), Err(ServiceError::Denied(OWN_WINDOW.into())));
    assert_eq!(refuse_own(std::process::id().wrapping_add(1)), Ok(()));
}

#[test]
fn test_bgra_rows_become_rgba_inside_the_pitch() {
    let source = [
        1, 2, 3, 4, 5, 6, 7, 8, 99, 99, 99, 99, //
        9, 10, 11, 12, 13, 14, 15, 16, 99, 99, 99, 99,
    ];
    let image = bgra_to_rgba(&source, 12, 2, 2, false).unwrap();
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(image.rgba, vec![3, 2, 1, 4, 7, 6, 5, 8, 11, 10, 9, 12, 15, 14, 13, 16]);
    let opaque = bgra_to_rgba(&source, 12, 1, 1, true).unwrap();
    assert_eq!(opaque.rgba, vec![3, 2, 1, 255]);
    assert_eq!(bgra_to_rgba(&source, 4, 2, 2, false), None, "pitch shorter than a row");
    assert_eq!(bgra_to_rgba(&source[..19], 12, 2, 2, false), None, "short buffer");
    assert_eq!(bgra_to_rgba(&source, 12, 0, 2, false), None);
}

proptest! {
    #[test]
    fn test_utf16_round_trips_any_text_without_nul(text in "[^\u{0}]{0,64}") {
        prop_assert_eq!(text_from_utf16_bytes(&utf16_bytes(&text)), text);
    }

    #[test]
    fn test_keystrokes_spell_the_text_back(text in "[^\r]{0,64}") {
        let rebuilt: String = keystrokes(&text, false)
            .into_iter()
            .map(|stroke| match stroke {
                Keystroke::Enter => '\n',
                Keystroke::Tab => '\t',
                Keystroke::Unit(scalar) => char::from_u32(scalar).unwrap(),
            })
            .collect();
        prop_assert_eq!(rebuilt, text);
    }
}

fn tree(node: &u32) -> Vec<u32> {
    match node {
        1 => (10..50).collect(),
        10 => (100..120).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn nearby_elements_are_the_hit_its_parent_thirty_siblings_and_ten_children_once_each() {
    use perry_platform::accessibility::neighbourhood;
    let order = neighbourhood(10u32, Some(1), false, tree);
    let mut expected = vec![10, 1];
    expected.extend((11..40).collect::<Vec<u32>>());
    expected.extend(100..110);
    assert_eq!(order, expected, "the hit is one of its parent's first 30 children and is listed once");
}

#[test]
fn an_element_whose_parent_is_the_app_lists_its_own_children_as_neighbours() {
    use perry_platform::accessibility::neighbourhood;
    let order = neighbourhood(10u32, Some(1), true, tree);
    let mut expected = vec![10, 1];
    expected.extend(100..120);
    assert_eq!(order, expected, "the app's other windows are not neighbours, and no second pass runs");
    let alone = neighbourhood(10u32, None, false, tree);
    assert_eq!(alone, std::iter::once(10).chain(100..120).collect::<Vec<u32>>());
    let leaf = neighbourhood(7u32, Some(10), false, tree);
    assert_eq!(leaf[..2], [7, 10]);
    assert_eq!(leaf.len(), 2 + 20, "a leaf under 10 gets 10's 20 children and none of its own");
}
