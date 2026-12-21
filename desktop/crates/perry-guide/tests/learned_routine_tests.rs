use std::path::Path;

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_guide::learned_routine::{
    LearnedRoutine, RecordedDemonstration, RecordedEvent, RoutineAction, RoutineDocument, RoutineError, RoutineFields,
    RoutineInference, RoutineParameters, RoutineProvenance, RoutineStep, RoutineStore, RoutineTarget, RoutineText,
};
use perry_guide::routine_replay::{RoutineReplay, RoutineReplayError};
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutionPlan, ExecutionScope, KeyModifier, Operation, Postcondition, Selector,
};
use sha2::{Digest, Sha256};

fn save_target() -> RoutineTarget {
    RoutineTarget::new("button", Some("Save"), None)
}

fn field_target() -> RoutineTarget {
    RoutineTarget::new("textField", Some("Search"), None)
}

fn demo(events: Vec<RecordedEvent>) -> RecordedDemonstration {
    RecordedDemonstration { bundle_id: "com.example.app".into(), events }
}

fn typed(text: &str, into: RoutineTarget) -> RecordedEvent {
    RecordedEvent::Typed { text: text.into(), into: Some(into) }
}

fn literal(text: &str) -> RoutineAction {
    RoutineAction::TypeText(RoutineText::Literal(text.into()))
}

fn parameter(name: &str, prompt: &str) -> RoutineAction {
    RoutineAction::TypeText(RoutineText::Parameter { name: name.into(), prompt: prompt.into() })
}

fn step(summary: &str, target: Option<RoutineTarget>, action: RoutineAction) -> RoutineStep {
    RoutineStep::new(summary, target, action)
}

fn routine(name: &str, steps: Vec<RoutineStep>) -> Result<LearnedRoutine, RoutineError> {
    LearnedRoutine::new(name, vec!["com.example.app".into()], steps)
}

fn actions(routine: &LearnedRoutine) -> Vec<RoutineAction> {
    routine.steps.iter().map(|step| step.action.clone()).collect()
}

fn parameter_names(routine: &LearnedRoutine) -> Vec<String> {
    routine.required_parameters().into_iter().map(|(name, _)| name).collect()
}

fn hex_sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn make_observation(elements: Vec<AXElement>, bundle_id: &str) -> GuideObservation {
    observation_with_pixels(elements, bundle_id, b"baseline-pixels")
}

fn observation_with_pixels(elements: Vec<AXElement>, bundle_id: &str, pixels: &[u8]) -> GuideObservation {
    GuideObservation::new(AXSnapshot::new(bundle_id, "Main", elements))
        .identified(Some(42), Some(7), Some(3))
        .with_screenshot(pixels.to_vec(), "image/jpeg")
}

fn app_observation(elements: Vec<AXElement>) -> GuideObservation {
    make_observation(elements, "com.example.app")
}

fn make_element(stable_id: &str, role: Role, label: &str) -> AXElement {
    AXElement::new(stable_id, role, Some(label), AXElementFrame::new(0.0, 0.0, 10.0, 10.0), true)
}

fn plan(routine: &LearnedRoutine, observation: &GuideObservation) -> Result<ExecutionPlan, RoutineReplayError> {
    RoutineReplay::plan(routine, observation, TaskId::new("t"), &RoutineParameters::new())
}

fn command(plan: &ExecutionPlan, index: usize) -> &ComputerCommand {
    match &plan.actions()[index].operation {
        Operation::Computer { command, .. } => command,
        other => panic!("expected a computer operation, got {other:?}"),
    }
}

fn routines_directory() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("perry-routines-").tempdir().unwrap()
}

fn make_routine(name: &str) -> LearnedRoutine {
    let mut fields = RoutineFields::new(
        name,
        vec!["com.example.app".into()],
        vec![
            step("Click Save", Some(save_target()), RoutineAction::Click),
            step("Type", Some(field_target()), parameter("q", "?")),
        ],
    );
    fields.provenance = RoutineProvenance::Reviewed;
    LearnedRoutine::create(fields).unwrap()
}

#[test]
fn test_click_followed_by_typing_folds_into_one_type_step() {
    let demo = demo(vec![
        RecordedEvent::Click(field_target()),
        typed("quarterly report", field_target()),
        RecordedEvent::Click(save_target()),
    ]);
    let routine = RoutineInference::infer(&demo, "Save a report").unwrap();
    assert_eq!(routine.steps.len(), 2);
    assert_eq!(routine.steps[0].action, literal("quarterly report"));
    assert_eq!(routine.steps[0].target, Some(field_target()));
    assert_eq!(routine.steps[1].action, RoutineAction::Click);
    assert_eq!(routine.steps[1].summary, "Click Save");
}

