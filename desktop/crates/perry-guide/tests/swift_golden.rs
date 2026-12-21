use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use perry_core::Date;
use perry_core::action_policy::ActionId;
use perry_core::task_id::TaskId;
use perry_core::trust_guard::TrustTier;
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Point, Role};
use perry_guide::click_advance_matcher::{ClickAdvanceMatcher, ClickOutcome};
use perry_guide::codable::{Decode, decode_data, parse};
use perry_guide::guide_plan::{
    AXGuidePlanner, GuideContext, GuideDecision, GuideObservation, GuidePlanner, GuidePlannerError, GuideProgress,
    GuideStep, Postcondition, Target,
};
use perry_guide::guide_support::{GuideIntentParser, Intent};
use perry_guide::intent_card::IntentCard;
use perry_guide::learned_routine::{
    LearnedRoutine, RecordedDemonstration, RecordedEvent, RoutineAction, RoutineDocument, RoutineError, RoutineFields,
    RoutineInference, RoutineParameters, RoutineProvenance, RoutineStep, RoutineSynthesis, RoutineTarget, RoutineText,
};
use perry_guide::memory_store::{Category, MemoryConfiguration, MemoryRecord, MemoryStore};
use perry_guide::routine_replay::{RoutineReplay, RoutineReplayError};
use perry_guide::runtime_ladder::RuntimeGuidePlanner;
use perry_guide::task_coordinator::TaskCoordinatorError;
use perry_guide::task_error::TaskDecodeError;
use perry_guide::task_record::{TaskCheckpoint, TaskLifecycleState, TaskRecord};
use perry_guide::task_store::{PersistedTaskStore, TaskStoreError};
use perry_guide::wake_word_gate::WakeWordGate;
use perry_guide::workspace_journal::WorkspaceExecutionJournalError;
use perry_guide::workspace_undo::{WorkspaceUndoEngine, WorkspaceUndoError};
use perry_platform::defaults::MemoryDefaults;
use perry_platform::identity::{AnchoredFileSystem, SystemAnchoredFileSystem};
use perry_runtimes::ExecutablePlanError;
use perry_runtimes::RuntimeError;
use perry_runtimes::execution_plan::Operation;
use perry_runtimes::swift_text::debug_string;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt};
use serde_json::{Map, Value, json};
use uuid::Uuid;

const DIVERGENCES: &[(&str, &str)] = &[
    (
        "routine-synthesis.json \"not json\"",
        "Swift reports Foundation's NSCocoaErrorDomain 3840 text; Rust returns RoutineError::MalformedJson. Both reject.",
    ),
    (
        "undo.json identities",
        "The fixture's device and inode come from macOS lstat; the Rust replay recreates the files and uses \
         SystemAnchoredFileSystem identities (Windows volume serial and file index), then compares everything else.",
    ),
    (
        "tasks/*.json grant times",
        "Swift and Rust both mark a grant as needing reapproval once the wall clock leaves issuedAt..expiresAt, so a \
         fixture replayed later decodes as staleLegacyApproval. The tests move every grant's issuedAt and expiresAt to \
         now and now + 300 s in the Swift text before decoding; nothing else in the bytes changes.",
    ),
    (
        "tasks/*.json paths and ids",
        "Task snapshots hold the generator's temp paths, revisions and grant ids; Rust compares them after decoding, \
         never by regenerating them.",
    ),
    (
        "WorkspaceUndo receipt components on Windows",
        "WorkspaceUndo.swift:179-185 accepts `\\` and `:` in a receipt path component. Windows reads `\\` as a separator \
         and `:` as a drive or stream, so `a\\..\\..\\x` would leave the workspace; Rust refuses both there as not \
         undoable. Pinned by workspace_undo_tests::windows_path_syntax_in_a_receipt_is_not_undoable.",
    ),
    (
        "app identifiers on Windows and Linux",
        "Swift keys skills and the protected list by macOS bundle ID. Rust maps each Windows executable name (ASCII case \
         ignored, path reduced to its file name) and Linux desktop ID, WM_CLASS, Wayland app_id or AT-SPI name to the \
         macOS entry (app_identity::SKILL_APPS, perry_core::protected_apps), adds Windows and Linux credential surfaces \
         Swift has no counterpart for, and matches window-title phrases (Credential Manager on Windows; GNOME's polkit and \
         keyring prompts on Linux). Pinned by perry-core protected_apps_tests, perry-guide protected_apps_tests and \
         app_skill_library_tests::this_systems_app_names_find_their_bundled_skill.",
    ),
    (
        "routine app match on Windows",
        "RoutineReplay compares the routine's app IDs with the window's exactly, as Swift does. On Windows these are \
         executable names, which Windows spells with stable case, so this matches Swift; a caller that reports another \
         spelling fails closed with wrongApplication.",
    ),
    (
        "typed workspace binding",
        "WorkspaceFileRuntime.swift:287 compares the standardized plan path with a base URL that resolvingSymlinksInPath \
         stripped of /private. Rust compares the plan path with the canonical base, so a plan built from a path that \
         runs through a link (a macOS temp dir, a Windows subst drive or 8.3 short name) fails closed with \
         \"typed workspace does not match runtime binding\"; callers must build plans from the resolved workspace path.",
    ),
    (
        "ResumableTaskRunner.init activityLog",
        "Swift's initializer takes an activityLog it never uses; ResumableTaskRunner::new leaves it out. No behavior \
         changes.",
    ),
    (
        "RoutineReplayError.invalidPlan",
        "Swift rethrows ExecutablePlanError from RoutineReplay.plan unchanged; Rust wraps it in \
         RoutineReplayError::InvalidPlan with the same message text.",
    ),
    (
        "undo receipt inode on Linux",
        "Swift records lstat's st_ino. Rust's Linux identity mixes st_ino with the birth time and the kernel file handle \
         (ext4 reuses inode numbers at once), so a receipt's inode can be checked only through SystemAnchoredFileSystem, \
         never against stat(1).",
    ),
    (
        "undo receipt inode on Windows",
        "Rust's Windows identity folds FILE_ID_INFO's 128-bit file ID to 64 bits by XOR. On NTFS the high half is zero, \
         so this is the NTFS file index; on ReFS two IDs could fold to one value, so a receipt check there is \
         weaker than on NTFS.",
    ),
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/swift-golden")
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn fixture(name: &str) -> Value {
    serde_json::from_slice(&fixture_bytes(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture_bytes(name)).unwrap()
}

fn normalized(value: &Value) -> Value {
    match value {
        Value::Number(number) => json!(number.as_f64().unwrap()),
        Value::Array(items) => Value::Array(items.iter().map(normalized).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), normalized(v))).collect()),
        other => other.clone(),
    }
}

#[track_caller]
fn assert_same(actual: &Value, expected: &Value, context: &str) {
    assert_eq!(normalized(actual), normalized(expected), "{context}");
}

fn uuid(n: u64) -> Uuid {
    Uuid::parse_str(&format!("00000000-0000-4000-8000-{n:012}")).unwrap()
}

fn str_of(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("expected a string, got {value}"))
}

fn optional_str(value: &Value) -> Option<&str> {
    value.as_str()
}

#[test]
fn divergences_are_documented() {
    assert!(DIVERGENCES.iter().all(|(what, why)| !what.is_empty() && !why.is_empty()));
}

fn golden_frame() -> AXElementFrame {
    AXElementFrame::new(10.0, 20.5, 90.0, 30.0)
}

fn golden_snapshot() -> AXSnapshot {
    let elements = vec![
        AXElement::new("s1:1", Role::Button, Some("Open"), golden_frame(), true),
        AXElement::new("f1", Role::TextField, Some("Name"), AXElementFrame::new(0.1, 1e-05, 1e16, 24.0), true)
            .with_value(Some("alice \"q\" é"), AXSensitivity::Ordinary)
            .with_raw_role(Some("AXTextField"), Some("AXSearchField")),
        AXElement::new("p1", Role::TextField, None, golden_frame(), true)
            .with_value(Some("secret"), AXSensitivity::Secure),
        AXElement::new("t1", Role::StaticText, Some("Title e\u{301}/x"), golden_frame(), false),
    ];
    AXSnapshot::captured("com.apple.finder", "Desktop \"q\"", elements, Date::from_reference(784_000_000.125))
}

#[test]
fn ax_snapshot_matches_swift_both_ways() {
    let expected = fixture("ax-snapshot.json");
    let snapshot = golden_snapshot();
    assert_same(&snapshot.to_json(), &expected, "ax-snapshot.json");
    let decoded: AXSnapshot = decode_data(&fixture_bytes("ax-snapshot.json")).unwrap();
    assert_eq!(decoded, snapshot);
}

