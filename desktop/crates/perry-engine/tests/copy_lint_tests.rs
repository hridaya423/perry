use std::path::{Path, PathBuf};

const SCOPE: [&str; 20] = [
    "onboarding",
    "notch",
    "home/mod.rs",
    "home/controller.rs",
    "home/model.rs",
    "home/hover_intent.rs",
    "permissions",
    "shortcuts",
    "settings",
    "brain",
    "talk",
    "session",
    "routines",
    "background",
    "guide",
    "app/menu.rs",
    "voice/controller.rs",
    "voice/dictation.rs",
    "agent/coordinator.rs",
    "tasks/foreground.rs",
];

const RETIRED: [&str; 14] = [
    "Trust tier",
    "Read-back",
    "Cua",
    "agent runner",
    "Perrys",
    "Settings ›",
    "Settings →",
    "Watch & Learn",
    "Don’t allow",
    "Awaiting approval",
    "Approval needed",
    "Check needed",
    "Looks right",
    "Settings > Models",
];

fn literals(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut text = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => text.extend(chars.next()),
                _ => text.push(c),
            }
        }
        found.push(text);
    }
    found
}

fn has_straight_apostrophe(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(3).any(|w| w[0].is_ascii_alphabetic() && w[1] == '\'' && w[2].is_ascii_alphabetic())
}

fn has_stiff_negation(text: &str) -> bool {
    let words: Vec<String> =
        text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
    words.iter().any(|word| word == "cannot")
        || words.windows(2).any(|pair| matches!((pair[0].as_str(), pair[1].as_str()), ("could" | "will", "not")))
}

fn hits(name: &str, source: &str) -> Vec<String> {
    let mut hits = Vec::new();
    let mut in_notes = false;
    for (index, line) in source.lines().enumerate() {
        if line.contains("#[cfg(test)]") {
            break;
        }
        if line.contains("const DIVERGENCES") {
            in_notes = true;
        }
        if in_notes {
            in_notes = !line.trim_start().starts_with("];");
            continue;
        }
        if line.trim_start().starts_with("//") {
            continue;
        }
        for text in literals(line) {
            let mut add = |reason: &str| hits.push(format!("{name}:{} {reason}: {text}", index + 1));
            if let Some(term) = RETIRED.iter().find(|term| text.contains(*term)) {
                add(&format!("retired term {term}"));
            }
            if has_straight_apostrophe(&text) {
                add("straight apostrophe");
            }
            if has_stiff_negation(&text) {
                add("stiff negation");
            }
            if text == "Allow" {
                add("Allow as a button title");
            }
        }
    }
    hits
}

fn rust_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_owned()];
    }
    let mut files = Vec::new();
    for entry in std::fs::read_dir(path).unwrap() {
        files.extend(rust_files(&entry.unwrap().path()));
    }
    files.retain(|file| file.extension().is_some_and(|extension| extension == "rs"));
    files
}

#[test]
fn test_interface_copy_follows_the_glossary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    for scope in SCOPE {
        let path = root.join(scope);
        assert!(path.exists(), "{scope} moved; update the copy lint's scope");
        for file in rust_files(&path) {
            let name = file.strip_prefix(&root).unwrap().display().to_string();
            found.extend(hits(&name, &std::fs::read_to_string(&file).unwrap()));
        }
    }
    assert!(found.is_empty(), "\n{}", found.join("\n"));
}

#[test]
fn test_the_copy_lint_catches_each_rule() {
    let source = r#"
        set_status("Perry couldn't find it.");
        set_status("The file could not be read.");
        set_status("Approval needed");
        button("Allow");
        // set_status("ignored comment could not");
        pub const DIVERGENCES: &[(&str, &str)] = &[
            ("x", "Swift's notes cannot count."),
        ];
        set_status("I couldn’t find it.");
        set_status("It cannot open.");
    "#;
    let found = hits("sample.rs", source);
    let reasons: Vec<&str> = found.iter().map(|hit| hit.split(": ").next().unwrap()).collect();
    assert_eq!(
        reasons,
        [
            "sample.rs:2 straight apostrophe",
            "sample.rs:3 stiff negation",
            "sample.rs:4 retired term Approval needed",
            "sample.rs:5 Allow as a button title",
            "sample.rs:11 stiff negation",
        ]
    );
}
