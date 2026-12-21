mod home_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use async_trait::async_trait;
use chrono::{Local, TimeZone};
use home_support::{FixtureProvider, TempDir, coordinator, last_user_text, main_actor, source, store};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::perrys::perry_store::Calendar;
use perry_brain::perrys::suggestion_engine::SuggestionCard;
use perry_brain::tools::integration_tools::{IntegrationBackend, IntegrationOperation, IntegrationService};
use perry_core::date::Date;
use perry_engine::home::suggestions::SuggestionController;
use perry_engine::preferences::{SUGGESTIONS_ENABLED, SUGGESTIONS_IGNORED_DAYS};
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::testing::focus_mode::FixedFocusMode;

struct StubBackend {
    listed_services: Vec<IntegrationService>,
}

fn connected_service() -> IntegrationService {
    IntegrationService {
        id: "mail".into(),
        name: "Mail".into(),
        connected: true,
        write_enabled: false,
        operations: vec![
            IntegrationOperation::new("recent.mail", "list recent mail", false),
            IntegrationOperation::new("send.mail", "send mail", true),
        ],
    }
}

#[async_trait]
impl IntegrationBackend for StubBackend {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError> {
        Ok(self.listed_services.clone())
    }
    async fn perform(&self, _service: &str, _operation: &str, _arguments: JsonValue) -> Result<JsonValue, BrainError> {
        Ok(JsonValue::Null)
    }
}

fn today_at(hour: u32) -> Date {
    let day = Local::now().date_naive();
    let local = Local.from_local_datetime(&day.and_hms_opt(hour, 0, 0).unwrap()).earliest().unwrap();
    Date::from_unix(local.timestamp() as f64)
}

struct Fixture {
    directory: TempDir,
    defaults: Arc<MemoryDefaults>,
}

impl Fixture {
    fn new() -> Self {
        Self { directory: TempDir::new(), defaults: Arc::new(MemoryDefaults::default()) }
    }

    fn controller(
        &self,
        provider: &Arc<FixtureProvider>,
        services: Vec<IntegrationService>,
        busy: bool,
    ) -> SuggestionController {
        self.controller_in_quiet_hours(provider, services, busy, false)
    }

    fn controller_in_quiet_hours(
        &self,
        provider: &Arc<FixtureProvider>,
        services: Vec<IntegrationService>,
        busy: bool,
        quiet: bool,
    ) -> SuggestionController {
        let coordinator = coordinator(source(provider.clone()), &store(&self.directory.path().join("threads")));
        SuggestionController::new(
            coordinator,
            Arc::new(StubBackend { listed_services: services }),
            Rc::new(move || busy),
            self.defaults.clone(),
            Arc::new(FixedFocusMode(AtomicBool::new(quiet))),
            Calendar::Local,
            Rc::new(Date::now),
        )
    }

    fn enable(&self) {
        SUGGESTIONS_ENABLED.set(self.defaults.as_ref() as &dyn Defaults, true);
    }
}

#[test]
fn test_generates_ranked_cards_from_connected_services() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new(
            r#"[{"title": "Replied late to Nadia", "body": "Her email sat 3 days — draft a reply.", "score": 0.8}]"#,
        );
        let controller = fixture.controller(&provider, vec![connected_service()], false);
        fixture.enable();
        let published: Rc<RefCell<Vec<Vec<SuggestionCard>>>> = Rc::default();
        let record = published.clone();
        controller.set_on_suggestions_changed(move |cards| record.borrow_mut().push(cards.to_vec()));

        controller.start(today_at(9));
        controller.join_all().await;

        assert_eq!(provider.requests().len(), 1);
        let prompt = last_user_text(&provider.requests()[0]).unwrap_or_default();
        assert!(prompt.contains("recent.mail"));
        assert!(!prompt.contains("send.mail"));

        let cards = controller.cards();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Replied late to Nadia");
        assert_eq!(cards[0].source_service_id.as_deref(), Some("mail"));
        assert!(published.borrow().iter().any(|cards| !cards.is_empty()));

        let reloaded = fixture.controller(&provider, Vec::new(), false);
        reloaded.reload_cards();
        assert_eq!(reloaded.cards().len(), 1);
        controller.stop();
    });
}