fn decode_cases<T: Decode>(name: &str, encode: impl Fn(&T) -> Value) {
    for case in fixture(name).as_array().unwrap() {
        let input = str_of(&case["input"]);
        match (decode_data::<T>(input.as_bytes()), case.get("output")) {
            (Ok(value), Some(output)) => assert_same(&encode(&value), output, input),
            (Err(_), None) => assert_eq!(str_of(&case["error"]), "decoding", "{input}"),
            (Ok(value), None) => panic!("{name}: Rust decoded what Swift rejects: {input} -> {}", encode(&value)),
            (Err(error), Some(_)) => panic!("{name}: Rust rejects what Swift decodes: {input}: {error}"),
        }
    }
}

#[test]
fn ax_element_decoding_matches_swift() {
    decode_cases::<AXElement>("ax-element-decode.json", AXElement::to_json);
}

fn golden_steps() -> Vec<GuideStep> {
    vec![
        GuideStep::new("Click Open", Target::ax("s1:1")).with_id(uuid(1)),
        GuideStep::new("Point", Target::ScreenPoint(Point::new(12.5, 0.1)))
            .with_wait(false)
            .with_postcondition(Postcondition::exists("a"))
            .with_id(uuid(2)),
        GuideStep::new("Say", Target::VerbalOnly)
            .with_postcondition(Postcondition::absent("b"))
            .with_opens_window(true)
            .with_id(uuid(3)),
        GuideStep::new("Label", Target::ax("c"))
            .with_postcondition(Postcondition::label_equals("c", "Saved \"x\""))
            .with_id(uuid(4)),
        GuideStep::new("Title é", Target::ax("d"))
            .with_postcondition(Postcondition::WindowTitleEquals("Preferences".into()))
            .with_id(uuid(5)),
    ]
}

#[test]
fn guide_steps_match_swift_both_ways() {
    let steps = golden_steps();
    let encoded = Value::Array(steps.iter().map(GuideStep::to_json).collect());
    assert_same(&encoded, &fixture("guide-steps.json"), "guide-steps.json");
    let decoded: Vec<GuideStep> = decode_data(&fixture_bytes("guide-steps.json")).unwrap();
    assert_eq!(decoded, steps);
}

#[test]
fn guide_step_decoding_matches_swift() {
    decode_cases::<GuideStep>("guide-step-decode.json", GuideStep::to_json);
}

#[test]
fn intent_cards_match_swift() {
    let expected = fixture("intent-cards.json");
    for (index, tier) in
        [TrustTier::Green, TrustTier::Yellow, TrustTier::Orange, TrustTier::Red].into_iter().enumerate()
    {
        let mut card = IntentCard::new("About to move 34 files to Trash.", tier, "Finder · Desktop");
        card.id = uuid(10);
        card.detail = (tier == TrustTier::Red).then(|| "Detail".into());
        card.required_phrase = (tier == TrustTier::Red).then(|| "move 34 files".into());
        card.reversible = (tier == TrustTier::Orange).then_some(true);
        card.created_at = Date::from_reference(700_000_000.5);
        let entry = &expected[index];
        let swift: Value = serde_json::from_str(str_of(&entry["encoded"])).unwrap();
        assert_same(&card.to_json(), &swift, "intent card encoding");
        let decoded: IntentCard = decode_data(str_of(&entry["encoded"]).as_bytes()).unwrap();
        assert_eq!(decoded, card);
        assert_eq!(card.spoken_line(), str_of(&entry["spokenLine"]));
        assert_eq!(card.red_phrase(), str_of(&entry["redPhrase"]));
    }
}

fn intent_json(intent: Intent) -> Value {
    match intent {
        Intent::Guide { goal } => json!({"kind": "guide", "goal": goal}),
        Intent::ShowEverything { goal } => json!({"kind": "showEverything", "goal": goal}),
        Intent::DoTask { goal } => json!({"kind": "doTask", "goal": goal}),
        Intent::Dismiss => json!({"kind": "dismiss"}),
        Intent::NotAGuideRequest => json!({"kind": "notAGuideRequest"}),
    }
}

#[test]
fn intent_parser_matches_swift() {
    for case in fixture("intent-parser.json").as_array().unwrap() {
        let input = str_of(&case["input"]);
        assert_eq!(intent_json(GuideIntentParser::parse(input)), case["output"], "{input:?}");
    }
}

#[test]
fn wake_word_gate_matches_swift() {
    let enabled = WakeWordGate::enabled(true);
    let custom = WakeWordGate::new(true, "OK, Perry!");
    for case in fixture("wake-word.json").as_array().unwrap() {
        let input = str_of(&case["input"]);
        assert_eq!(WakeWordGate::normalized(input), str_of(&case["normalized"]), "{input:?}");
        assert_eq!(enabled.match_in_transcript(input).as_deref(), optional_str(&case["match"]), "{input:?}");
        assert_eq!(custom.match_in_transcript(input).as_deref(), optional_str(&case["customMatch"]), "{input:?}");
    }
}

fn button(id: &str, label: Option<&str>, role: Role, actionable: bool) -> AXElement {
    AXElement::new(id, role, label, AXElementFrame::new(10.0, 20.0, 90.0, 30.0), actionable)
}

fn decision_json(decision: &GuideDecision) -> Value {
    match decision {
        GuideDecision::Step(step) => {
            let target = match &step.target {
                Target::AxElement { stable_id } => json!(stable_id),
                _ => json!("verbal"),
            };
            json!({"kind": "step", "instruction": step.instruction, "target": target, "wait": step.wait_for_user_action})
        }
        GuideDecision::Complete { .. } => json!({"kind": "complete"}),
        GuideDecision::Blocked { reason } => json!({"kind": "blocked", "reason": reason}),
        GuideDecision::NeedsInput { prompt, choices } => {
            json!({"kind": "needsInput", "prompt": prompt, "choices": choices})
        }
    }
}

#[tokio::test]
async fn fallback_planner_matches_swift() {
    let b = |id: &str, label: &str| button(id, Some(label), Role::Button, true);
    let snapshots = [
        vec![b("b1", "Share"), b("b2", "Tags"), b("b3", "Preview")],
        vec![b("b1", "Share")],
        vec![b("b1", "Tags"), b("b2", "Tag Editor"), b("b3", "tags")],
        vec![
            button("m", Some("File"), Role::Menu, true),
            button("i", Some("Export…"), Role::MenuItem, true),
            button("t", Some("Export as PDF"), Role::Button, true),
        ],
        vec![
            button("x", None, Role::Button, true),
            button("y", Some("Text Field Label"), Role::TextField, true),
            button("z", Some("label"), Role::StaticText, false),
        ],
        Vec::new(),
    ];
    let expected = fixture("ax-guide-planner.json");
    let mut cases = expected.as_array().unwrap().iter();
    let planner = AXGuidePlanner;
    for (index, elements) in snapshots.into_iter().enumerate() {
        let observation = GuideObservation::new(AXSnapshot::new("x", format!("W {index}"), elements));
        for _ in 0..14 {
            let case = cases.next().unwrap();
            assert_eq!(case["snapshot"].as_u64(), Some(index as u64));
            let goal = str_of(&case["goal"]);
            let words: Vec<String> = AXGuidePlanner::goal_words(goal).into_iter().collect();
            assert_eq!(json!(words), case["goalWords"], "{goal}");
            let fresh =
                planner.next_step(goal, &observation, &GuideProgress::default(), &GuideContext::empty()).await.unwrap();
            assert_eq!(decision_json(&fresh), case["fresh"], "fresh {index} {goal}");
            let mut progress = GuideProgress::default();
            progress.record_presented();
            progress.record_completed(&GuideStep::new("x", Target::ax("b1")));
            let later = planner.next_step(goal, &observation, &progress, &GuideContext::empty()).await.unwrap();
            assert_eq!(decision_json(&later), case["later"], "later {index} {goal}");
            let path = planner.visible_path(goal, &observation, &GuideContext::empty()).await.unwrap();
            let path: Vec<Value> = path
                .iter()
                .map(|step| match &step.target {
                    Target::AxElement { stable_id } => json!([step.instruction, stable_id]),
                    _ => json!([step.instruction]),
                })
                .collect();
            assert_eq!(Value::Array(path), case["path"], "path {index} {goal}");
        }
    }
    assert!(cases.next().is_none());
}

#[test]
fn click_matcher_matches_swift() {
    let elements = [
        AXElement::new("big", Role::Button, Some("Big"), AXElementFrame::new(100.0, 100.0, 200.0, 100.0), true),
        AXElement::new("tiny", Role::Button, Some("Tiny"), AXElementFrame::new(10.0, 10.0, 4.0, 4.0), true),
        AXElement::new("inner", Role::Button, Some("Inner"), AXElementFrame::new(150.0, 120.0, 20.0, 20.0), true),
        AXElement::new("inert", Role::StaticText, Some("Inert"), AXElementFrame::new(150.0, 120.0, 10.0, 10.0), false),
    ];
    let cases = fixture("click-matcher.json");
    assert_eq!(cases.as_array().unwrap().len(), 195);
    for case in cases.as_array().unwrap() {
        let target = str_of(&case["target"]);
        let point = Point::new(case["x"].as_f64().unwrap(), case["y"].as_f64().unwrap());
        let matcher = ClickAdvanceMatcher::new(case["tolerance"].as_f64().unwrap());
        let outcome = matcher.outcome(point, Some(&Target::ax(target)), &elements);
        let hit = outcome == ClickOutcome::Hit { stable_id: target.into() };
        assert_eq!(json!(hit), case["hit"], "{case}");
        let under = matcher.element_under(point, &elements, Some(target)).map(|e| e.stable_id.as_str());
        assert_eq!(under, optional_str(&case["under"]), "{case}");
    }
}

