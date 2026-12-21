//! `SuggestionController`: once a morning, reads the connected services and
//! proposes a few cards. A card never acts by itself; only the person's Act
//! sends it. Main actor only; clones share one controller.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{NaiveDate, TimeZone, Timelike};
use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use futures::stream::StreamExt;
use perry_brain::cancel::{self, CancelToken};
use perry_brain::perrys::perry_store::Calendar;
use perry_brain::perrys::suggestion_engine::{SuggestionCard, SuggestionRules};
use perry_brain::tools::agent_loop::AgentLoopEvent;
use perry_brain::tools::integration_tools::{IntegrationBackend, IntegrationService};
use perry_core::date::Date;
use perry_platform::defaults::Defaults;
use perry_platform::focus_mode::FocusMode;
use serde::Deserialize;
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::agent::coordinator::{AgentCoordinator, RunKind};
use crate::preferences::{
    SUGGESTIONS_ENABLED, SUGGESTIONS_IGNORED_DAYS, SUGGESTIONS_LAST_RUN_DAY, SUGGESTIONS_PENDING,
};

/// The conversation suggestion research runs in.
pub const SUGGESTION_THREAD_ID: Uuid = Uuid::from_u128(0xA6E11C7E_0000_4A00_9E00_000000000009);

const REGENERATION_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// The local hour and the start of the local day for `now`.
pub fn local_day(calendar: Calendar, now: Date) -> Option<(u32, f64)> {
    fn read<Z: TimeZone>(zone: &Z, now: Date) -> Option<(u32, f64)> {
        let instant = chrono::DateTime::from_timestamp(now.unix().floor() as i64, 0)?.with_timezone(zone);
        let day: NaiveDate = instant.date_naive();
        let midnight = zone.from_local_datetime(&day.and_hms_opt(0, 0, 0)?);
        let start = midnight.earliest().or_else(|| zone.from_local_datetime(&day.and_hms_opt(1, 0, 0)?).earliest())?;
        Some((instant.hour(), start.timestamp() as f64))
    }
    match calendar {
        Calendar::Local => read(&chrono::Local, now),
        Calendar::FixedOffset(offset) => read(&chrono::FixedOffset::east_opt(offset)?, now),
    }
}

#[derive(Deserialize)]
struct CardPayload {
    title: String,
    body: String,
    score: f64,
}

struct Generation {
    token: CancelToken,
    done: Shared<LocalBoxFuture<'static, ()>>,
}

type SuggestionsChanged = Rc<dyn Fn(&[SuggestionCard])>;

struct Inner {
    coordinator: AgentCoordinator,
    backend: Arc<dyn IntegrationBackend>,
    is_busy: Rc<dyn Fn() -> bool>,
    defaults: Arc<dyn Defaults>,
    quiet: Arc<dyn FocusMode>,
    calendar: Calendar,
    clock: Rc<dyn Fn() -> Date>,
    on_suggestions_changed: RefCell<Option<SuggestionsChanged>>,
    timer: RefCell<Option<AbortHandle>>,
    observing: Cell<bool>,
    generation: RefCell<Option<Generation>>,
    cards: RefCell<Vec<SuggestionCard>>,
}

/// `SuggestionController`.
#[derive(Clone)]
pub struct SuggestionController {
    inner: Rc<Inner>,
}

