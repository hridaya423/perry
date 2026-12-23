mod common;

use perry_brain::model_types::ModelCapabilities;
use perry_brain::perrys::perry_store::Perry;
use perry_brain::prompt::prompt_assembler::{
    Brain, CapabilityResolver, CapabilitySnapshot, CapabilityStatus, PromptAssembler, PromptMode,
};

struct Case {
    name: &'static str,
    snapshot: CapabilitySnapshot,
    user: Option<&'static str>,
    perry: Option<Perry>,
}

fn cloud() -> Brain {
    Brain::Model {
        name: "ChatGPT".into(),
        capabilities: ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
    }
}

fn apple() -> Brain {
    Brain::Model {
        name: "Apple Intelligence".into(),
        capabilities: ModelCapabilities::LOCAL | ModelCapabilities::STREAMING,
    }
}

fn snapshot(
    brain: Brain,
    accessibility: bool,
    screen_recording: bool,
    apps: &[&str],
    mode: PromptMode,
) -> CapabilitySnapshot {
    CapabilitySnapshot::new(
        brain,
        accessibility,
        screen_recording,
        apps.iter().map(|app| (*app).to_owned()).collect(),
        mode,
    )
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "a-cloud-all-grants-chat",
            snapshot: snapshot(cloud(), true, true, &["Notion", "Gmail"], PromptMode::Chat),
            user: None,
            perry: None,
        },
        Case {
            name: "b-apple-only-chat",
            snapshot: snapshot(apple(), true, true, &[], PromptMode::Chat),
            user: None,
            perry: None,
        },
        Case {
            name: "d-cloud-no-accessibility-talk",
            snapshot: snapshot(cloud(), false, true, &[], PromptMode::Talk),
            user: None,
            perry: None,
        },
        Case {
            name: "e-cloud-no-screen-recording-do",
            snapshot: snapshot(cloud(), true, false, &[], PromptMode::DoTask),
            user: None,
            perry: None,
        },
        Case {
            name: "f-cloud-memory-chat",
            snapshot: snapshot(cloud(), true, true, &[], PromptMode::Chat),
            user: Some("Name: Hridya. Prefers short answers."),
            perry: None,
        },
        Case {
            name: "g-perry-job",
            snapshot: snapshot(cloud(), true, true, &["Gmail"], PromptMode::PerryJob),
            user: None,
            perry: Some(Perry::new("Inbox Keeper", "Archive newsletters every morning.", "t1")),
        },
        Case {
            name: "h-cloud-guide",
            snapshot: snapshot(cloud(), true, true, &[], PromptMode::Guide),
            user: None,
            perry: None,
        },
    ]
}

fn assemble(entry: &Case) -> String {
    PromptAssembler::assemble(&entry.snapshot, entry.user, entry.perry.as_ref(), None, &[], Some("~/Perry"))
}

fn tool_names() -> regex::Regex {
    regex::Regex::new(r"\b(screen|ui|files|integrations|memory|draw)\.[a-z]").unwrap()
}

#[test]
fn test_talk_mode_keeps_the_drawing_syntax_and_acts_when_asked() {
    let prompt = assemble(&cases()[2]);
    assert!(prompt.contains("⟦verb e1 \"label\"⟧"));
    assert!(prompt.contains("When the user asks you to do something"));
    assert!(!prompt.contains("never act"));
}

#[test]
fn test_perry_job_carries_its_job_and_memory() {
    let perry = Perry::new("Inbox Keeper", "keep my inbox clean", "t1");
    let snapshot = snapshot(cloud(), true, true, &[], PromptMode::PerryJob);
    let prompt = PromptAssembler::assemble(
        &snapshot,
        None,
        Some(&perry),
        Some("archive newsletters"),
        &["In Mail, the archive button is top-left.".to_owned()],
        Some("  "),
    );
    assert!(prompt.contains("Inbox Keeper"));
    assert!(prompt.contains("keep my inbox clean"));
    assert!(prompt.contains("archive newsletters"));
    assert!(prompt.contains("archive button"));
    assert!(!prompt.contains("workspace folder (file paths"));
}

#[test]
fn test_no_tools_brain_is_never_told_to_use_tools() {
    let prompt = assemble(&cases()[1]);
    assert!(!prompt.contains("screen.observe"));
    assert!(!prompt.contains("Observe before you act"));
    assert!(!prompt.to_lowercase().contains("files."));
}

#[test]
fn test_identity_stays_short() {
    assert!(PromptAssembler::identity().split_whitespace().count() <= 250);
}