fn planner_observation() -> GuideObservation {
    GuideObservation::new(AXSnapshot::new(
        "com.apple.finder",
        "Desktop",
        vec![
            AXElement::new("b1", Role::Button, Some("Tags"), AXElementFrame::new(0.0, 0.0, 80.0, 24.0), true),
            AXElement::new("s1", Role::Button, Some("Share"), AXElementFrame::new(0.0, 0.0, 80.0, 24.0), true),
        ],
    ))
    .with_window_bounds(AXElementFrame::new(0.0, 0.0, 800.0, 600.0))
}

fn planner_error_name(error: &GuidePlannerError) -> String {
    match error {
        GuidePlannerError::InvalidTarget(detail) => format!("invalidTarget:{detail}"),
        GuidePlannerError::ProtectedWindow => "protectedWindow".into(),
        GuidePlannerError::MalformedResponse(reason) => format!("malformedResponse:{reason}"),
        GuidePlannerError::Blocked(reason) => format!("blocked:{reason}"),
        GuidePlannerError::ExplanationEnded => "explanationEnded".into(),
        GuidePlannerError::NeedsInput { prompt, choices } => {
            let choices: Vec<String> = choices.iter().map(|c| debug_string(c)).collect();
            format!("needsInput:{prompt}:[{}]", choices.join(", "))
        }
    }
}

fn step_json(step: &GuideStep) -> Value {
    let mut fields = step.to_json();
    fields.as_object_mut().unwrap().remove("id");
    fields
}

fn next_json(decision: &GuideDecision) -> Value {
    match decision {
        GuideDecision::Step(step) => json!({"step": step_json(step)}),
        GuideDecision::Complete { .. } => json!({"complete": "explanationOnly"}),
        GuideDecision::Blocked { reason } => json!({"blocked": reason}),
        GuideDecision::NeedsInput { prompt, choices } => json!({"needsInput": {"prompt": prompt, "choices": choices}}),
    }
}

#[test]
fn planner_parsing_matches_swift() {
    let observation = planner_observation();
    let cases = fixture("planner-parse.json");
    let cases = cases.as_array().unwrap();
    let (ordinary, special) = cases.split_at(cases.len() - 2);
    for case in ordinary {
        let input = str_of(&case["input"]);
        if case.get("nextError").is_some() || case.get("next").is_some() {
            match RuntimeGuidePlanner::parse_next_step(input, &observation) {
                Ok(decision) => assert_same(&next_json(&decision), &case["next"], input),
                Err(error) => assert_eq!(json!(planner_error_name(&error)), case["nextError"], "{input}"),
            }
        }
        match RuntimeGuidePlanner::parse_path(input, &observation) {
            Ok(path) => assert_same(&Value::Array(path.iter().map(step_json).collect()), &case["path"], input),
            Err(error) => assert_eq!(json!(planner_error_name(&error)), case["pathError"], "{input}"),
        }
        if let Some(strict) = case.get("strict") {
            match RuntimeGuidePlanner::strict_json_object(input) {
                Ok(_) => assert_eq!(strict, &json!(true), "{input}"),
                Err(error) => assert_eq!(json!(planner_error_name(&error)), *strict, "{input}"),
            }
        }
    }
    let over = " ".repeat(65_537) + r#"{"done":true}"#;
    let at = " ".repeat(65_536 - 13) + r#"{"done":true}"#;
    for (case, text) in special.iter().zip([over, at]) {
        let result = if RuntimeGuidePlanner::strict_json_object(&text).is_ok() { "ok" } else { "malformed" };
        assert_eq!(json!(result), case["strict"], "{}", case["input"]);
    }
}

#[tokio::test]
async fn planner_prompts_match_swift() {
    let mut many: Vec<AXElement> = (0..60)
        .map(|n| {
            let label = (n % 5 != 0).then(|| format!("Control {n}"));
            AXElement::new(
                format!("c{n}"),
                if n % 7 == 0 { Role::Menu } else { Role::Button },
                label.as_deref(),
                AXElementFrame::new(0.0, 0.0, 10.0, 10.0),
                n % 11 != 3,
            )
        })
        .collect();
    many.insert(30, AXElement::new("mi1", Role::MenuItem, Some("Show Path Bar"), golden_frame(), true));
    let observations = [
        ("finder", planner_observation()),
        (
            "menu",
            GuideObservation::new(AXSnapshot::new("com.apple.Notes", "Notes \"x\"", many))
                .with_screenshot(vec![1, 2, 3], "image/png"),
        ),
        ("empty", GuideObservation::new(AXSnapshot::new("com.example.none", "", Vec::new()))),
    ];
    let mut progress = GuideProgress::default();
    progress.record_completed(&GuideStep::new("Clicked Tags", Target::ax("b1")));
    progress.record_user_confirmed(&GuideStep::new("Opened the menu", Target::VerbalOnly));
    progress.record_completed(&GuideStep::new("Clicked Share", Target::VerbalOnly));
    let contexts = [
        ("empty", GuideContext::empty()),
        (
            "full",
            GuideContext {
                spatial_region_description: Some("the toolbar area".into()),
                memory_context: Some("- [preference] Prefers archive folders\n- two".into()),
                goal_postcondition: Some(Postcondition::exists("b1")),
                input_answer: Some("Work".into()),
            },
        ),
    ];
    let expected = fixture("planner-prompts.json");
    let mut cases = expected.as_array().unwrap().iter();
    for (observation_name, observation) in &observations {
        for (context_name, context) in &contexts {
            for use_progress in [false, true] {
                let captured = Arc::new(Mutex::new(Vec::<String>::new()));
                let sink = captured.clone();
                let planner = RuntimeGuidePlanner::with_complete(Arc::new(move |prompt, screenshot| {
                    let shot = screenshot.map(|(data, mime)| format!("{} {mime}", data.len())).unwrap_or("none".into());
                    sink.lock().unwrap().push(format!("{prompt}\n<<screenshot:{shot}>>"));
                    Box::pin(async {
                        Ok(r#"{"step":{"instruction":"x","target":"b1","post":{"label":"b1","equals":"="}}} trailing"#
                            .into())
                    })
                }));
                let used = if use_progress { progress.clone() } else { GuideProgress::default() };
                let _ = planner.next_step("tag the file \"now\"", observation, &used, context).await;
                if !use_progress {
                    let _ = planner.visible_path("tag the file", observation, context).await;
                }
                let case = cases.next().unwrap();
                assert_eq!(str_of(&case["observation"]), *observation_name);
                assert_eq!(str_of(&case["context"]), *context_name);
                assert_eq!(case["progress"], json!(use_progress));
                let prompts = captured.lock().unwrap().clone();
                let swift: Vec<&str> = case["prompts"].as_array().unwrap().iter().map(str_of).collect();
                assert_eq!(prompts.len(), swift.len(), "{observation_name} {context_name} {use_progress}");
                for (rust, swift) in prompts.iter().zip(swift) {
                    assert_eq!(rust, swift, "{observation_name} {context_name} {use_progress}");
                }
            }
        }
    }
    assert!(cases.next().is_none());
}

#[test]
fn bundled_skills_match_swift() {
    let library = AppSkillLibrary::new(None, Arc::new(MemoryDefaults::default()));
    let skills: Vec<Value> = library
        .all_skills()
        .into_iter()
        .map(|s| json!({"bundleID": s.bundle_id, "displayName": s.display_name, "source": s.source.raw_value(), "body": s.body}))
        .collect();
    assert_eq!(Value::Array(skills), fixture("skills.json"));
}

fn store_error_name(error: &TaskStoreError) -> String {
    match error {
        TaskStoreError::UnsupportedVersion(version) => format!("unsupportedVersion({version})"),
        TaskStoreError::TooManyTasks { limit, actual } => format!("tooManyTasks(limit: {limit}, actual: {actual})"),
        TaskStoreError::DuplicateId(id) => format!("duplicateID({id})"),
        TaskStoreError::TerminalTask(id) => format!("terminalTask({id})"),
        TaskStoreError::InvalidState(id, reason) => format!("invalidState({id}, {})", debug_string(reason)),
    }
}

fn undo_error_name(error: &WorkspaceUndoError) -> String {
    match error {
        WorkspaceUndoError::NotUndoable(reason) => format!("notUndoable({})", debug_string(reason)),
        WorkspaceUndoError::Conflicted(reason) => format!("conflicted({})", debug_string(reason)),
        WorkspaceUndoError::Failed(reason) => format!("failed({})", debug_string(reason)),
    }
}

