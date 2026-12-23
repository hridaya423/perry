//! `PerrySchedulerController`: runs each helper whose schedule is due, once
//! per due time, while the session is unlocked and online and nothing else is
//! running. A scheduled run is unattended: it goes through the same consent and
//! approval gates as a run the person starts. Main actor only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use futures::stream::StreamExt;
use perry_brain::cancel::{self, CancelToken};
use perry_brain::perrys::perry_store::{Calendar, Perry, PerryStore, RoutineDecisions, RoutineSchedule};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_core::date::Date;
use perry_platform::session_monitor::SessionMonitor;
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::agent::coordinator::{AgentCoordinator, RunKind};

const TICK_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct Task {
    token: CancelToken,
    done: Shared<LocalBoxFuture<'static, ()>>,
}

fn spawn(future: impl std::future::Future<Output = ()> + 'static) -> Task {
    let token = CancelToken::new();
    let scoped = token.clone();
    let handle = tokio::task::spawn_local(async move { scoped.scope(future).await });
    let done = async move {
        let _ = handle.await;
    }
    .boxed_local()
    .shared();
    Task { token, done }
}

type PerrysChanged = Rc<dyn Fn(&[Perry])>;

struct Inner {
    store: Arc<PerryStore>,
    coordinator: AgentCoordinator,
    is_busy: Rc<dyn Fn() -> bool>,
    session: Arc<dyn SessionMonitor>,
    clock: Rc<dyn Fn() -> Date>,
    calendar: Calendar,
    on_perrys_changed: RefCell<Option<PerrysChanged>>,
    timer: RefCell<Option<AbortHandle>>,
    tick_task: RefCell<Option<Task>>,
    runs: RefCell<HashMap<Uuid, Task>>,
    unsaved_records: RefCell<HashMap<Uuid, RoutineSchedule>>,
}

/// `PerrySchedulerController`.
#[derive(Clone)]
pub struct PerrySchedulerController {
    inner: Rc<Inner>,
}

impl PerrySchedulerController {
    /// `clock` is the wall clock and `calendar` the zone daily schedules are read in.
    pub fn new(
        store: Arc<PerryStore>,
        coordinator: AgentCoordinator,
        is_busy: Rc<dyn Fn() -> bool>,
        session: Arc<dyn SessionMonitor>,
        clock: Rc<dyn Fn() -> Date>,
        calendar: Calendar,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                store,
                coordinator,
                is_busy,
                session,
                clock,
                calendar,
                on_perrys_changed: RefCell::new(None),
                timer: RefCell::new(None),
                tick_task: RefCell::new(None),
                runs: RefCell::new(HashMap::new()),
                unsaved_records: RefCell::new(HashMap::new()),
            }),
        }
    }

    pub fn set_on_perrys_changed(&self, callback: impl Fn(&[Perry]) + 'static) {
        *self.inner.on_perrys_changed.borrow_mut() = Some(Rc::new(callback));
    }

    pub fn start(&self) {
        if self.inner.timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let timer = tokio::task::spawn_local(async move {
            loop {
                tokio::time::sleep(TICK_INTERVAL).await;
                let Some(inner) = weak.upgrade() else { return };
                Self { inner }.request_tick();
            }
        });
        *self.inner.timer.borrow_mut() = Some(timer.abort_handle());
        self.request_tick();
    }

    pub fn stop(&self) {
        if let Some(timer) = self.inner.timer.borrow_mut().take() {
            timer.abort();
        }
        if let Some(tick) = self.inner.tick_task.borrow().as_ref() {
            tick.token.cancel();
        }
        for run in self.inner.runs.borrow().values() {
            run.token.cancel();
        }
    }

    pub async fn join_all(&self) {
        let tick = self.inner.tick_task.borrow().clone();
        if let Some(tick) = tick {
            tick.done.await;
        }
        let runs: Vec<Task> = self.inner.runs.borrow().values().cloned().collect();
        for run in runs {
            run.done.await;
        }
    }

    fn request_tick(&self) {
        if self.inner.timer.borrow().is_none() || self.inner.tick_task.borrow().is_some() {
            return;
        }
        let this = self.clone();
        let task = spawn(async move {
            let now = (this.inner.clock)();
            let awake = !this.inner.session.is_locked();
            let network = this.inner.session.is_online();
            this.tick(now, awake, network).await;
            *this.inner.tick_task.borrow_mut() = None;
        });
        *self.inner.tick_task.borrow_mut() = Some(task);
    }

    /// The schedule a decision reads: the stored one, or a run's record that could not be saved.
    fn schedule_of(&self, perry: &Perry) -> Option<RoutineSchedule> {
        let stored = perry.schedule.clone()?;
        let unsaved = self.inner.unsaved_records.borrow().get(&perry.id).cloned();
        match unsaved {
            Some(unsaved) if unsaved.last_run.map(Date::unix) > stored.last_run.map(Date::unix) => {
                Some(RoutineSchedule { paused: stored.paused || unsaved.paused, ..unsaved })
            }
            _ => Some(stored),
        }
    }

    pub async fn tick(&self, now: Date, awake: bool, network: bool) {
        let perrys = self.inner.store.list();
        if cancel::is_cancelled() || self.inner.timer.borrow().is_none() {
            return;
        }
        let callback = self.inner.on_perrys_changed.borrow().clone();
        if let Some(callback) = callback {
            callback(&perrys);
        }
        for perry in perrys {
            let Some(schedule) = self.schedule_of(&perry) else { continue };
            if !RoutineDecisions::should_run(&schedule, now, awake, network, self.inner.calendar)
                || (self.inner.is_busy)()
                || self.inner.runs.borrow().contains_key(&perry.id)
            {
                continue;
            }
            let Ok(thread_id) = Uuid::parse_str(&perry.thread_id) else { continue };
            let this = self.clone();
            let id = perry.id;
            let task = spawn(async move {
                let finish = this.run_to_end(thread_id, &perry).await;
                this.record(id, finish == AgentFinish::Completed);
                this.inner.runs.borrow_mut().remove(&id);
            });
            self.inner.runs.borrow_mut().insert(id, task);
        }
    }

    async fn run_to_end(&self, thread_id: Uuid, perry: &Perry) -> AgentFinish {
        let mut run = self.inner.coordinator.run(
            thread_id,
            &perry.job,
            RunKind::Unattended { perry_id: Some(perry_core::uuid_string(perry.id)) },
            Uuid::new_v4(),
            None,
            None,
        );
        let mut finish = AgentFinish::Interrupted;
        loop {
            let event = tokio::select! {
                biased;
                () = cancel::cancelled() => break,
                event = run.next() => event,
            };
            match event {
                None => break,
                Some(AgentLoopEvent::Finished(outcome)) => finish = outcome,
                Some(_) => {}
            }
        }
        finish
    }

    /// Records the run on the helper as it is now, so a pause or a removal the
    /// person made while it ran is kept.
    fn record(&self, id: Uuid, succeeded: bool) {
        let Some(mut current) = self.inner.store.list().into_iter().find(|perry| perry.id == id) else {
            self.inner.unsaved_records.borrow_mut().remove(&id);
            return;
        };
        let Some(schedule) = self.schedule_of(&current) else { return };
        let recorded = RoutineDecisions::record(&schedule, succeeded, (self.inner.clock)());
        current.schedule = Some(recorded.clone());
        if self.inner.store.update(&current).is_ok() {
            self.inner.unsaved_records.borrow_mut().remove(&id);
        } else {
            self.inner.unsaved_records.borrow_mut().insert(id, recorded);
        }
    }
}