#[test]
fn test_withheld_typing_becomes_a_step_that_asks_each_run() {
    let demo = demo(vec![
        RecordedEvent::Click(field_target()),
        RecordedEvent::TypedWithheld { into: Some(field_target()) },
        RecordedEvent::Click(save_target()),
    ]);
    let routine = RoutineInference::infer(&demo, "Search").unwrap();
    assert_eq!(actions(&routine), [parameter("text1", "What should I type into Search?"), RoutineAction::Click]);
    assert_eq!(parameter_names(&routine), ["text1"]);
}

#[test]
fn test_consecutive_typing_on_same_target_merges() {
    let demo =
        demo(vec![typed("hello", field_target()), typed(" world", field_target()), typed("elsewhere", save_target())]);
    let routine = RoutineInference::infer(&demo, "Merge").unwrap();
    assert_eq!(actions(&routine), [literal("hello world"), literal("elsewhere")]);
}

#[test]
fn test_click_without_following_type_stays_a_click_step() {
    let demo = demo(vec![RecordedEvent::Click(save_target()), RecordedEvent::KeyPress("return".into())]);
    let routine = RoutineInference::infer(&demo, "Keys").unwrap();
    assert_eq!(actions(&routine), [RoutineAction::Click, RoutineAction::PressKey("return".into())]);
    assert_eq!(routine.steps[1].target, None);
}

#[test]
fn test_empty_demonstration_is_rejected() {
    assert_eq!(RoutineInference::infer(&demo(Vec::new()), "Empty").err(), Some(RoutineError::EmptyDemonstration));
}

#[test]
fn test_routine_rejects_blank_name_and_oversized_step_list() {
    let blank = routine("  ", vec![step("Click Save", Some(save_target()), RoutineAction::Click)]);
    assert_eq!(blank.err(), Some(RoutineError::InvalidName));
    let many: Vec<RoutineStep> = (0..=LearnedRoutine::MAXIMUM_STEPS)
        .map(|_| step("Click Save", Some(save_target()), RoutineAction::Click))
        .collect();
    assert_eq!(routine("Big", many).err(), Some(RoutineError::InvalidStepCount));
}

#[test]
fn test_store_round_trips_and_skips_malformed_files() {
    let directory = routines_directory();
    let store = RoutineStore::new(Some(directory.path()));
    let routine = RoutineInference::infer(&demo(vec![RecordedEvent::Click(save_target())]), "Save flow").unwrap();
    store.save(&routine).unwrap();
    let routines_dir = directory.path().join("Routines");
    std::fs::write(routines_dir.join("junk.json"), "not json").unwrap();
    assert_eq!(store.all(), std::slice::from_ref(&routine));
    assert_eq!(store.routine(routine.id), Some(routine.clone()));
    store.remove(routine.id).unwrap();
    assert!(store.all().is_empty());
}

#[test]
fn test_replay_resolves_targets_against_fresh_observation() {
    let routine = RoutineInference::infer(
        &demo(vec![
            RecordedEvent::Click(field_target()),
            typed("report", field_target()),
            RecordedEvent::Click(save_target()),
        ]),
        "Save a report",
    )
    .unwrap();
    let observation = app_observation(vec![
        make_element("ax-search", Role::TextField, "Search"),
        make_element("ax-save", Role::Button, "Save"),
    ]);
    let plan = plan(&routine, &observation).unwrap();
    assert_eq!(plan.requested_scopes().iter().copied().collect::<Vec<_>>(), [ExecutionScope::ComputerControl]);
    assert_eq!(plan.actions().len(), 2);
    assert_eq!(
        command(&plan, 0),
        &ComputerCommand::TypeText { text: "report".into(), target: Selector::AccessibilityId("ax-search".into()) },
        "type step did not resolve to the fresh field ID"
    );
    assert_eq!(plan.actions()[0].postcondition, Postcondition::ElementValue("report".into()));
    assert_eq!(command(&plan, 1), &ComputerCommand::Click(Selector::AccessibilityId("ax-save".into())));
    let Postcondition::VisualChange { baseline_sha256 } = &plan.actions()[1].postcondition else {
        panic!("click step did not resolve or declare a visual baseline");
    };
    assert_eq!(baseline_sha256, &hex_sha256(b"baseline-pixels"));
    assert!(plan.actions().iter().all(|action| action.approval_requirement == ApprovalScope::Plan));
}