impl SuggestionController {
    /// `quiet` is Do Not Disturb (`QuietHours`); `clock` and `calendar` place
    /// the morning; the timer's own requests read the time from `clock`.
    pub fn new(
        coordinator: AgentCoordinator,
        backend: Arc<dyn IntegrationBackend>,
        is_busy: Rc<dyn Fn() -> bool>,
        defaults: Arc<dyn Defaults>,
        quiet: Arc<dyn FocusMode>,
        calendar: Calendar,
        clock: Rc<dyn Fn() -> Date>,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                coordinator,
                backend,
                is_busy,
                defaults,
                quiet,
                calendar,
                clock,
                on_suggestions_changed: RefCell::new(None),
                timer: RefCell::new(None),
                observing: Cell::new(false),
                generation: RefCell::new(None),
                cards: RefCell::new(Vec::new()),
            }),
        }
    }

    pub fn set_on_suggestions_changed(&self, callback: impl Fn(&[SuggestionCard]) + 'static) {
        *self.inner.on_suggestions_changed.borrow_mut() = Some(Rc::new(callback));
    }

    pub fn cards(&self) -> Vec<SuggestionCard> {
        self.inner.cards.borrow().clone()
    }

    pub fn start(&self, now: Date) {
        if self.inner.timer.borrow().is_some() {
            return;
        }
        self.reload_cards();
        self.inner.observing.set(true);
        let weak = Rc::downgrade(&self.inner);
        let timer = tokio::task::spawn_local(async move {
            loop {
                tokio::time::sleep(REGENERATION_INTERVAL).await;
                let Some(inner) = weak.upgrade() else { return };
                let controller = Self { inner };
                let now = (controller.inner.clock)();
                controller.request_generation(now);
            }
        });
        *self.inner.timer.borrow_mut() = Some(timer.abort_handle());
        self.request_generation(now);
    }

    pub fn stop(&self) {
        if let Some(timer) = self.inner.timer.borrow_mut().take() {
            timer.abort();
        }
        self.inner.observing.set(false);
        if let Some(generation) = self.inner.generation.borrow().as_ref() {
            generation.token.cancel();
        }
        self.inner.coordinator.stop(SUGGESTION_THREAD_ID);
    }

    /// The preferences changed (`UserDefaults.didChangeNotification`): turning
    /// suggestions off stops research in progress.
    pub fn preferences_changed(&self) {
        if self.inner.observing.get() && !SUGGESTIONS_ENABLED.get(self.inner.defaults.as_ref()) {
            self.inner.coordinator.stop(SUGGESTION_THREAD_ID);
        }
    }

    pub async fn join_all(&self) {
        let done = self.inner.generation.borrow().as_ref().map(|generation| generation.done.clone());
        if let Some(done) = done {
            done.await;
        }
    }

    pub fn request_generation(&self, now: Date) {
        if self.inner.timer.borrow().is_none() || self.inner.generation.borrow().is_some() {
            return;
        }
        let token = CancelToken::new();
        let this = self.clone();
        let scoped = token.clone();
        let handle = tokio::task::spawn_local(async move {
            scoped.scope(this.maybe_generate(now)).await;
            *this.inner.generation.borrow_mut() = None;
        });
        let done = async move {
            let _ = handle.await;
        }
        .boxed_local()
        .shared();
        *self.inner.generation.borrow_mut() = Some(Generation { token, done });
    }

    /// The person chose the card: it leaves the list, the ignore streak ends,
    /// and `perform` sends it.
    pub fn act(&self, card: &SuggestionCard, perform: impl FnOnce(&SuggestionCard)) {
        self.inner.cards.borrow_mut().retain(|kept| kept.id != card.id);
        self.persist_pending();
        SUGGESTIONS_IGNORED_DAYS.set(self.inner.defaults.as_ref(), 0);
        self.publish();
        perform(card);
    }

    pub fn adjust(&self, card: &SuggestionCard) {
        {
            let mut cards = self.inner.cards.borrow_mut();
            let Some(kept) = cards.iter_mut().find(|kept| kept.id == card.id) else { return };
            kept.body = card.body.clone();
        }
        self.persist_pending();
        self.publish();
    }

    pub fn dismiss(&self, card: &SuggestionCard) {
        self.inner.cards.borrow_mut().retain(|kept| kept.id != card.id);
        self.persist_pending();
        self.publish();
    }

    fn enabled(&self) -> bool {
        SUGGESTIONS_ENABLED.get(self.inner.defaults.as_ref())
    }

    async fn maybe_generate(&self, now: Date) {
        let defaults = self.inner.defaults.as_ref();
        if cancel::is_cancelled() || !self.enabled() {
            return;
        }
        let Some((hour, day)) = local_day(self.inner.calendar, now) else { return };
        if hour < 6 || SUGGESTIONS_LAST_RUN_DAY.get(defaults) == day {
            return;
        }
        if self.inner.quiet.is_quiet() || (self.inner.is_busy)() {
            return;
        }
        SUGGESTIONS_LAST_RUN_DAY.set(defaults, day);

        let connected: Vec<IntegrationService> = match self.inner.backend.services().await {
            Ok(services) => services.into_iter().filter(|service| service.connected).collect(),
            Err(_) => Vec::new(),
        };
        if cancel::is_cancelled() || connected.is_empty() {
            return;
        }

        if !self.inner.cards.borrow().is_empty() {
            let ignored_days = SUGGESTIONS_IGNORED_DAYS.get(defaults);
            SUGGESTIONS_IGNORED_DAYS.set(defaults, ignored_days + 1);
        }

        let mut fresh = Vec::new();
        for service in &connected {
            if cancel::is_cancelled() || !self.enabled() {
                return;
            }
            fresh.extend(self.research(service).await);
        }
        if cancel::is_cancelled() {
            return;
        }
        let min_score = SuggestionRules::effective_min_score(
            SuggestionRules::DEFAULT_MIN_SCORE,
            SUGGESTIONS_IGNORED_DAYS.get(defaults),
        );
        *self.inner.cards.borrow_mut() = SuggestionRules::rank(&fresh, min_score, SuggestionRules::MAX_CARDS);
        self.persist_pending();
        self.publish();
    }

    async fn research(&self, service: &IntegrationService) -> Vec<SuggestionCard> {
        let operations: Vec<&str> = service
            .operations
            .iter()
            .filter(|operation| !operation.is_write)
            .map(|operation| operation.name.as_str())
            .collect();
        if operations.is_empty() {
            return Vec::new();
        }
        let prompt = format!(
            "You are Perry's morning researcher for the connected service \"{}\" (id \"{}\").\n\
             Read-only operations available via integrations.read: {}.\n\
             Skim roughly the last 48 hours. Propose up to 3 suggestions that are genuinely worth\n\
             the user's attention right now — not routine noise. Reply with ONLY a JSON array:\n\
             [{{\"title\": \"…\", \"body\": \"one-sentence rationale + proposed action\", \"score\": 0.0-1.0}}]\n\
             Empty array if nothing merits attention.",
            service.name,
            service.id,
            operations.join(", ")
        );
        let mut run =
            self.inner.coordinator.run(SUGGESTION_THREAD_ID, &prompt, RunKind::Suggestion, Uuid::new_v4(), None, None);
        let mut answer = String::new();
        loop {
            let event = tokio::select! {
                biased;
                () = cancel::cancelled() => break,
                event = run.next() => event,
            };
            match event {
                None => break,
                Some(AgentLoopEvent::TextDelta(delta)) => answer += &delta,
                Some(_) => {}
            }
        }
        Self::parse_cards(&answer, None)
            .into_iter()
            .map(|mut card| {
                card.source_service_id = Some(service.id.clone());
                card.source_service_name = Some(service.name.clone());
                card
            })
            .collect()
    }

    /// `parseCards`: the JSON array in the model's reply, keeping rows with a title and a body.
    pub fn parse_cards(text: &str, service_id: Option<Uuid>) -> Vec<SuggestionCard> {
        let (Some(start), Some(end)) = (text.find('['), text.rfind(']')) else { return Vec::new() };
        if end < start {
            return Vec::new();
        }
        let Ok(rows) = serde_json::from_str::<Vec<CardPayload>>(&text[start..=end]) else { return Vec::new() };
        rows.into_iter()
            .filter_map(|row| {
                let title = perry_core::text::trim(&row.title);
                let body = perry_core::text::trim(&row.body);
                (!title.is_empty() && !body.is_empty())
                    .then(|| SuggestionCard::new(title, body, service_id, row.score.clamp(0.0, 1.0)))
            })
            .collect()
    }

    fn persist_pending(&self) {
        let cards = serde_json::to_value(&*self.inner.cards.borrow()).ok();
        SUGGESTIONS_PENDING.set(self.inner.defaults.as_ref(), cards);
    }

    pub fn reload_cards(&self) {
        let cards = SUGGESTIONS_PENDING
            .get(self.inner.defaults.as_ref())
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        *self.inner.cards.borrow_mut() = cards;
        self.publish();
    }

    fn publish(&self) {
        let callback = self.inner.on_suggestions_changed.borrow().clone();
        if let Some(callback) = callback {
            callback(&self.cards());
        }
    }
}