#[test]
fn error_descriptions_match_swift() {
    let expected = fixture("descriptions.json");
    let x = TaskId::new("x");
    let coordinator = [
        TaskCoordinatorError::DuplicateId(x.clone()),
        TaskCoordinatorError::CapacityReached,
        TaskCoordinatorError::InvalidId,
        TaskCoordinatorError::NotFound(x.clone()),
        TaskCoordinatorError::InvalidCheckpoint { next_step_index: 1, step_count: 2 },
        TaskCoordinatorError::InvalidTransition { id: x.clone(), state: TaskLifecycleState::Paused },
        TaskCoordinatorError::InvalidApproval { id: x, step_id: "s".into() },
        TaskCoordinatorError::UnsupportedExecutableAction { action_id: ActionId::new("a\"b"), reason: "why".into() },
        TaskCoordinatorError::PersistenceFailed("reason".into()),
    ];
    let coordinator: Vec<Value> = coordinator.iter().map(|e| json!([e.to_string(), e.swift_description()])).collect();
    assert_eq!(Value::Array(coordinator), expected["coordinator"]);

    let planner = [
        GuidePlannerError::InvalidTarget("d".into()),
        GuidePlannerError::ProtectedWindow,
        GuidePlannerError::MalformedResponse("m".into()),
        GuidePlannerError::Blocked("b".into()),
        GuidePlannerError::ExplanationEnded,
        GuidePlannerError::NeedsInput { prompt: "p".into(), choices: vec!["a".into()] },
    ];
    assert_eq!(json!(planner.iter().map(ToString::to_string).collect::<Vec<_>>()), expected["planner"]);

    let replay = [
        RoutineReplayError::WrongApplication,
        RoutineReplayError::WindowIdentityUnavailable,
        RoutineReplayError::TargetNotFound { step: 0 },
        RoutineReplayError::AmbiguousTarget { step: 2 },
        RoutineReplayError::MissingParameter("q\"x".into()),
        RoutineReplayError::MissingVisualBaseline { step: 1 },
        RoutineReplayError::NoExecutableSteps,
        RoutineReplayError::UnsupportedShortcut { step: 3 },
    ];
    assert_eq!(json!(replay.iter().map(ToString::to_string).collect::<Vec<_>>()), expected["replay"]);

    let store = [
        TaskStoreError::UnsupportedVersion(9),
        TaskStoreError::TooManyTasks { limit: 1, actual: 2 },
        TaskStoreError::DuplicateId(TaskId::new("d")),
        TaskStoreError::TerminalTask(TaskId::new("t")),
        TaskStoreError::InvalidState(TaskId::new("i"), "why".into()),
    ];
    assert_eq!(json!(store.iter().map(ToString::to_string).collect::<Vec<_>>()), expected["store"]);

    let undo = [
        WorkspaceUndoError::NotUndoable("n".into()),
        WorkspaceUndoError::Conflicted("c".into()),
        WorkspaceUndoError::Failed("f".into()),
    ];
    assert_eq!(json!(undo.iter().map(ToString::to_string).collect::<Vec<_>>()), expected["undo"]);

    let journal = [
        WorkspaceExecutionJournalError::CompletedIndexMismatch { expected: 1, actual: 2 },
        WorkspaceExecutionJournalError::CurrentAfterCompletedPlan,
        WorkspaceExecutionJournalError::DuplicateAttempt(uuid(1)),
        WorkspaceExecutionJournalError::CheckpointMismatch {
            expected: TaskCheckpoint {
                next_step_index: 1,
                in_flight_step_id: Some("a".into()),
                suspended_step_id: None,
            },
            actual: TaskCheckpoint::default(),
        },
        WorkspaceExecutionJournalError::LegacyMissingPrefix { index: 1 },
        WorkspaceExecutionJournalError::InvalidLegacyJournal,
    ];
    assert_eq!(json!(journal.iter().map(ToString::to_string).collect::<Vec<_>>()), expected["journal"]);
}

fn with_toggle_map(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let value = match (key.as_str(), value) {
                        ("categoryToggles", Value::Array(pairs)) => Value::Object(
                            pairs
                                .chunks(2)
                                .map(|pair| (str_of(&pair[0]).to_owned(), pair[1].clone()))
                                .collect::<Map<_, _>>(),
                        ),
                        _ => with_toggle_map(value),
                    };
                    (key.clone(), value)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(with_toggle_map).collect()),
        other => other.clone(),
    }
}

fn golden_memory_records() -> Vec<MemoryRecord> {
    vec![
        MemoryRecord::new(Category::Preference, "sorts by name")
            .with_id(uuid(20))
            .with_app("com.apple.finder")
            .with_created_at(Date::from_unix(1_700_000_000.0)),
        MemoryRecord::new(Category::AboutYou, "Manager is Priya")
            .with_id(uuid(21))
            .with_created_at(Date::from_unix(1_700_000_001.5))
            .with_subject("manager"),
        MemoryRecord::new(Category::PastSession, "line one\r\nline \"two\"")
            .with_id(uuid(22))
            .with_created_at(Date::from_unix(1_699_999_999.0))
            .with_expires_at(Date::from_unix(4_000_000_000.0)),
        MemoryRecord::new(Category::AppWorkflow, "blocked by toggle")
            .with_id(uuid(23))
            .with_created_at(Date::from_unix(1_700_000_002.0)),
        MemoryRecord::new(Category::AboutYou, "Launch was last week")
            .with_id(uuid(24))
            .with_created_at(Date::from_unix(1_700_000_003.0))
            .with_expires_at(Date::from_unix(1.0)),
    ]
}

fn golden_memory_configuration() -> MemoryConfiguration {
    MemoryConfiguration::new(true, BTreeMap::from([(Category::AppWorkflow, false)]))
}

#[test]
fn memory_store_matches_swift() {
    let directory = tempfile::tempdir().unwrap();
    let store = MemoryStore::new(Some(directory.path()), golden_memory_configuration());
    let accepted: Vec<bool> = golden_memory_records().into_iter().map(|record| store.remember(record)).collect();
    let results = fixture("memory/results.json");
    assert_eq!(json!(accepted), results["accepted"]);
    assert_eq!(json!(store.prompt_context(Some("com.apple.finder"), None, 12)), results["contextFinder"]);
    assert_eq!(json!(store.prompt_context(None, None, 12)), results["contextNone"]);
    assert_eq!(json!(store.prompt_context(Some("com.apple.finder"), None, 1)), results["contextLimit1"]);
    assert_eq!(json!(store.prompt_context(Some("com.apple.finder"), None, 0)), results["contextLimit0"]);
    let preferences: Vec<String> =
        store.recall(Some(Category::Preference), None).into_iter().map(|r| r.summary).collect();
    assert_eq!(json!(preferences), results["recallPreference"]);

    for name in ["PROFILE.md", "VOLATILE.md"] {
        let rust = std::fs::read_to_string(directory.path().join(name)).unwrap();
        assert_eq!(rust, fixture_text(&format!("memory/{name}")), "{name}");
    }
    for name in ["memory.json", "memory.json.backup"] {
        let rust: Value = serde_json::from_slice(&std::fs::read(directory.path().join(name)).unwrap()).unwrap();
        assert_same(&with_toggle_map(&rust), &with_toggle_map(&fixture(&format!("memory/{name}"))), name);
    }
    assert_same(
        &with_toggle_map(&golden_memory_configuration().to_json()),
        &with_toggle_map(&fixture("memory/configuration.json")),
        "configuration.json",
    );
}

#[test]
fn swift_memory_files_load_in_rust() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("memory.json"), fixture_bytes("memory/memory.json")).unwrap();
    let configuration: MemoryConfiguration = decode_data(&fixture_bytes("memory/configuration.json")).unwrap();
    assert_eq!(configuration, golden_memory_configuration());
    let store = MemoryStore::new(Some(directory.path()), configuration);
    let ids: Vec<Uuid> = store.snapshot().iter().map(|record| record.id).collect();
    assert_eq!(ids, vec![uuid(20), uuid(21), uuid(22), uuid(24)]);
    let expected = golden_memory_records();
    for record in store.snapshot() {
        assert_eq!(Some(&record), expected.iter().find(|r| r.id == record.id));
    }
    assert_eq!(
        json!(store.prompt_context(Some("com.apple.finder"), None, 12)),
        fixture("memory/results.json")["contextFinder"]
    );
}

fn save_target() -> RoutineTarget {
    RoutineTarget::new("button", Some("Save"), None)
}

fn field_target() -> RoutineTarget {
    RoutineTarget::new("textField", Some("Search"), Some("AXSearchField"))
}