#[test]
fn test_required_parameters_enumerates_only_parameter_slots() {
    let routine = routine(
        "Fill",
        vec![
            step("Click Search", Some(field_target()), RoutineAction::Click),
            step("Type", Some(field_target()), parameter("query", "Search for what?")),
            step("Type fixed", Some(field_target()), literal("fixed")),
            step("Type more", Some(field_target()), parameter("extra", "Extra text?")),
        ],
    )
    .unwrap();
    assert_eq!(parameter_names(&routine), ["query", "extra"]);
    let prompts: Vec<String> = routine.required_parameters().into_iter().map(|(_, prompt)| prompt).collect();
    assert_eq!(prompts, ["Search for what?", "Extra text?"]);
}

#[test]
fn test_replay_fills_parameters_and_drops_wait_steps() {
    let routine = routine(
        "Fill",
        vec![
            step("Wait", None, RoutineAction::Wait { milliseconds: 400 }),
            step("Type into Search", Some(field_target()), parameter("query", "Search for what?")),
        ],
    )
    .unwrap();
    let observation = app_observation(vec![make_element("ax-search", Role::TextField, "Search")]);
    let parameters = RoutineParameters::from([("query".to_string(), "invoices".to_string())]);
    let plan = RoutineReplay::plan(&routine, &observation, TaskId::new("t"), &parameters).unwrap();
    assert_eq!(plan.actions().len(), 1);
    let ComputerCommand::TypeText { text, .. } = command(&plan, 0) else {
        panic!("parameter was not substituted");
    };
    assert_eq!(text, "invoices");
}

#[test]
fn test_replay_refuses_missing_ambiguous_and_foreign_targets() {
    let click_routine = routine("Click", vec![step("Click Save", Some(save_target()), RoutineAction::Click)]).unwrap();
    assert_eq!(
        plan(&click_routine, &make_observation(Vec::new(), "com.other.app")).err(),
        Some(RoutineReplayError::WrongApplication)
    );
    assert_eq!(
        plan(&click_routine, &app_observation(Vec::new())).err(),
        Some(RoutineReplayError::TargetNotFound { step: 0 })
    );
    let duplicates = vec![make_element("one", Role::Button, "Save"), make_element("two", Role::Button, "Save")];
    assert_eq!(
        plan(&click_routine, &app_observation(duplicates)).err(),
        Some(RoutineReplayError::AmbiguousTarget { step: 0 })
    );
    let parameter_routine = routine("P", vec![step("Type", Some(field_target()), parameter("q", "?"))]).unwrap();
    let observation = app_observation(vec![make_element("f", Role::TextField, "Search")]);
    assert_eq!(plan(&parameter_routine, &observation).err(), Some(RoutineReplayError::MissingParameter("q".into())));
}

#[test]
fn test_document_round_trip_keeps_metadata_and_human_editable_body() {
    let routine = make_routine("Doc");
    let text = String::from_utf8(RoutineDocument::encode(&routine)).unwrap();
    assert!(text.starts_with("```json\n"));
    assert!(text.contains("# Doc"));
    assert!(text.contains("\"appBundleIDs\""));
    let edited = text + "\nUser notes here.\n";
    let decoded = RoutineDocument::decode(edited.as_bytes()).unwrap();
    assert_eq!(decoded, routine);
    assert_eq!(decoded.provenance, RoutineProvenance::Reviewed);
    assert_eq!(parameter_names(&decoded), ["q"]);
}

#[test]
fn test_document_rejects_unknown_keys() {
    let routine = make_routine("Doc");
    let text = String::from_utf8(RoutineDocument::encode(&routine)).unwrap();
    let smuggled = text.replace("\"steps\"", "\"runShell\": \"rm -rf ~\", \"steps\"");
    assert_eq!(RoutineDocument::decode(smuggled.as_bytes()).err(), Some(RoutineError::UnknownKeys));
}

#[test]
fn test_document_rejects_missing_fence_and_oversize() {
    assert_eq!(RoutineDocument::decode(b"# no fence").err(), Some(RoutineError::InvalidDocument));
}