#[test]
fn test_every_blocked_capability_has_a_fix() {
    for entry in cases() {
        for capability in CapabilityResolver::resolve(&entry.snapshot) {
            if let CapabilityStatus::Blocked { reason, fix } = capability.status {
                assert!(!reason.is_empty(), "{}", entry.name);
                assert!(!fix.is_empty(), "{}", entry.name);
            }
        }
    }
    for capability in CapabilityResolver::resolve(&snapshot(Brain::None, false, false, &[], PromptMode::Chat)) {
        assert_ne!(capability.status, CapabilityStatus::Available);
    }
}

#[test]
fn test_cannot_always_carries_its_fix() {
    for entry in cases() {
        for line in assemble(&entry).split('\n').filter(|line| !line.is_empty()) {
            let lower = line.to_lowercase();
            if lower.contains("cannot") || lower.contains("can't") {
                assert!(line.contains("Fix:") || line.contains("Settings"), "{}: {line}", entry.name);
            }
        }
    }
}

#[test]
fn test_capability_block_names_no_tools() {
    for entry in cases() {
        assert!(!tool_names().is_match(&PromptAssembler::capability_block(&entry.snapshot)), "{}", entry.name);
    }
}

#[test]
fn test_assembly_is_deterministic_and_sorted() {
    for entry in cases() {
        assert_eq!(assemble(&entry), assemble(&entry), "{}", entry.name);
    }
    assert!(assemble(&cases()[0]).contains("Gmail, Notion"));
}

#[test]
fn test_on_device_prompt_fits_its_budget() {
    assert!(assemble(&cases()[1]).len() / 4 < 700);
}

#[test]
fn test_capability_questions_are_recognised_and_others_are_not() {
    let questions = [
        "what can you do",
        "What can you do?",
        "what can you help me with",
        "What can you help with?",
        "how can you help",
        "How can you help me?",
        "what do you do",
        "what are you able to do",
        "what are your capabilities",
        "what can I ask you",
        "Perry, what can you do?",
        "hey perry what can you do",
        "what can you do right now",
        "what can you do here",
        "what can you do for me",
        "what are you capable of",
        "what are you good at",
        "what can Perry do",
        "help",
        "Help!",
    ];
    let others = [
        "",
        "help me write a poem",
        "help me rename these files",
        "what can you do with this spreadsheet",
        "what can you see on my screen",
        "how do I export a PDF",
        "show me how to share",
        "do this for me: tidy Downloads",
        "what is this button",
        "can you help me write an email",
        "what does this error mean",
        "what can I do about this error",
        "who made you",
        "stop",
        "what time is it",
        "summarise this page",
        "helpful tips for Keynote",
        "what did you do",
        "what can you do to fix this",
        "explain this chart",
    ];
    for text in questions {
        assert!(PromptAssembler::is_capability_question(text), "{text}");
    }
    for text in others {
        assert!(!PromptAssembler::is_capability_question(text), "{text}");
    }
}

#[test]
fn test_capability_answer_follows_the_snapshot() {
    let cases = cases();
    let all = PromptAssembler::answer_for_capability_question(&cases[0].snapshot);
    assert!(all.contains("see your screen"));
    assert!(all.contains("Ask me to do something"));
    assert!(all.contains("Gmail, Notion"));
    assert!(!all.contains("Settings"));

    let apple = PromptAssembler::answer_for_capability_question(&cases[1].snapshot);
    assert!(apple.contains(&format!("privately on your {} with Apple Intelligence", perry_core::machine::COMPUTER)));
    assert!(!apple.contains("I can see your screen"));
    assert!(apple.contains("read the window"));
    assert!(apple.contains("Settings > Brain"));

    let no_screen = PromptAssembler::answer_for_capability_question(&cases[2].snapshot);
    assert!(no_screen.contains("Accessibility"));
    assert!(!no_screen.contains("Ask me to do something"));

    let none =
        PromptAssembler::answer_for_capability_question(&snapshot(Brain::None, true, true, &[], PromptMode::Chat));
    assert_eq!(none, PromptAssembler::NO_BRAIN_ANSWER);
    assert!(none.contains("Settings"));

    let tools = regex::Regex::new(r"\b(screen|ui|files|integrations)\.[a-z]").unwrap();
    for entry in &cases {
        let answer = PromptAssembler::answer_for_capability_question(&entry.snapshot);
        assert!(answer.split('.').filter(|part| !part.is_empty()).count() <= 5, "{}", entry.name);
        assert!(!tools.is_match(&answer), "{}", entry.name);
    }
}

#[test]
fn test_goldens() {
    for entry in cases() {
        let expected = common::on_this_computer(&common::fixture_text(&format!("PromptGoldens/{}.txt", entry.name)));
        assert_eq!(assemble(&entry), expected, "{} changed. Review it against the Swift golden.", entry.name);
    }
}