fn golden_routine() -> LearnedRoutine {
    let mut double = RoutineStep::new("Double-click it", Some(save_target()), RoutineAction::DoubleClick);
    double.outcome = Some("opened".into());
    let steps = vec![
        RoutineStep::new("Click Save", Some(save_target()), RoutineAction::Click),
        double,
        RoutineStep::new(
            "Type",
            Some(field_target()),
            RoutineAction::TypeText(RoutineText::Literal("quarterly é\n".into())),
        ),
        RoutineStep::new(
            "Ask",
            Some(field_target()),
            RoutineAction::TypeText(RoutineText::Parameter { name: "q".into(), prompt: "What?".into() }),
        ),
        RoutineStep::new("Press return", None, RoutineAction::PressKey("return".into())),
        RoutineStep::new(
            "Press Command-Shift-S",
            None,
            RoutineAction::Hotkey { key: "s".into(), modifiers: vec!["command".into(), "shift".into()] },
        ),
        RoutineStep::new("Wait", None, RoutineAction::Wait { milliseconds: 400 }),
        RoutineStep::new("Do it yourself", None, RoutineAction::Click).manual(),
    ];
    let mut fields =
        RoutineFields::new("  Save a \"report\"  ", vec!["com.example.app".into(), "com.example.helper".into()], steps);
    fields.id = uuid(30);
    fields.revision = 3;
    fields.provenance = RoutineProvenance::Tested;
    fields.verified_runs = 2;
    fields.created_at = Date::from_reference(750_000_000.25);
    LearnedRoutine::create(fields).unwrap()
}

fn routine_error_name(error: &RoutineError) -> String {
    let name = match error {
        RoutineError::UnsupportedVersion => "unsupportedVersion",
        RoutineError::InvalidName => "invalidName",
        RoutineError::InvalidBundleId => "invalidBundleID",
        RoutineError::InvalidStepCount => "invalidStepCount",
        RoutineError::InvalidRevision => "invalidRevision",
        RoutineError::TooManyParameters => "tooManyParameters",
        RoutineError::EmptyDemonstration => "emptyDemonstration",
        RoutineError::StorageUnavailable => "storageUnavailable",
        RoutineError::RoutineTooLarge => "routineTooLarge",
        RoutineError::InvalidDocument => "invalidDocument",
        RoutineError::UnknownKeys => "unknownKeys",
        RoutineError::Decoding(_) => return "decoding".into(),
        RoutineError::MalformedJson(reason) => return format!("malformedJSON:{reason}"),
        RoutineError::Io(reason) => return format!("io:{reason}"),
        RoutineError::Provider(reason) => return format!("provider:{reason}"),
    };
    format!("routine:{name}")
}

#[test]
fn routine_document_and_json_match_swift() {
    let routine = golden_routine();
    assert_eq!(String::from_utf8(RoutineDocument::encode(&routine)).unwrap(), fixture_text("routine.md"));
    assert_eq!(RoutineDocument::decode(&fixture_bytes("routine.md")).unwrap(), routine);
    assert_same(&routine.to_json(), &fixture("routine.json"), "routine.json");
    assert_eq!(LearnedRoutine::decode_json(&fixture_bytes("routine.json")).unwrap(), routine);
    let system = if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        "macOS"
    };
    assert_eq!(
        RoutineSynthesis::prompt(&routine),
        fixture_text("routine-synthesis-prompt.txt").replacen("recorded macOS routine", &format!("recorded {system} routine"), 1)
    );
}

#[test]
fn routine_inference_matches_swift() {
    let save = save_target;
    let field = field_target;
    let typed = |text: &str, into: Option<RoutineTarget>| RecordedEvent::Typed { text: text.into(), into };
    let chord = |key: &str, modifiers: &[&str]| RecordedEvent::Chord {
        key: key.into(),
        modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
    };
    let accents = "e\u{301}".repeat(25);
    let demonstrations: Vec<(&str, Vec<RecordedEvent>)> = vec![
        (
            "fold",
            vec![
                RecordedEvent::Click(field()),
                typed("quarterly report that is long", Some(field())),
                RecordedEvent::Click(save()),
            ],
        ),
        (
            "withheld",
            vec![
                RecordedEvent::Click(field()),
                RecordedEvent::TypedWithheld { into: Some(field()) },
                RecordedEvent::Click(save()),
                RecordedEvent::TypedWithheld { into: None },
            ],
        ),
        (
            "merge",
            vec![
                typed("hello", Some(field())),
                typed(" world", Some(field())),
                typed("elsewhere", Some(save())),
                typed("x", None),
                typed("y", None),
            ],
        ),
        (
            "keys",
            vec![
                RecordedEvent::Click(save()),
                RecordedEvent::KeyPress("return".into()),
                chord("s", &["command", "shift"]),
                chord("tab", &["option"]),
                chord("é", &[]),
            ],
        ),
        (
            "mixed",
            vec![
                RecordedEvent::Click(RoutineTarget::new("button", None, None)),
                RecordedEvent::UnrecognizedClick,
                RecordedEvent::DoubleClick(save()),
                RecordedEvent::Click(field()),
                typed("into other", Some(save())),
            ],
        ),
        (
            "clipped",
            vec![
                typed("123456789012345678901234", None),
                typed("1234567890123456789012345", Some(field())),
                typed(&accents, Some(save())),
            ],
        ),
    ];
    let expected = fixture("routine-inference.json");
    assert_eq!(expected.as_array().unwrap().len(), demonstrations.len());
    for ((name, events), case) in demonstrations.into_iter().zip(expected.as_array().unwrap()) {
        assert_eq!(str_of(&case["name"]), name);
        let demonstration = RecordedDemonstration { bundle_id: "com.example.app".into(), events };
        let routine = RoutineInference::infer(&demonstration, name).unwrap();
        let steps = Value::Array(routine.steps.iter().map(RoutineStep::to_json).collect());
        assert_same(&steps, &case["steps"], name);
        let parameters: Vec<Value> = routine.required_parameters().into_iter().map(|(n, p)| json!([n, p])).collect();
        assert_eq!(Value::Array(parameters), case["parameters"], "{name}");
    }
}

#[test]
fn routine_synthesis_matches_swift() {
    let routine = golden_routine();
    for case in fixture("routine-synthesis.json").as_array().unwrap() {
        let input = str_of(&case["input"]);
        match RoutineSynthesis::apply(input, &routine) {
            Ok(polished) => {
                assert_eq!(polished.name, str_of(&case["name"]), "{input}");
                let summaries: Vec<&str> = polished.steps.iter().map(|s| s.summary.as_str()).collect();
                assert_eq!(json!(summaries), case["summaries"], "{input}");
            }
            Err(RoutineError::MalformedJson(_)) => {
                assert!(
                    str_of(&case["error"]).starts_with("other:Error Domain=NSCocoaErrorDomain Code=3840"),
                    "{input}"
                );
            }
            Err(error) => assert_eq!(routine_error_name(&error), str_of(&case["error"]), "{input}"),
        }
    }
}

#[test]
fn routine_documents_match_swift() {
    for case in fixture("routine-documents.json").as_array().unwrap() {
        let input = str_of(&case["input"]);
        match (RoutineDocument::decode(input.as_bytes()), case.get("output")) {
            (Ok(routine), Some(output)) => assert_same(&routine.to_json(), output, input),
            (Err(error), None) => assert_eq!(routine_error_name(&error), str_of(&case["error"]), "{input}"),
            (Ok(routine), None) => panic!("Rust decoded what Swift rejects: {input} -> {}", routine.to_json()),
            (Err(error), Some(_)) => panic!("Rust rejects what Swift decodes: {input}: {error:?}"),
        }
    }
}

fn replay_error_name(error: &RoutineReplayError) -> String {
    match error {
        RoutineReplayError::WrongApplication => "replay:wrongApplication".into(),
        RoutineReplayError::WindowIdentityUnavailable => "replay:windowIdentityUnavailable".into(),
        RoutineReplayError::TargetNotFound { step } => format!("replay:targetNotFound(step: {step})"),
        RoutineReplayError::AmbiguousTarget { step } => format!("replay:ambiguousTarget(step: {step})"),
        RoutineReplayError::MissingParameter(name) => format!("replay:missingParameter({})", debug_string(name)),
        RoutineReplayError::MissingVisualBaseline { step } => format!("replay:missingVisualBaseline(step: {step})"),
        RoutineReplayError::NoExecutableSteps => "replay:noExecutableSteps".into(),
        RoutineReplayError::UnsupportedShortcut { step } => format!("replay:unsupportedShortcut(step: {step})"),
        RoutineReplayError::InvalidPlan(reason) => format!("plan:{}", ExecutablePlanError::invalid(reason.clone())),
    }
}

fn replay_observation(bundle_id: &str, shot: Vec<u8>, window_id: Option<i64>) -> GuideObservation {
    let elements = vec![
        AXElement::new("ax-save", Role::Button, Some("Save"), golden_frame(), true),
        AXElement::new("ax-search", Role::TextField, Some("Search"), golden_frame(), true)
            .with_raw_role(None, Some("AXSearchField")),
        AXElement::new("ax-raw", Role::Other, Some("Raw"), golden_frame(), true).with_raw_role(Some("AXRow"), None),
    ];
    let mut observation = GuideObservation::new(AXSnapshot::new(bundle_id, "Main", elements));
    observation.process_id = Some(42);
    observation.window_id = window_id;
    observation.connection_generation = Some(3);
    observation.screenshot_data = Some(shot);
    observation
}

