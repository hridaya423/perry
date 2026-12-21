mod home_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use chrono::{Local, TimeZone};
use home_support::{FixtureProvider, TempDir, answers, coordinator, home_with, main_actor, source, store};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::perrys::perry_store::Calendar;
use perry_brain::tools::agent_loop::AgentFinish;
use perry_brain::tools::integration_tools::{IntegrationBackend, IntegrationOperation, IntegrationService};
use perry_core::date::Date;
use perry_engine::home::suggestions::SuggestionController;
use perry_engine::preferences::SUGGESTIONS_ENABLED;
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::testing::focus_mode::FixedFocusMode;

#[derive(Default)]
struct CountingBackend {
    performed: AtomicUsize,
}

#[async_trait]
impl IntegrationBackend for CountingBackend {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError> {
        Ok(vec![IntegrationService {
            id: "mail".into(),
            name: "Mail".into(),
            connected: true,
            write_enabled: true,
            operations: vec![
                IntegrationOperation::new("recent.mail", "list recent mail", false),
                IntegrationOperation::new("send.mail", "send mail", true),
            ],
        }])
    }
    async fn perform(&self, _service: &str, _operation: &str, _arguments: JsonValue) -> Result<JsonValue, BrainError> {
        self.performed.fetch_add(1, Ordering::SeqCst);
        Ok(JsonValue::Null)
    }
}

fn nine_today() -> Date {
    let day = Local::now().date_naive();
    let local = Local.from_local_datetime(&day.and_hms_opt(9, 0, 0).unwrap()).earliest().unwrap();
    Date::from_unix(local.timestamp() as f64)
}

#[test]
fn test_a_suggestion_does_nothing_until_the_person_acts_on_it() {
    main_actor(async {
        let directory = TempDir::new();
        let threads = store(&directory.path().join("home"));
        let home = home_with(&threads);
        let sent: Rc<RefCell<Vec<String>>> = Rc::default();
        let recorded = sent.clone();
        home.set_answer_provider(answers(move |input, _, _| {
            recorded.borrow_mut().push(input.request.text.clone());
            async { AgentFinish::Completed }
        }));
        let provider = FixtureProvider::new(
            r#"[{"title": "Reply to Nadia", "body": "Send Nadia the signed contract.", "score": 0.9}]"#,
        );
        let backend = Arc::new(CountingBackend::default());
        let defaults = Arc::new(MemoryDefaults::default());
        SUGGESTIONS_ENABLED.set(defaults.as_ref() as &dyn Defaults, true);
        let suggestions = SuggestionController::new(
            coordinator(source(provider.clone()), &store(&directory.path().join("research"))),
            backend.clone(),
            Rc::new(|| false),
            defaults,
            Arc::new(FixedFocusMode::default()),
            Calendar::Local,
            Rc::new(nine_today),
        );
        let publishing = home.clone();
        suggestions.set_on_suggestions_changed(move |cards| publishing.update_suggestions(cards.to_vec()));
        home.set_suggestion_controller(Some(suggestions.clone()));

        suggestions.start(nine_today());
        suggestions.join_all().await;
        home.join_all().await;

        let card = home.model().state().suggestions.first().cloned().expect("a card is shown");
        assert_eq!(provider.requests().len(), 1, "only the research run reaches the provider");
        assert_eq!(backend.performed.load(Ordering::SeqCst), 0, "research must not perform a service operation");
        assert!(threads.list().is_empty(), "no conversation starts by itself");
        assert!(home.model().state().pending_questions().is_empty());
        assert!(sent.borrow().is_empty());

        home.model().on_suggestion_act(card.clone());
        home.join_all().await;
        assert_eq!(*sent.borrow(), [card.body.as_str()]);
        assert_eq!(threads.list().len(), 1);
        assert_eq!(backend.performed.load(Ordering::SeqCst), 0);
        suggestions.stop();
    });
}
