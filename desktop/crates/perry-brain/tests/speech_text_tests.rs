use perry_brain::talk::speech_text::prepare;

#[test]
fn test_markdown_becomes_plain_sentences() {
    let text = "## Next steps\n- Review the **outline**\n- Share `notes.md`\n\n```swift\nlet x = 1\n```";
    assert_eq!(prepare(text, false), "Next steps. Review the outline. Share notes.md.");
}

#[test]
fn test_links_and_paths_are_shortened() {
    assert_eq!(
        prepare("See [the docs](https://example.com/a) or https://www.github.com/perry.", false),
        "See the docs or github dot com"
    );
    assert_eq!(prepare("Saved to /Users/hridya/Documents/Q3 report/plan.pdf now.", false), "Saved to plan.pdf now.");
}

#[test]
fn test_shortcut_glyphs_and_symbols() {
    let command = if cfg!(target_os = "macos") {
        "Command"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "Super"
    };
    assert_eq!(
        prepare("Press ⌘⇧4 to capture & share.", false),
        format!("Press {command} Shift 4 to capture and share.")
    );
    assert_eq!(prepare("It costs $5k, up 12%.", false), "It costs 5 thousand dollars, up 12 percent.");
    assert_eq!(prepare("Pages 3–5, e.g. the intro.", false), "Pages 3 to 5, for example the intro.");
}

#[test]
fn test_dates_survive_without_spelling_numbers() {
    assert_eq!(prepare("Due 2026-10-26.", false), "Due 2026-10-26.");
}

#[test]
fn test_spell_numbers_for_engines_without_normalization() {
    assert_eq!(
        prepare("I found 1,250 files in 2026.", true),
        "I found one thousand two hundred fifty files in twenty twenty-six."
    );
    assert_eq!(prepare("Back in 1905.", true), "Back in nineteen oh five.");
}

#[test]
fn test_plain_sentence_passes_through() {
    assert_eq!(prepare("You're all set, Hridya.", false), "You're all set, Hridya.");
}

#[test]
fn test_pc_shortcuts_are_said_as_key_names() {
    if cfg!(target_os = "macos") {
        return;
    }
    assert_eq!(
        prepare("I didn’t catch that. Hold Ctrl+Alt and try again.", false),
        "I didn’t catch that. Hold Control Alt and try again."
    );
    assert_eq!(prepare("Circle a window with Alt+Win and drag.", false), "Circle a window with Alt Windows and drag.");
    assert_eq!(prepare("Press Ctrl+Shift+Enter, or tap Ctrl.", false), "Press Control Shift Enter, or tap Control.");
    assert_eq!(
        prepare("Press ⌥⌘P.", false),
        format!("Press Alt {} P.", if cfg!(windows) { "Windows" } else { "Super" })
    );
    assert_eq!(prepare("Win the Alt-rock vote with Salt+pepper.", false), "Win the Alt-rock vote with Salt+pepper.");
}