fn single(name: &str, step: RoutineStep) -> LearnedRoutine {
    LearnedRoutine::new(name, vec!["com.example.app".into()], vec![step]).unwrap()
}

#[test]
fn routine_replay_matches_swift() {
    let shot = b"baseline-pixels".to_vec();
    let app = "com.example.app";
    let routine = golden_routine();
    let gone = RoutineTarget::new("button", Some("Gone"), None);
    let parameters = |pairs: &[(&str, &str)]| -> RoutineParameters {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    };
    let cases: Vec<(&str, LearnedRoutine, GuideObservation, RoutineParameters)> = vec![
        ("full", routine.clone(), replay_observation(app, shot.clone(), Some(7)), parameters(&[("q", "invoices")])),
        ("missing-parameter", routine.clone(), replay_observation(app, shot.clone(), Some(7)), parameters(&[])),
        (
            "wrong-app",
            routine.clone(),
            replay_observation("com.other", shot.clone(), Some(7)),
            parameters(&[("q", "x")]),
        ),
        (
            "second-bundle",
            routine.clone(),
            replay_observation("com.example.helper", shot.clone(), Some(7)),
            parameters(&[("q", "x")]),
        ),
        ("no-window", routine.clone(), replay_observation(app, shot.clone(), None), parameters(&[("q", "x")])),
        (
            "big-window",
            routine.clone(),
            replay_observation(app, shot.clone(), Some(i64::from(u32::MAX) + 1)),
            parameters(&[("q", "x")]),
        ),
        ("no-shot", routine.clone(), replay_observation(app, Vec::new(), Some(7)), parameters(&[("q", "x")])),
        (
            "raw-role",
            single(
                "Raw",
                RoutineStep::new(
                    "Click Raw",
                    Some(RoutineTarget::new("AXRow", Some("Raw"), None)),
                    RoutineAction::Click,
                ),
            ),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
        (
            "deferred",
            LearnedRoutine::new(
                "Defer",
                vec![app.into()],
                vec![
                    RoutineStep::new("Click Save", Some(save_target()), RoutineAction::Click),
                    RoutineStep::new("Click Gone", Some(gone.clone()), RoutineAction::Click),
                ],
            )
            .unwrap(),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
        (
            "first-missing",
            single("Missing", RoutineStep::new("Click Gone", Some(gone), RoutineAction::Click)),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
        (
            "only-wait",
            single("Wait", RoutineStep::new("Wait", None, RoutineAction::Wait { milliseconds: 1 })),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
        (
            "hyper",
            single(
                "Hyper",
                RoutineStep::new(
                    "Press",
                    None,
                    RoutineAction::Hotkey { key: "s".into(), modifiers: vec!["hyper".into()] },
                ),
            ),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
        (
            "bad-key",
            single("Key", RoutineStep::new("Press", None, RoutineAction::PressKey("weird key".into()))),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
        (
            "untargeted-click",
            single("Click", RoutineStep::new("Click", None, RoutineAction::Click)),
            replay_observation(app, shot.clone(), Some(7)),
            parameters(&[]),
        ),
    ];
    let expected = fixture("routine-replay.json");
    assert_eq!(expected.as_array().unwrap().len(), cases.len());
    for ((name, routine, observation, parameters), case) in cases.into_iter().zip(expected.as_array().unwrap()) {
        assert_eq!(str_of(&case["name"]), name);
        let plan = match RoutineReplay::plan(&routine, &observation, TaskId::new("t"), &parameters) {
            Ok(plan) => plan,
            Err(error) => {
                assert_eq!(replay_error_name(&error), str_of(&case["error"]), "{name}");
                continue;
            }
        };
        let mut canonical: Value = serde_json::from_slice(&plan.canonical_data()).unwrap();
        canonical["planID"] = json!("PLAN");
        assert_same(&canonical, &case["plan"], name);
        let indexes: Vec<Option<usize>> = plan.actions().iter().map(RoutineReplay::step_index).collect();
        assert_eq!(json!(indexes), case["stepIndexes"], "{name}");
        let bindings: Vec<Value> = plan
            .actions()
            .iter()
            .map(|action| match RoutineReplay::binding(action, &routine, &observation) {
                Ok(Some(binding)) => json!({"command": binding.command.to_json(), "baseline": binding.baseline_sha256}),
                Ok(None) => Value::Null,
                Err(error) => json!({"error": replay_error_name(&error)}),
            })
            .collect();
        assert_same(&Value::Array(bindings), &case["bindings"], name);
    }
}

fn decode_error_name(error: &TaskDecodeError) -> String {
    match error {
        TaskDecodeError::Decoding(_) => "decoding".into(),
        TaskDecodeError::Store(error) => format!("store:{}", store_error_name(error)),
        TaskDecodeError::Journal(error) => format!("journal:{error}"),
        TaskDecodeError::Runtime(RuntimeError::ExecutablePlan(error)) => format!("plan:{error}"),
        TaskDecodeError::Runtime(other) => format!("runtime:{other:?}"),
    }
}

fn masked(value: &Value) -> Value {
    const VOLATILE: [&str; 5] = ["revision", "issuedAt", "expiresAt", "planDigest", "workspace"];
    match value {
        Value::Object(map) => {
            let anchored = map.contains_key("actionIndex") || map.contains_key("scope");
            Value::Object(
                map.iter()
                    .map(|(key, value)| {
                        let hide = VOLATILE.contains(&key.as_str()) || (anchored && key == "id");
                        (key.clone(), if hide { json!("MASK") } else { masked(value) })
                    })
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(masked).collect()),
        other => other.clone(),
    }
}

fn write_action(
    workspace: &Path,
    id: &str,
    path: &str,
    contents: &str,
) -> perry_runtimes::execution_plan::ExecutableAction {
    use perry_runtimes::execution_plan::{ExecutableAction, FileTransform, Postcondition};
    ExecutableAction::new(
        id,
        format!("Create {path}"),
        perry_core::action_policy::ApprovalScope::Action,
        Operation::Transform {
            workspace: perry_runtimes::file_url::FileUrl::from_native(workspace, true),
            command: FileTransform::CreateUtf8File { path: path.into(), contents: contents.into() },
        },
        Postcondition::FileContents(contents.into()),
    )
    .unwrap()
}

fn golden_plan(
    id: Uuid,
    task: &str,
    goal: &str,
    actions: Vec<perry_runtimes::execution_plan::ExecutableAction>,
) -> perry_runtimes::execution_plan::ExecutionPlan {
    perry_runtimes::execution_plan::ExecutionPlan::with_id(
        id,
        TaskId::new(task),
        goal,
        actions,
        [perry_runtimes::execution_plan::ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

#[tokio::test]
async fn task_coordinator_files_match_swift() {
    use perry_guide::task_coordinator::TaskCoordinator;
    use perry_guide::task_plan::AgentTaskPlan;
    use perry_runtimes::file_url::FileUrl;
    use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
    use tokio_util::sync::CancellationToken;

    let scratch = tempfile::tempdir().unwrap();
    let workspace = scratch.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let contents = "  e\u{301}\r\n\t🍐\n  ";
    let plan_one = golden_plan(
        uuid(40),
        "task-one",
        "Write \"one\"",
        vec![write_action(&workspace, "write", "one.txt", contents)],
    );
    let plan_two = golden_plan(
        uuid(41),
        "task-two",
        "Write two",
        vec![write_action(&workspace, "write-a", "a.txt", "a"), write_action(&workspace, "write-b", "b.txt", "b")],
    );
    let tasks_file = scratch.path().join("tasks/tasks.json");
    let coordinator = TaskCoordinator::with_file(&tasks_file);
    let cancel = CancellationToken::new();
    let runtime = WorkspaceFileRuntime::new(&FileUrl::from_native(&workspace, true));
    let check = |name: &str| {
        let rust = std::fs::read(&tasks_file).unwrap();
        let swift = fixture_bytes(&format!("tasks/{name}.json"));
        let rust_value: Value = serde_json::from_slice(&rust).unwrap();
        let swift_value: Value = serde_json::from_slice(&swift).unwrap();
        assert_same(&masked(&rust_value), &masked(&swift_value), name);
    };

    let queued_one = coordinator.enqueue_executable(plan_one).unwrap();
    check("queued");
    let one = queued_one.id.clone();
    let prepared_one = coordinator.approve_workspace_action(&one, queued_one.revision, &cancel).await.unwrap();
    check("prepared");
    let dispatched_one = coordinator.begin_workspace_dispatch(&one, prepared_one.revision).unwrap();
    check("dispatched");
    coordinator.request_cancellation(&dispatched_one.id, None).unwrap();
    check("dispatched-cancel");
    let agent =
        coordinator.enqueue_agent(AgentTaskPlan::new("Reconcile é", uuid(42)), TaskId::new("task-agent")).unwrap();
    coordinator.begin_agent_run(&agent.id, agent.revision).unwrap();
    let queued_two = coordinator.enqueue_executable(plan_two).unwrap();
    let two = queued_two.id.clone();
    let prepared_two = coordinator.approve_workspace_action(&two, queued_two.revision, &cancel).await.unwrap();
    let partial_two =
        coordinator.execute_workspace_action(&two, prepared_two.revision, &runtime, &cancel).await.unwrap();
    check("partial");
    let second_two = coordinator.approve_workspace_action(&two, partial_two.revision, &cancel).await.unwrap();
    let done_two = coordinator.execute_workspace_action(&two, second_two.revision, &runtime, &cancel).await.unwrap();
    check("complete-unreported");
    coordinator.finish_workspace_task(&two, done_two.revision).unwrap();
    check("terminal");
    let backup: Value =
        serde_json::from_slice(&std::fs::read(scratch.path().join("tasks/tasks.json.backup")).unwrap()).unwrap();
    assert_same(&masked(&backup), &masked(&fixture("tasks/terminal.json.backup")), "terminal.json.backup");
    coordinator.recover_interrupted_runs().unwrap();
    check("recovered");
}

const TASK_SNAPSHOTS: [&str; 13] = [
    "queued",
    "prepared",
    "dispatched",
    "dispatched-cancel",
    "partial",
    "complete-unreported",
    "terminal",
    "terminal.json.backup",
    "recovered",
    "v4-verified",
    "v4-verified-migrated",
    "v4-prepared",
    "v4-prepared-migrated",
];

fn snapshot_name(name: &str) -> String {
    if name.ends_with(".backup") { format!("tasks/{name}") } else { format!("tasks/{name}.json") }
}

#[test]
fn swift_task_files_load_and_round_trip_in_rust() {
    for name in TASK_SNAPSHOTS {
        let file = snapshot_name(name);
        let bytes = fresh_fixture_bytes(&file);
        let store = PersistedTaskStore::decode(&bytes).unwrap_or_else(|error| panic!("{file}: {error}"));
        store.validated_records(Some(8)).unwrap_or_else(|error| panic!("{file}: {error}"));
        let encoded = PersistedTaskStore::new(store.tasks.clone()).to_json().unwrap();
        if name.starts_with("v4-") && !name.ends_with("migrated") {
            let expected = fresh_fixture_bytes(&format!("tasks/{name}-migrated.json"));
            assert_eq!(
                String::from_utf8(perry_guide::codable::pretty_sorted(&encoded)).unwrap(),
                String::from_utf8(expected).unwrap(),
                "{file}"
            );
        } else {
            assert_eq!(
                String::from_utf8(perry_guide::codable::pretty_sorted(&encoded)).unwrap(),
                String::from_utf8(bytes).unwrap(),
                "{file}"
            );
        }
    }
}

#[test]
fn legacy_journals_match_swift() {
    use perry_guide::workspace_journal::WorkspaceActionJournal;
    let journals = fixture("journals/legacy.json");
    for name in ["prepared", "dispatched", "verified"] {
        let swift = parse(str_of(&journals[name]).as_bytes()).unwrap();
        let journal = WorkspaceActionJournal::decode(&swift).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_same(&journal.to_json().unwrap(), &swift, name);
    }
    let verified = WorkspaceActionJournal::decode(&parse(str_of(&journals["verified"]).as_bytes()).unwrap()).unwrap();
    let store = PersistedTaskStore::decode(&fixture_bytes("tasks/v4-verified.json")).unwrap();
    let migrated = store.tasks[0].workspace_journal.as_ref().unwrap();
    assert_eq!(migrated.completed.len(), 1);
    assert_eq!(&migrated.completed[0].attempt, verified.attempt());
}

fn fresh_grant_times(text: &str) -> String {
    static ISSUED: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let issued = *ISSUED.get_or_init(|| Date::now().seconds_since(Date::from_reference(0.0)).floor() as i64 - 10);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) =
        ["\"issuedAt\"", "\"expiresAt\""].iter().filter_map(|key| rest.find(key).map(|i| (i, *key))).min()
    {
        let (index, key) = at;
        let after_key = index + key.len();
        let value_start = after_key + rest[after_key..].find(|c: char| !matches!(c, ' ' | ':')).unwrap();
        let value_end = value_start
            + rest[value_start..]
                .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
                .unwrap();
        out.push_str(&rest[..value_start]);
        out.push_str(&if key == "\"issuedAt\"" { issued } else { issued + 300 }.to_string());
        rest = &rest[value_end..];
    }
    out.push_str(rest);
    out
}

fn fresh_fixture_bytes(name: &str) -> Vec<u8> {
    fresh_grant_times(&fixture_text(name)).into_bytes()
}

fn task_object(file: &str, id: &str) -> Map<String, Value> {
    serde_json::from_slice::<Value>(&fresh_fixture_bytes(file)).unwrap()["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == json!(id))
        .unwrap_or_else(|| panic!("{file} has no {id}"))
        .as_object()
        .unwrap()
        .clone()
}

fn lifecycle_bases() -> Vec<(&'static str, Map<String, Value>)> {
    vec![
        ("queued", task_object("tasks/queued.json", "task-one")),
        ("prepared", task_object("tasks/prepared.json", "task-one")),
        ("dispatched", task_object("tasks/dispatched.json", "task-one")),
        ("partial", task_object("tasks/partial.json", "task-two")),
        ("complete", task_object("tasks/complete-unreported.json", "task-two")),
        ("agent", task_object("tasks/partial.json", "task-agent")),
    ]
}

#[test]
fn task_lifecycle_matches_swift() {
    let expected = fixture("tasks/lifecycle.json");
    let mut cases = expected.as_array().unwrap().iter();
    for (name, base) in lifecycle_bases() {
        for state in ["queued", "ready", "running", "paused", "completed", "blocked", "failed"] {
            for intent in ["none", "pause", "cancel"] {
                let mut fields = base.clone();
                fields.insert("state".into(), json!(state));
                fields.insert("intent".into(), json!(intent));
                let case = cases.next().unwrap();
                let label = format!("{name} {state} {intent}");
                assert_eq!(
                    (str_of(&case["record"]), str_of(&case["state"]), str_of(&case["intent"])),
                    (name, state, intent)
                );
                let record = match TaskRecord::decode(&Value::Object(fields)) {
                    Ok(record) => record,
                    Err(error) => {
                        assert_eq!(json!(decode_error_name(&error)), case["decoded"], "{label}");
                        continue;
                    }
                };
                assert_eq!(case["decoded"], json!(true), "{label}");
                assert_eq!(record.recovery_disposition.raw_value(), str_of(&case["disposition"]), "{label}");
                let valid = match PersistedTaskStore::new(vec![record.clone()]).validated_records(None) {
                    Ok(_) => json!(true),
                    Err(error) => json!(format!("store:{}", store_error_name(&error))),
                };
                assert_eq!(valid, case["valid"], "{label}");
                let flags = json!({
                    "toApprove": record.workspace_action_to_approve().map(|action| action.id.raw_value().to_owned()),
                    "canResume": record.can_resume_workspace_task(),
                    "canReport": record.can_report_workspace_task(),
                    "canResumeAgent": record.can_resume_agent_task(),
                    "canStart": record.can_start_automatically(),
                    "reconcile": record.requires_reconciliation(),
                });
                assert_eq!(flags, case["flags"], "{label}");
            }
        }
    }
    assert!(cases.next().is_none());
}

#[test]
fn task_record_mutations_match_swift() {
    let bases: BTreeMap<_, _> = lifecycle_bases().into_iter().collect();
    let queued = bases["queued"].clone();
    let prepared = bases["prepared"].clone();
    let agent = bases["agent"].clone();
    let lowered = str_of(&queued["revision"]).to_lowercase();
    let mut plan_with_extra = queued["executionPlan"].clone();
    plan_with_extra["x"] = json!(1);
    type Mutation = Box<dyn Fn(&mut Map<String, Value>)>;
    let set = |key: &'static str, value: Value| -> Mutation {
        Box::new(move |fields: &mut Map<String, Value>| {
            fields.insert(key.into(), value.clone());
        })
    };
    let prepared_journal = prepared["workspaceJournal"].clone();
    let mutations: Vec<(&str, &Map<String, Value>, Mutation)> = vec![
        ("id", &queued, set("id", json!("unrecognized"))),
        ("goal", &queued, set("goal", json!("unrecognized"))),
        ("goal-null", &queued, set("goal", Value::Null)),
        ("planKind", &queued, set("planKind", json!("unrecognized"))),
        ("revision", &queued, set("revision", json!("unrecognized"))),
        ("revision-lower", &queued, set("revision", json!(lowered))),
        ("agent-execution-plan", &agent, set("executionPlan", json!("unrecognized"))),
        ("agent-journal", &agent, set("workspaceJournal", prepared_journal)),
        ("agent-next-1", &agent, set("nextStepIndex", json!(1))),
        ("next-2", &queued, set("nextStepIndex", json!(2))),
        ("next-negative", &queued, set("nextStepIndex", json!(-1))),
        ("next-float", &queued, set("nextStepIndex", json!(0.0))),
        ("next-1-no-journal", &queued, set("nextStepIndex", json!(1))),
        (
            "inflight-and-suspended",
            &prepared,
            Box::new(|fields: &mut Map<String, Value>| {
                fields.insert("inFlightStepID".into(), json!("write"));
                fields.insert("suspendedStepID".into(), json!("write"));
            }),
        ),
        ("suspended-wrong", &queued, set("suspendedStepID", json!("other"))),
        ("suspended-right-no-journal", &queued, set("suspendedStepID", json!("write"))),
        ("inflight-null", &queued, set("inFlightStepID", Value::Null)),
        ("disposition-restored", &prepared, set("recoveryDisposition", json!("restoredBackup"))),
        ("disposition-stale", &prepared, set("recoveryDisposition", json!("staleLegacyApproval"))),
        ("disposition-unknown", &prepared, set("recoveryDisposition", json!("other"))),
        (
            "intent-missing",
            &prepared,
            Box::new(|fields: &mut Map<String, Value>| {
                fields.remove("intent");
            }),
        ),
        ("journal-null", &prepared, set("workspaceJournal", Value::Null)),
        ("extra-field", &prepared, set("future", json!(1))),
        ("plan-unknown-field", &queued, set("executionPlan", plan_with_extra)),
        ("id-empty", &agent, set("id", json!(" "))),
    ];
    let expected = fixture("tasks/record-mutations.json");
    assert_eq!(expected.as_array().unwrap().len(), mutations.len());
    for ((name, base, mutate), case) in mutations.into_iter().zip(expected.as_array().unwrap()) {
        assert_eq!(str_of(&case["name"]), name);
        let mut fields = base.clone();
        mutate(&mut fields);
        let actual = match TaskRecord::decode(&Value::Object(fields)) {
            Ok(record) => json!({
                "name": name,
                "decoded": true,
                "state": record.state.raw_value(),
                "disposition": record.recovery_disposition.raw_value(),
                "next": record.checkpoint.next_step_index,
            }),
            Err(error) => json!({"name": name, "decoded": decode_error_name(&error)}),
        };
        assert_same(&actual, case, name);
    }
}

#[test]
fn task_stores_match_swift() {
    let bases: BTreeMap<_, _> = lifecycle_bases().into_iter().collect();
    let queued = Value::Object(bases["queued"].clone());
    let prepared = Value::Object(bases["prepared"].clone());
    let mut copy = prepared.clone();
    copy["id"] = json!("task-copy");
    copy["executionPlan"]["taskID"] = json!("task-copy");
    let inputs = [
        ("version-9001", json!({"version": 9001, "tasks": []})),
        ("version-0", json!({"version": 0, "tasks": []})),
        ("version-2-junk", json!({"version": 2, "tasks": [{"planKind": "legacy"}, {"anything": 1}]})),
        ("version-2-non-object", json!({"version": 2, "tasks": [1]})),
        ("version-2-plankind-number", json!({"version": 2, "tasks": [{"planKind": 1}]})),
        ("version-5-legacy", json!({"version": 5, "tasks": [{"planKind": "legacy", "junk": 1}, queued.clone()]})),
        ("duplicate", json!({"version": 5, "tasks": [queued.clone(), queued]})),
        ("grant-reuse", json!({"version": 5, "tasks": [prepared, copy]})),
        ("version-float", json!({"version": 5.0, "tasks": []})),
        ("missing-tasks", json!({"version": 5})),
        ("tasks-null", json!({"version": 5, "tasks": null})),
    ];
    let expected = fixture("tasks/stores.json");
    assert_eq!(expected.as_array().unwrap().len(), inputs.len());
    for ((name, input), case) in inputs.into_iter().zip(expected.as_array().unwrap()) {
        let actual = match PersistedTaskStore::from_json(&input) {
            Ok(store) => match store.validated_records(Some(8)) {
                Ok(records) => {
                    let ids: Vec<&str> = records.keys().map(TaskId::raw_value).collect();
                    json!({"name": name, "ids": ids})
                }
                Err(error) => json!({"name": name, "validation": format!("store:{}", store_error_name(&error))}),
            },
            Err(error) => {
                json!({"name": name, "decoding": decode_error_name(&error), "description": error.localized_description()})
            }
        };
        assert_eq!(&actual, case, "{name}");
    }
}

#[test]
fn workspace_undo_matches_swift() {
    let scratch = tempfile::tempdir().unwrap();
    let workspace = scratch.path().join("undo-ws");
    let trash = scratch.path().join("undo-trash");
    std::fs::create_dir_all(workspace.join("reports")).unwrap();
    std::fs::create_dir_all(&trash).unwrap();
    std::fs::write(workspace.join("reports/q3.txt"), "hello").unwrap();
    std::fs::write(workspace.join("c.txt"), "hello").unwrap();
    std::fs::write(trash.join("Perry-entry"), "gone").unwrap();
    let c = SystemAnchoredFileSystem.identity(&workspace.join("c.txt")).unwrap();
    let e = SystemAnchoredFileSystem.identity(&trash.join("Perry-entry")).unwrap();
    use WorkspaceFileExecutionEffect as Effect;
    let created = |path: &str, byte_count: i64| Effect::CreatedFile { path: path.into(), byte_count };
    let renamed = |source: &str, destination: &str, inode: u64| Effect::Renamed {
        source: source.into(),
        destination: destination.into(),
        device: c.device,
        inode,
    };
    let trashed = |source: &str, entry: &str, device: u64, inode: u64| Effect::Trashed {
        source: source.into(),
        entry_name: entry.into(),
        device,
        inode,
    };
    let cases: Vec<(&str, Vec<Effect>)> = vec![
        ("folder-and-file", vec![Effect::CreatedDirectory { path: "reports".into() }, created("reports/q3.txt", 5)]),
        ("rename-chain", vec![renamed("a.txt", "b.txt", c.inode), renamed("b.txt", "c.txt", c.inode)]),
        ("trash", vec![trashed("gone.txt", "Perry-entry", e.device, e.inode)]),
        (
            "restored",
            vec![Effect::Restored { source: "c.txt".into(), entry_name: "e".into(), device: c.device, inode: c.inode }],
        ),
        ("changed-size", vec![created("c.txt", 4)]),
        ("not-empty", vec![Effect::CreatedDirectory { path: "reports".into() }]),
        ("missing-file", vec![created("missing.txt", 1)]),
        ("dir-is-file", vec![Effect::CreatedDirectory { path: "c.txt".into() }]),
        ("file-is-dir", vec![created("reports", 0)]),
        ("traversal", vec![created("../escape.txt", 1)]),
        ("absolute", vec![created("/etc/passwd", 1)]),
        ("dot", vec![created("reports/./q3.txt", 5)]),
        ("empty-component", vec![created("reports//q3.txt", 5)]),
        ("trailing-slash", vec![created("c.txt/", 5)]),
        ("legacy", vec![Effect::Legacy { path: "x".into(), byte_count: 1 }]),
        ("bad-entry", vec![trashed("gone.txt", "a/b", 1, 2)]),
        ("dotdot-entry", vec![trashed("gone.txt", "..", 1, 2)]),
        ("occupied", vec![trashed("c.txt", "Perry-entry", e.device, e.inode)]),
        ("wrong-identity", vec![renamed("a.txt", "c.txt", c.inode.wrapping_add(1))]),
        ("vacated-then-occupied", vec![renamed("z.txt", "c.txt", c.inode), created("z.txt", 5)]),
    ];
    let engine = WorkspaceUndoEngine::new(&workspace, Some(&trash));
    let expected = fixture("undo.json");
    assert_eq!(expected.as_array().unwrap().len(), cases.len());
    for ((name, effects), case) in cases.into_iter().zip(expected.as_array().unwrap()) {
        let receipts: Vec<WorkspaceFileExecutionReceipt> = effects
            .into_iter()
            .map(|effect| WorkspaceFileExecutionReceipt::new(uuid(60), ActionId::new("a1"), "d".into(), effect))
            .collect();
        let descriptions: Vec<Option<String>> = receipts.iter().map(|r| engine.inverse_description(r)).collect();
        let mut actual = json!({"name": name, "descriptions": descriptions});
        match engine.inverse_plan(&receipts, "Undo", Some(TaskId::new("undo"))) {
            Ok(plan) => {
                let actions: Vec<Value> = plan
                    .actions()
                    .iter()
                    .map(|action| {
                        let encoded = action.to_json();
                        let postcondition: Map<String, Value> = encoded["postcondition"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .map(|key| (key.clone(), json!("identity")))
                            .collect();
                        json!({
                            "summary": action.summary,
                            "command": encoded["operation"]["transform"]["command"],
                            "postcondition": postcondition,
                            "approval": encoded["approvalRequirement"],
                        })
                    })
                    .collect();
                actual["actions"] = Value::Array(actions);
            }
            Err(error) => actual["error"] = json!(format!("undo:{}", undo_error_name(&error))),
        }
        assert_eq!(&actual, case, "{name}");
    }
}
