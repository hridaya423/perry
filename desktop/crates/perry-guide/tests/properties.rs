use std::path::Path;

use perry_core::Date;
use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_core::trust_guard::TrustTier;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Point, Role};
use perry_guide::click_advance_matcher::{ClickAdvanceMatcher, ClickOutcome};
use perry_guide::codable::{compact, decode_data, pretty_sorted};
use perry_guide::guide_plan::{AXGuidePlanner, GuideObservation, GuideStep, Postcondition, Target};
use perry_guide::guide_support::{GuideIntentParser, Intent};
use perry_guide::intent_card::IntentCard;
use perry_guide::learned_routine::{
    LearnedRoutine, RoutineAction, RoutineDocument, RoutineFields, RoutineStep, RoutineTarget, RoutineText,
};
use perry_guide::memory_store::{Category, MemoryRecord};
use perry_guide::runtime_ladder::RuntimeGuidePlanner;
use perry_guide::task_record::TaskRecord;
use perry_guide::task_store::PersistedTaskStore;
use perry_guide::wake_word_gate::WakeWordGate;
use perry_guide::workspace_journal::{Attempt, CompletedAction, WorkspaceActionJournal, WorkspaceExecutionJournal};
use perry_runtimes::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition as PlanPostcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt};
use proptest::prelude::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn quarter_date() -> impl Strategy<Value = Date> {
    (-4_000_000_000i64..4_000_000_000i64).prop_map(|quarters| Date::from_reference(quarters as f64 / 4.0))
}

fn uuid() -> impl Strategy<Value = Uuid> {
    any::<u128>().prop_map(Uuid::from_u128)
}

fn words() -> impl Strategy<Value = String> {
    "[a-z0-9]{1,8}( [a-z0-9]{1,8}){0,4}"
}

fn frame() -> impl Strategy<Value = AXElementFrame> {
    (-8000i32..8000, -8000i32..8000, 1i32..8000, 1i32..8000)
        .prop_map(|(x, y, w, h)| AXElementFrame::new(x as f64 / 4.0, y as f64 / 4.0, w as f64 / 4.0, h as f64 / 4.0))
}

fn role() -> impl Strategy<Value = Role> {
    prop_oneof![
        Just(Role::Button),
        Just(Role::TextField),
        Just(Role::StaticText),
        Just(Role::Menu),
        Just(Role::MenuItem),
        Just(Role::Other),
    ]
}

fn element() -> impl Strategy<Value = AXElement> {
    (
        "[a-z0-9:-]{1,12}",
        role(),
        proptest::option::of("\\PC{0,30}"),
        frame(),
        any::<bool>(),
        proptest::option::of("\\PC{0,30}"),
    )
        .prop_map(|(id, role, label, frame, actionable, value)| {
            AXElement::new(id, role, label.as_deref(), frame, actionable)
                .with_value(value.as_deref(), AXSensitivity::Ordinary)
        })
}