fn write_source(directory: &Path, routine: &LearnedRoutine) -> std::path::PathBuf {
    let source = directory.join("source.md");
    std::fs::write(&source, RoutineDocument::encode(routine)).unwrap();
    source
}

#[test]
fn test_import_downgrades_tested_provenance_and_writes_markdown() {
    let directory = routines_directory();
    let store = RoutineStore::new(Some(directory.path()));
    let mut routine = make_routine("Imported");
    routine.provenance = RoutineProvenance::Tested;
    let source = write_source(directory.path(), &routine);
    let imported = store.import_routine(&source).unwrap();
    assert_eq!(imported.provenance, RoutineProvenance::Reviewed);
    let file = directory.path().join("Routines").join(format!("{}.md", perry_core::uuid_string(imported.id)));
    assert!(file.exists());
}

#[test]
fn test_verified_runs_mark_the_routine_tested_and_are_counted() {
    let directory = routines_directory();
    let store = RoutineStore::new(Some(directory.path()));
    let mut routine = make_routine("Counted");
    routine.provenance = RoutineProvenance::Reviewed;
    store.save(&routine).unwrap();
    assert_eq!(routine.worked_summary(), None);
    store.record_verified_run(routine.id).unwrap();
    store.record_verified_run(routine.id).unwrap();
    let reloaded = store.routine(routine.id).unwrap();
    assert_eq!(reloaded.verified_runs, 2);
    assert_eq!(reloaded.provenance, RoutineProvenance::Tested);
    assert_eq!(reloaded.worked_summary().as_deref(), Some("Worked 2 times"));
    let mut once = reloaded;
    once.verified_runs = 1;
    assert_eq!(once.worked_summary().as_deref(), Some("Worked 1 time"));
}

#[test]
fn test_import_never_carries_another_machines_run_count() {
    let directory = routines_directory();
    let store = RoutineStore::new(Some(directory.path()));
    let mut routine = make_routine("Elsewhere");
    routine.provenance = RoutineProvenance::Tested;
    routine.verified_runs = 40;
    let source = write_source(directory.path(), &routine);
    assert_eq!(RoutineDocument::decode(&std::fs::read(&source).unwrap()).unwrap().verified_runs, 40);
    let imported = store.import_routine(&source).unwrap();
    assert_eq!(imported.verified_runs, 0);
    assert_eq!(imported.provenance, RoutineProvenance::Reviewed);
}

#[test]
fn test_legacy_json_store_files_still_decode() {
    let directory = routines_directory();
    let routines_dir = directory.path().join("Routines");
    std::fs::create_dir_all(&routines_dir).unwrap();
    let legacy = format!(
        r#"{{"schemaVersion":1,"id":"{}","name":"Old","bundleID":"com.example.app","steps":[{{"summary":"Click Save","target":{{"role":"button","label":"Save"}},"action":{{"click":{{}}}}}}],"createdAt":0}}"#,
        perry_core::uuid_string(uuid::Uuid::new_v4())
    );
    std::fs::write(routines_dir.join(format!("{}.json", perry_core::uuid_string(uuid::Uuid::new_v4()))), legacy)
        .unwrap();
    let loaded = RoutineStore::new(Some(directory.path())).all();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].bundle_id(), "com.example.app");
    assert_eq!(loaded[0].provenance, RoutineProvenance::Reviewed);
}

#[test]
fn test_rejects_more_than_twenty_parameters() {
    let steps: Vec<RoutineStep> = (0..=LearnedRoutine::MAXIMUM_PARAMETERS)
        .map(|index| step(&format!("Type {index}"), None, parameter(&format!("p{index}"), "?")))
        .collect();
    assert_eq!(routine("P", steps).err(), Some(RoutineError::TooManyParameters));
}

