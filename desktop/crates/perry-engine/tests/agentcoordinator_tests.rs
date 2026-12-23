//! E10's twins of four `AgentCoordinatorTests` that need Home, suggestions or the
//! scheduler. The file name normalizes to the Swift class name, which
//! `scripts/test-parity.sh` matches; E3 owns `agent_coordinator_tests.rs`.

mod home_support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{Local, TimeZone};
use futures::FutureExt;
use home_support::{TempDir, collect, coordinator, main_actor, store, suspended};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::perrys::perry_store::{Calendar, DISTANT_PAST, Perry, PerryStore, RoutineSchedule, ScheduleKind};
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::integration_tools::{IntegrationBackend, IntegrationOperation, IntegrationService};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_contract::state::home::{PendingQuestion, Selection};
use perry_core::date::Date;
use perry_engine::agent::coordinator::{AgentCoordinator, ProviderSource, RunKind, SpatialContext};
use perry_engine::agent::observations::AgentObservationStore;
use perry_engine::agent::tools::draw::{DrawTools, OverlayEdit};
use perry_engine::home::controller::HomeController;
use perry_engine::home::scheduler::PerrySchedulerController;
use perry_engine::home::suggestions::SuggestionController;
use perry_engine::preferences::{SUGGESTIONS_ENABLED, SUGGESTIONS_PENDING};
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::testing::focus_mode::FixedFocusMode;
use perry_platform::testing::session_monitor::ScriptedSessionMonitor;
use tokio::sync::Notify;
use uuid::Uuid;

fn reaching(reached: &Rc<Cell<bool>>) -> ProviderSource {
    let reached = reached.clone();
    Rc::new(move |_| {
        reached.set(true);
        async { Err(BrainError::other("fixture")) }.boxed_local()
    })
}

struct SuspendedSuggestionBackend {
    entered: Arc<Notify>,
    released: Arc<Notify>,
}

#[async_trait]
impl IntegrationBackend for SuspendedSuggestionBackend {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError> {
        self.entered.notify_one();
        self.released.notified().await;
        Ok(vec![IntegrationService {
            id: "mail".into(),
            name: "Mail".into(),
            connected: true,
            write_enabled: false,
            operations: vec![IntegrationOperation::new("recent.mail", "list recent mail", false)],
        }])
    }
    async fn perform(&self, _service: &str, _operation: &str, _arguments: JsonValue) -> Result<JsonValue, BrainError> {
        Ok(JsonValue::Null)
    }
}

#[test]
fn test_stopped_suggestion_research_is_joined_before_erasure() {
    main_actor(async {
        let directory = TempDir::new();
        let defaults = Arc::new(MemoryDefaults::default());
        SUGGESTIONS_ENABLED.set(defaults.as_ref() as &dyn Defaults, true);
        let (entered, released) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let backend = Arc::new(SuspendedSuggestionBackend { entered: entered.clone(), released: released.clone() });
        let reached = Rc::new(Cell::new(false));
        let coordinator = coordinator(reaching(&reached), &store(directory.path()));
        let suggestions = SuggestionController::new(
            coordinator,
            backend,
            Rc::new(|| false),
            defaults.clone(),
            Arc::new(FixedFocusMode::default()),
            Calendar::Local,
            Rc::new(Date::now),
        );
        let day = Local::now().date_naive();
        let morning = Local.from_local_datetime(&day.and_hms_opt(9, 0, 0).unwrap()).earliest().unwrap();
        suggestions.start(Date::from_unix(morning.timestamp() as f64));
        tokio::time::timeout(Duration::from_secs(2), entered.notified()).await.expect("Integration discovery entered");
        suggestions.stop();
        let joined = Rc::new(Cell::new(false));
        let (joining, flag) = (suggestions.clone(), joined.clone());
        let join = tokio::task::spawn_local(async move {
            joining.join_all().await;
            flag.set(true);
        });
        tokio::task::yield_now().await;
        assert!(!joined.get());
        released.notify_one();
        join.await.unwrap();
        assert!(joined.get());
        assert!(!reached.get(), "Stopped suggestion research reached a provider");
        assert!(suggestions.cards().is_empty());
        assert!(SUGGESTIONS_PENDING.get(defaults.as_ref() as &dyn Defaults).is_none());
        for key in [SUGGESTIONS_ENABLED.key, SUGGESTIONS_PENDING.key] {
            defaults.remove(key);
        }
        suggestions.reload_cards();
        assert!(suggestions.cards().is_empty());
    });
}