proptest! {
    #[test]
    fn intent_parser_never_panics(input in "\\PC{0,80}") {
        let _ = GuideIntentParser::parse(&input);
    }

    #[test]
    fn intent_parser_extracts_goals_after_triggers(goal in "[a-z][a-z ]{0,20}[a-z]", upper in any::<bool>()) {
        let guide = if upper { "TEACH ME" } else { "teach me" };
        prop_assert_eq!(GuideIntentParser::parse(&format!("{guide} {goal}")), Intent::Guide { goal: goal.clone() });
        prop_assert_eq!(GuideIntentParser::parse(&format!("  take over: {goal}  ")), Intent::DoTask { goal: goal.clone() });
        prop_assert_eq!(GuideIntentParser::parse(&format!("paint it all {goal}")), Intent::ShowEverything { goal });
    }

    #[test]
    fn intent_parser_ignores_text_without_a_trigger(input in "x\\PC{0,60}") {
        prop_assert_eq!(GuideIntentParser::parse(&input), Intent::NotAGuideRequest);
    }

    #[test]
    fn wake_word_normalization_is_idempotent(input in "\\PC{0,80}") {
        let once = WakeWordGate::normalized(&input);
        prop_assert_eq!(WakeWordGate::normalized(&once), once);
    }

    #[test]
    fn wake_word_gate_returns_the_command_after_the_phrase(command in words(), punctuation in "[,.!? ]{1,3}") {
        let gate = WakeWordGate::enabled(true);
        let transcript = format!("Hey{punctuation}Perry{punctuation}{command}");
        prop_assert_eq!(gate.match_in_transcript(&transcript), Some(command.clone()));
        prop_assert_eq!(WakeWordGate::enabled(false).match_in_transcript(&transcript), None);
        prop_assert_eq!(gate.match_in_transcript(&format!("x {transcript}")), None);
    }

    #[test]
    fn planner_parsers_never_panic(input in "\\PC{0,200}") {
        let observation = GuideObservation::new(AXSnapshot::new("x", "W", Vec::new()));
        let _ = RuntimeGuidePlanner::strict_json_object(&input);
        let _ = RuntimeGuidePlanner::parse_next_step(&input, &observation);
        let _ = RuntimeGuidePlanner::parse_path(&input, &observation);
    }

    #[test]
    fn strict_json_object_reads_any_string_field(text in "\\PC{0,80}", prefix in "[ \\n]{0,3}") {
        let input = format!("{prefix}{}", json!({"k": text}));
        let object = RuntimeGuidePlanner::strict_json_object(&input).unwrap();
        prop_assert_eq!(object.get("k"), Some(&Value::String(text)));
    }

    #[test]
    fn goal_words_are_lowercase_and_nonempty(goal in "\\PC{0,60}") {
        for word in AXGuidePlanner::goal_words(&goal) {
            prop_assert!(!word.is_empty());
            prop_assert_eq!(word.to_lowercase(), word);
        }
    }

    #[test]
    fn click_matcher_hits_inside_and_misses_far_away(
        frame in frame(),
        tolerance in 0u8..40,
        fx in 0.01f64..0.99,
        fy in 0.01f64..0.99,
        away in 1.0f64..500.0,
    ) {
        let element = AXElement::new("e", Role::Button, Some("E"), frame, true);
        let matcher = ClickAdvanceMatcher::new(f64::from(tolerance));
        let target = Target::ax("e");
        let hit = ClickOutcome::Hit { stable_id: "e".into() };
        let center = Point::new(frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        prop_assert_eq!(matcher.outcome(center, Some(&target), std::slice::from_ref(&element)), hit.clone());
        let inside = Point::new(frame.x + fx * frame.width, frame.y + fy * frame.height);
        if frame.width >= 24.0 && frame.height >= 24.0 {
            prop_assert_eq!(matcher.outcome(inside, Some(&target), std::slice::from_ref(&element)), hit);
        }
        let reach = f64::from(tolerance) + 24.0 + away;
        let outside = Point::new(frame.x - reach, frame.y + frame.height / 2.0);
        prop_assert_eq!(matcher.outcome(outside, Some(&target), std::slice::from_ref(&element)), ClickOutcome::Miss);
        prop_assert_eq!(matcher.outcome(inside, Some(&Target::ax("other")), &[element]), ClickOutcome::Miss);
    }

    #[test]
    fn ax_snapshots_round_trip(
        bundle in "[a-z]{1,8}\\.[a-z]{1,8}",
        title in "\\PC{0,40}",
        elements in proptest::collection::vec(element(), 0..6),
        date in quarter_date(),
    ) {
        let snapshot = AXSnapshot::captured(bundle, title, elements, date);
        prop_assert_eq!(decode_data::<AXSnapshot>(&compact(&snapshot.to_json())).unwrap(), snapshot);
    }

    #[test]
    fn guide_steps_round_trip(
        instruction in "[^\\s]\\PC{0,40}",
        target in "[a-z0-9:-]{1,12}",
        wait in any::<bool>(),
        opens in any::<bool>(),
        id in uuid(),
        post in proptest::option::of("[a-z0-9]{1,8}"),
    ) {
        let mut step = GuideStep::new(instruction, Target::ax(target)).with_wait(wait).with_opens_window(opens).with_id(id);
        if let Some(label) = post {
            step = step.with_postcondition(Postcondition::exists(&label));
        }
        prop_assert_eq!(decode_data::<GuideStep>(&compact(&step.to_json())).unwrap(), step);
    }

    #[test]
    fn intent_cards_round_trip(
        title in "\\PC{1,40}",
        summary in "\\PC{0,40}",
        tier in prop_oneof![Just(TrustTier::Green), Just(TrustTier::Yellow), Just(TrustTier::Orange), Just(TrustTier::Red)],
        detail in proptest::option::of("\\PC{0,40}"),
        reversible in proptest::option::of(any::<bool>()),
        id in uuid(),
        date in quarter_date(),
    ) {
        let mut card = IntentCard::new(title, tier, summary);
        card.id = id;
        card.detail = detail;
        card.reversible = reversible;
        card.created_at = date;
        prop_assert_eq!(decode_data::<IntentCard>(&compact(&card.to_json())).unwrap(), card);
    }

    #[test]
    fn memory_records_round_trip(
        category in prop_oneof![Just(Category::Preference), Just(Category::AboutYou), Just(Category::PastSession), Just(Category::AppWorkflow)],
        summary in "\\PC{1,60}",
        app in proptest::option::of("[a-z]{1,8}\\.[a-z]{1,8}"),
        subject in proptest::option::of("\\PC{1,20}"),
        id in uuid(),
        created in quarter_date(),
        expires in proptest::option::of(quarter_date()),
    ) {
        let mut record = MemoryRecord::new(category, summary).with_id(id).with_created_at(created);
        if let Some(app) = app { record = record.with_app(app); }
        if let Some(subject) = subject { record = record.with_subject(subject); }
        if let Some(expires) = expires { record = record.with_expires_at(expires); }
        prop_assert_eq!(decode_data::<MemoryRecord>(&compact(&record.to_json())).unwrap(), record);
    }

    #[test]
    fn routine_documents_round_trip(
        name in "[A-Za-z][A-Za-z0-9 \"é\\\\/]{0,30}",
        bundle in "[a-z]{1,8}\\.[a-z]{1,8}",
        steps in proptest::collection::vec(routine_step(), 1..6),
        id in uuid(),
        revision in 1i64..100,
        created in quarter_date(),
    ) {
        let mut fields = RoutineFields::new(name, vec![bundle], steps);
        fields.id = id;
        fields.revision = revision;
        fields.created_at = created;
        let routine = LearnedRoutine::create(fields).unwrap();
        prop_assert_eq!(RoutineDocument::decode(&RoutineDocument::encode(&routine)).unwrap(), routine.clone());
        prop_assert_eq!(LearnedRoutine::decode_json(&compact(&routine.to_json())).unwrap(), routine);
    }

    #[test]
    fn task_stores_round_trip(
        goal in "[!-~é🍐][ -~é🍐]{0,40}",
        contents in "[ -~é🍐\\r\\n\\t]{0,40}",
        plan_id in uuid(),
        thread in uuid(),
    ) {
        let plan = write_plan(plan_id, &goal, &contents);
        let agent = TaskRecord::new_agent(perry_guide::task_plan::AgentTaskPlan::new(goal, thread), TaskId::new("task-agent"));
        let store = PersistedTaskStore::new(vec![TaskRecord::new_executable(plan), agent]);
        let bytes = pretty_sorted(&store.to_json().unwrap());
        let decoded = PersistedTaskStore::decode(&bytes).unwrap();
        decoded.validated_records(Some(8)).unwrap();
        prop_assert_eq!(pretty_sorted(&decoded.to_json().unwrap()), bytes);
    }

    #[test]
    fn workspace_journals_round_trip(
        goal in "[!-~é][ -~é]{0,40}",
        contents in "[ -~é\\r\\n]{0,40}",
        plan_id in uuid(),
        issued in quarter_date(),
        path in "[a-z]{1,8}(/[a-z]{1,8}){0,2}",
        bytes in 0i64..10_000,
    ) {
        let plan = write_plan(plan_id, &goal, &contents);
        let grant = ExecutionApprovalGrant::issue(&plan, GrantScope::Action(ActionId::new("write")), issued, None).unwrap();
        let attempt = Attempt::new(0, grant.clone());
        let receipt = WorkspaceFileExecutionReceipt::new(
            plan.plan_id(),
            ActionId::new("write"),
            grant.plan_digest.clone(),
            WorkspaceFileExecutionEffect::CreatedFile { path, byte_count: bytes },
        );
        for journal in [
            WorkspaceActionJournal::Prepared(attempt.clone()),
            WorkspaceActionJournal::Dispatched(attempt.clone()),
            WorkspaceActionJournal::Verified(attempt.clone(), receipt.clone()),
        ] {
            let encoded = journal.to_json().unwrap();
            let decoded = WorkspaceActionJournal::decode(&serde_json::from_slice(&compact(&encoded)).unwrap()).unwrap();
            prop_assert_eq!(decoded.to_json().unwrap(), encoded);
        }
        let journal = WorkspaceExecutionJournal::new(vec![CompletedAction { attempt, receipt }], None);
        let encoded = journal.to_json().unwrap();
        let decoded = WorkspaceExecutionJournal::decode(&serde_json::from_slice(&compact(&encoded)).unwrap()).unwrap();
        prop_assert_eq!(decoded.to_json().unwrap(), encoded);
    }
}

fn routine_step() -> impl Strategy<Value = RoutineStep> {
    let action = prop_oneof![
        Just(RoutineAction::Click),
        Just(RoutineAction::DoubleClick),
        Just(RoutineAction::PressKey("return".into())),
        (0i64..5000).prop_map(|milliseconds| RoutineAction::Wait { milliseconds }),
        "[ -~é\\n]{1,20}".prop_map(|text| RoutineAction::TypeText(RoutineText::Literal(text))),
        ("[a-z]{1,8}", "[A-Za-z ?]{1,20}")
            .prop_map(|(name, prompt)| RoutineAction::TypeText(RoutineText::Parameter { name, prompt })),
    ];
    let target = proptest::option::of(
        ("[a-zA-Z]{1,10}", proptest::option::of("[ -~é]{1,20}"))
            .prop_map(|(role, label)| RoutineTarget::new(role, label.as_deref(), None)),
    );
    ("[A-Za-z][ -~é]{0,30}", target, action, any::<bool>()).prop_map(|(summary, target, action, manual)| {
        let step = RoutineStep::new(summary, target, action);
        if manual { step.manual() } else { step }
    })
}

fn write_plan(plan_id: Uuid, goal: &str, contents: &str) -> ExecutionPlan {
    let action = ExecutableAction::new(
        "write",
        "Create one.txt",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: FileUrl::from_native(Path::new(env!("CARGO_MANIFEST_DIR")), true),
            command: FileTransform::CreateUtf8File { path: "one.txt".into(), contents: contents.into() },
        },
        PlanPostcondition::FileContents(contents.into()),
    )
    .unwrap();
    ExecutionPlan::with_id(plan_id, TaskId::new("task-one"), goal, vec![action], [ExecutionScope::WorkspaceWrite])
        .unwrap()
}