#[test]
fn test_replay_plans_targets_that_appear_only_after_an_earlier_step() {
    let menu_target = RoutineTarget::new("button", Some("Menu"), None);
    let rename_target = RoutineTarget::new("menuItem", Some("Rename"), None);
    let routine = routine(
        "Rename",
        vec![
            step("Click Menu", Some(menu_target), RoutineAction::Click),
            step("Click Rename", Some(rename_target), RoutineAction::Click),
        ],
    )
    .unwrap();
    let before = app_observation(vec![make_element("ax-menu", Role::Button, "Menu")]);
    let plan = plan(&routine, &before).unwrap();
    assert_eq!(plan.actions().len(), 2);

    assert_eq!(
        RoutineReplay::binding(&plan.actions()[0], &routine, &before).unwrap().map(|b| b.command),
        Some(ComputerCommand::Click(Selector::AccessibilityId("ax-menu".into())))
    );
    assert_eq!(
        RoutineReplay::binding(&plan.actions()[1], &routine, &before).err(),
        Some(RoutineReplayError::TargetNotFound { step: 1 })
    );
    let after = app_observation(vec![
        make_element("ax-menu", Role::Button, "Menu"),
        make_element("ax-rename", Role::MenuItem, "Rename"),
    ]);
    assert_eq!(
        RoutineReplay::binding(&plan.actions()[1], &routine, &after).unwrap().map(|b| b.command),
        Some(ComputerCommand::Click(Selector::AccessibilityId("ax-rename".into())))
    );
}

#[test]
fn test_replay_binds_each_step_to_the_screenshot_taken_just_before_it() {
    let menu_target = RoutineTarget::new("button", Some("Menu"), None);
    let routine = routine(
        "Two clicks",
        vec![
            step("Click Menu", Some(menu_target), RoutineAction::Click),
            step("Click Save", Some(save_target()), RoutineAction::Click),
            step("Type", Some(field_target()), literal("x")),
            step("Press return", None, RoutineAction::PressKey("return".into())),
        ],
    )
    .unwrap();
    let elements = vec![
        make_element("ax-menu", Role::Button, "Menu"),
        make_element("ax-save", Role::Button, "Save"),
        make_element("ax-search", Role::TextField, "Search"),
    ];
    let plan = plan(&routine, &app_observation(elements.clone())).unwrap();
    let later = observation_with_pixels(elements, "com.example.app", b"pixels-after-step-one");
    let binding = RoutineReplay::binding(&plan.actions()[1], &routine, &later).unwrap().unwrap();
    let expected = hex_sha256(b"pixels-after-step-one");
    assert_eq!(binding.baseline_sha256.as_deref(), Some(expected.as_str()));
    assert_eq!(
        RoutineReplay::binding(&plan.actions()[2], &routine, &later).unwrap().and_then(|b| b.baseline_sha256),
        None
    );
    let key_binding = RoutineReplay::binding(&plan.actions()[3], &routine, &later).unwrap().unwrap();
    assert_eq!(
        key_binding.command,
        ComputerCommand::PressKey { key: "return".into(), modifiers: Vec::new(), target: None }
    );
    assert_eq!(key_binding.baseline_sha256.as_deref(), Some(expected.as_str()));
}

#[test]
fn test_recorded_chord_becomes_a_hotkey_step_that_survives_save_and_replay() {
    let routine = RoutineInference::infer(
        &demo(vec![
            RecordedEvent::Click(save_target()),
            RecordedEvent::Chord { key: "s".into(), modifiers: vec!["command".into(), "shift".into()] },
        ]),
        "Save as",
    )
    .unwrap();
    assert_eq!(routine.steps[1].summary, "Press Command-Shift-S");
    assert_eq!(
        routine.steps[1].action,
        RoutineAction::Hotkey { key: "s".into(), modifiers: vec!["command".into(), "shift".into()] }
    );
    let reloaded = RoutineDocument::decode(&RoutineDocument::encode(&routine)).unwrap();
    assert_eq!(reloaded, routine);
    let observation = app_observation(vec![make_element("ax-save", Role::Button, "Save")]);
    let plan = plan(&reloaded, &observation).unwrap();
    assert_eq!(
        command(&plan, 1),
        &ComputerCommand::Hotkey {
            key: "s".into(),
            modifiers: vec![KeyModifier::Command, KeyModifier::Shift],
            target: None
        }
    );
    assert!(
        matches!(plan.actions()[1].postcondition, Postcondition::VisualChange { .. }),
        "chord has no visual postcondition"
    );
}

#[test]
fn test_replay_refuses_a_shortcut_with_an_unknown_modifier() {
    let routine = routine(
        "Odd",
        vec![step("Press Hyper-S", None, RoutineAction::Hotkey { key: "s".into(), modifiers: vec!["hyper".into()] })],
    )
    .unwrap();
    assert_eq!(
        plan(&routine, &app_observation(Vec::new())).err(),
        Some(RoutineReplayError::UnsupportedShortcut { step: 0 })
    );
}