#[test]
fn test_same_day_second_run_does_not_regenerate() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new("Done.");
        let controller = fixture.controller(&provider, vec![connected_service()], false);
        fixture.enable();
        controller.start(today_at(9));
        controller.join_all().await;
        assert_eq!(provider.requests().len(), 1);

        controller.request_generation(today_at(9).adding(3600.0));
        controller.join_all().await;
        assert_eq!(provider.requests().len(), 1);
        controller.stop();
    });
}

#[test]
fn test_gates_suppress_generation() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new("Done.");
        let controller = fixture.controller(&provider, vec![connected_service()], false);
        controller.start(today_at(9));
        controller.join_all().await;
        controller.stop();
        assert!(provider.requests().is_empty());

        let provider = FixtureProvider::new("Done.");
        let controller = fixture.controller(&provider, vec![connected_service()], false);
        fixture.enable();
        controller.start(today_at(3));
        controller.join_all().await;
        controller.stop();
        assert!(provider.requests().is_empty());

        let provider = FixtureProvider::new("Done.");
        let controller = fixture.controller(&provider, Vec::new(), false);
        controller.start(today_at(9));
        controller.join_all().await;
        controller.stop();
        assert!(provider.requests().is_empty());
    });
}

#[test]
fn busy_or_quiet_hours_each_suppress_generation() {
    main_actor(async {
        for (busy, quiet) in [(true, false), (false, true)] {
            let fixture = Fixture::new();
            let provider = FixtureProvider::new("Done.");
            let controller = fixture.controller_in_quiet_hours(&provider, vec![connected_service()], busy, quiet);
            fixture.enable();
            controller.start(today_at(9));
            controller.join_all().await;
            controller.stop();
            assert!(provider.requests().is_empty(), "busy {busy}, quiet {quiet}");
        }
    });
}

#[test]
fn test_ignore_streak_raises_the_score_bar() {
    main_actor(async {
        let fixture = Fixture::new();
        fixture.enable();
        SUGGESTIONS_IGNORED_DAYS.set(fixture.defaults.as_ref() as &dyn Defaults, 2);
        let provider = FixtureProvider::new(
            r#"[{"title": "Weak", "body": "below the bar", "score": 0.5},
             {"title": "Strong", "body": "above the bar", "score": 0.9}]"#,
        );
        let controller = fixture.controller(&provider, vec![connected_service()], false);
        controller.start(today_at(9));
        controller.join_all().await;

        let titles: Vec<String> = controller.cards().into_iter().map(|card| card.title).collect();
        assert_eq!(titles, ["Strong"]);
        controller.stop();
    });
}

#[test]
fn test_act_clears_pending_and_resets_ignore_streak() {
    main_actor(async {
        let fixture = Fixture::new();
        let controller = fixture.controller(&FixtureProvider::new("Done."), Vec::new(), false);
        SUGGESTIONS_IGNORED_DAYS.set(fixture.defaults.as_ref() as &dyn Defaults, 3);
        let card = SuggestionCard::new("t", "b", None, 0.9);
        controller.dismiss(&card);
        let mut acted = None;
        controller.act(&card, |card| acted = Some(card.clone()));
        assert_eq!(acted, Some(card));
        assert_eq!(SUGGESTIONS_IGNORED_DAYS.get(fixture.defaults.as_ref() as &dyn Defaults), 0);
    });
}

#[test]
fn test_parse_cards_filters_malformed_rows() {
    let cards = SuggestionController::parse_cards(
        r#"noise [{"title":"","body":"x","score":0.5},{"title":"ok","body":"b","score":1.7}] tail"#,
        None,
    );
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].score, 1.0);
    assert_eq!(SuggestionController::parse_cards("no json", None), Vec::<SuggestionCard>::new());
}