#[test]
fn test_stopped_perry_schedule_finishes_its_record_before_erasure() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().join("perrys");
        let store_perrys = Arc::new(PerryStore::new(&root));
        let mut perry = Perry::new("Fixture", "Wait for cancellation", perry_core::uuid_string(Uuid::new_v4()));
        perry.schedule = Some(RoutineSchedule::new(ScheduleKind::Once(Date::from_reference(DISTANT_PAST))));
        std::fs::write(
            root.join(format!("{}.json", perry_core::uuid_string(perry.id))),
            serde_json::to_vec(&perry).unwrap(),
        )
        .unwrap();
        let entered = Rc::new(Notify::new());
        let coordinator = coordinator(suspended(entered.clone()), &store(&root.join("Threads")));
        let scheduler = PerrySchedulerController::new(
            store_perrys.clone(),
            coordinator.clone(),
            Rc::new(|| false),
            Arc::new(ScriptedSessionMonitor::default()),
            Rc::new(Date::now),
            Calendar::Local,
        );
        scheduler.start();
        scheduler.tick(Date::now(), true, true).await;
        tokio::time::timeout(Duration::from_secs(2), entered.notified()).await.expect("Scheduled provider started");
        scheduler.stop();
        coordinator.close_admission();
        coordinator.join_all().await;
        scheduler.join_all().await;
        let updated = store_perrys.list();
        assert!(
            updated.first().and_then(|perry| perry.schedule.as_ref()).and_then(|schedule| schedule.last_run).is_some()
        );
        std::fs::remove_dir_all(&root).unwrap();
        tokio::task::yield_now().await;
        assert!(!root.exists());
    });
}

#[test]
fn test_busy_spoken_run_keeps_requested_identity_when_home_selection_changes() {
    main_actor(async {
        let directory = TempDir::new();
        let reached = Rc::new(Cell::new(false));
        let coordinator = coordinator(reaching(&reached), &store(directory.path()));
        let home = HomeController::new();
        home.set_thread_store(Some(Arc::new(ThreadStore::new(directory.path()))));
        let requested = Uuid::new_v4();
        let selected = Uuid::new_v4();
        home.model().update(|state| state.sidebar_selection = Some(Selection::Thread { id: selected }));
        home.model().set_pending_question(
            requested,
            Some(PendingQuestion { text: "Original request".into(), turn_index: 0, input_id: None }),
        );
        let observation = GuideObservation::new(AXSnapshot::new("fixture.app", "Fixture", Vec::new()));
        let input = home.accept_input("Follow up", Some(requested), None, None);
        let run = home.run_spoken_turn(input, Some(SpatialContext::new(observation, Vec::new(), None)), &coordinator);
        assert_eq!(run.thread_id, requested);
        let events = collect(run.events).await;
        assert!(
            matches!(events.last(), Some(AgentLoopEvent::Finished(AgentFinish::Failed(_)))),
            "Expected busy outcome"
        );
        assert!(!reached.get(), "Busy run dispatched a provider");
        assert_eq!(home.model().state().sidebar_selection, Some(Selection::Thread { id: requested }));
        assert_eq!(
            home.model().pending_question(requested).map(|question| question.text),
            Some("Original request".into())
        );
    });
}