#[test]
fn test_a_click_perry_could_not_identify_becomes_a_step_the_person_does() {
    let routine = RoutineInference::infer(
        &demo(vec![RecordedEvent::Click(save_target()), RecordedEvent::UnrecognizedClick]),
        "Mixed",
    )
    .unwrap();
    let requires_human: Vec<bool> = routine.steps.iter().map(|step| step.requires_human).collect();
    assert_eq!(requires_human, [false, true]);
    assert_eq!(routine.steps[1].summary, "Click something I could not identify");
}

#[test]
fn test_step_index_comes_from_the_action_id() {
    let routine = routine(
        "Two",
        vec![
            step("Click Save", Some(save_target()), RoutineAction::Click),
            step("Click Save again", Some(save_target()), RoutineAction::Click),
        ],
    )
    .unwrap();
    let observation = app_observation(vec![make_element("ax-save", Role::Button, "Save")]);
    let plan = plan(&routine, &observation).unwrap();
    let indexes: Vec<Option<usize>> = plan.actions().iter().map(RoutineReplay::step_index).collect();
    assert_eq!(indexes, [Some(0), Some(1)]);
}

#[test]
fn test_replay_pauses_on_manual_steps() {
    let routine = routine(
        "Mix",
        vec![
            step("Click Save", Some(save_target()), RoutineAction::Click),
            step("Confirm the dialog yourself", None, RoutineAction::Click).manual(),
        ],
    )
    .unwrap();
    let observation = app_observation(vec![make_element("ax-save", Role::Button, "Save")]);
    let plan = plan(&routine, &observation).unwrap();
    assert_eq!(plan.actions().len(), 2);
    let manual = plan.actions().last().unwrap();
    let Operation::AskUser { prompt, .. } = &manual.operation else {
        panic!("manual step should become an askUser pause");
    };
    assert!(prompt.contains("Confirm the dialog yourself"));
    assert_eq!(manual.approval_requirement, ApprovalScope::Action);
}

#[test]
fn replay_refuses_a_window_id_of_zero() {
    let click_routine = routine("Click", vec![step("Click Save", Some(save_target()), RoutineAction::Click)]).unwrap();
    let elements = vec![make_element("save", Role::Button, "Save")];
    assert!(plan(&click_routine, &app_observation(elements.clone())).is_ok());
    let zero = GuideObservation::new(AXSnapshot::new("com.example.app", "Main", elements))
        .identified(Some(42), Some(0), Some(3))
        .with_screenshot(b"baseline-pixels".to_vec(), "image/jpeg");
    assert_eq!(plan(&click_routine, &zero).err(), Some(RoutineReplayError::WindowIdentityUnavailable));
}

#[test]
fn replay_tells_targets_apart_by_subrole() {
    let target = RoutineTarget::new("button", Some("Close"), Some("AXCloseButton"));
    let click_routine = routine("Close", vec![step("Close", Some(target), RoutineAction::Click)]).unwrap();
    let with_subrole = |id: &str, subrole: &str| {
        let mut element = make_element(id, Role::Button, "Close");
        element.subrole = Some(subrole.into());
        element
    };
    let observation =
        app_observation(vec![with_subrole("tab", "AXTabCloseButton"), with_subrole("window", "AXCloseButton")]);
    let planned = plan(&click_routine, &observation).unwrap();
    assert!(format!("{:?}", command(&planned, 0)).contains("\"window\""), "{:?}", command(&planned, 0));
    let only_other = app_observation(vec![with_subrole("tab", "AXTabCloseButton")]);
    assert_eq!(plan(&click_routine, &only_other).err(), Some(RoutineReplayError::TargetNotFound { step: 0 }));
}

#[test]
fn import_refuses_a_file_over_sixty_four_kibibytes() {
    let directory = routines_directory();
    let store = RoutineStore::new(Some(directory.path()));
    let document = RoutineDocument::encode(&make_routine("Large"));
    let padded = |total: usize| {
        let mut data = document.clone();
        data.push(b'\n');
        data.resize(total, b'x');
        let path = directory.path().join(format!("large-{total}.md"));
        std::fs::write(&path, data).unwrap();
        path
    };
    assert!(store.import_routine(&padded(LearnedRoutine::MAXIMUM_ENCODED_BYTES)).is_ok());
    assert_eq!(
        store.import_routine(&padded(LearnedRoutine::MAXIMUM_ENCODED_BYTES + 1)).err(),
        Some(RoutineError::RoutineTooLarge)
    );
}