#[test]
#[ignore = "uses the signed-in ChatGPT account; set PERRY_LIVE_CHATGPT_TESTS=1 and PERRY_LIVE_CODEX_RESOURCES"]
fn test_live_chat_gpt_spatial_turn_and_text_follow_up() {
    use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
    use perry_brain::codex::provider::CodexAppServerProvider;

    if std::env::var("PERRY_LIVE_CHATGPT_TESTS").as_deref() != Ok("1") {
        return;
    }
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path();
        let resources =
            std::path::PathBuf::from(std::env::var_os("PERRY_LIVE_CODEX_RESOURCES").expect("Codex resources"));
        let runtime = resources.join("CodexRuntime/bin").join(if cfg!(windows) { "codex.exe" } else { "codex" });
        assert!(runtime.is_file());
        let codex_home = std::env::var_os("PERRY_LIVE_CODEX_HOME").map(std::path::PathBuf::from).expect("Codex home");
        let process =
            CodexAppServerProcess::new(CodexAppServerConfiguration::new(&runtime, codex_home, root.join("runtime")));
        let provider: Arc<dyn perry_brain::model_types::ModelProvider> =
            Arc::new(CodexAppServerProvider::new(process.clone()));
        let threads = Arc::new(ThreadStore::new(root.join("threads")));
        let observations = Arc::new(AgentObservationStore::default());
        let (overlay, mut marks) = tokio::sync::mpsc::unbounded_channel();
        let coordinator = AgentCoordinator::builder(
            home_support::source(provider),
            Arc::new(PerryToolHost::new(DrawTools { overlay, observations: observations.clone() }.executors())),
            threads.clone(),
            Arc::new(ToolConsentStore::new(None)),
        )
        .observations(observations)
        .build();
        let home = HomeController::new();
        home.set_thread_store(Some(threads));
        home.model().update(|state| state.new_conversation_draft = "Preserve my separate draft".into());
        let observation = GuideObservation::new(AXSnapshot::new(
            "com.example.fixture",
            "Synthetic fixture",
            vec![AXElement::new(
                "project",
                Role::Button,
                Some("Orchid-73"),
                AXElementFrame::new(100.0, 100.0, 120.0, 30.0),
                true,
            )],
        ));
        let input = home.accept_input(
            "This is a synthetic test fixture. Our project is Orchid-73. Use the ring tool exactly once on e1, then say the project name. Do not inspect any application.",
            None,
            None,
            None,
        );
        let first = collect(
            home.run_spoken_turn(input, Some(SpatialContext::new(observation, Vec::new(), None)), &coordinator).events,
        )
        .await;
        let Some(Selection::Thread { id }) = home.model().state().sidebar_selection.clone() else {
            process.terminate().await;
            panic!("Missing shared conversation");
        };
        assert_eq!(first.last(), Some(&AgentLoopEvent::Finished(AgentFinish::Completed)));
        let calls: Vec<_> = first
            .iter()
            .filter_map(|event| match event {
                AgentLoopEvent::ToolCallStarted(call) => Some(call.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "ring");
        assert_eq!(calls[0].arguments.get("elementID"), Some(&JsonValue::string("e1")));
        let mut drawn = 0;
        while let Ok(edit) = marks.try_recv() {
            if matches!(edit, OverlayEdit::Append(_)) {
                drawn += 1;
            }
        }
        assert_eq!(drawn, 1);
        assert_eq!(home.model().state().threads().first().map(|thread| thread.id), Some(id));
        assert_eq!(home.model().state().new_conversation_draft, "Preserve my separate draft");
        let second = collect(coordinator.run(
            id,
            "What was our project called? Answer with its name only; do not use tools.",
            RunKind::Chat,
            Uuid::new_v4(),
            None,
            None,
        ))
        .await;
        assert_eq!(second.last(), Some(&AgentLoopEvent::Finished(AgentFinish::Completed)));
        let saved = ThreadStore::new(root.join("threads")).thread(id).unwrap();
        assert_eq!(saved.turns.len(), 2);
        assert!(saved.turns.last().is_some_and(|turn| turn.answer.contains("Orchid-73")));
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
        process.terminate().await;
    });
}
