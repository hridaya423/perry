//! `MaintenanceCoordinator`: quitting and complete erasure each take the app over alone, stop
//! every subsystem in order, and hand it back.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use futures::future::LocalBoxFuture;

use crate::maintenance::erasure::ErasureReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Termination,
    Erasure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminateReply {
    Now,
    Later,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmationText {
    pub title: &'static str,
    pub detail: &'static str,
    pub confirm_title: &'static str,
    pub cancel_title: &'static str,
}

pub const ERASE_CONFIRMATION: ConfirmationText = ConfirmationText {
    title: "Erase all Perry data?",
    detail: "I’ll delete tasks, history, memory, approvals, preferences, saved sign-ins, downloaded brains and voices, temporary files and the PerryDemo folder from this computer. This can’t be undone.",
    confirm_title: "Erase all Perry data",
    cancel_title: "Cancel",
};

pub const UNSAVED_QUIT_CONFIRMATION: ConfirmationText = ConfirmationText {
    title: "Quit with unsaved requests?",
    detail: "Some requests haven’t been saved. Keep Perry open to copy them or try saving again. Quitting will discard this text.",
    confirm_title: "Quit without saving",
    cancel_title: "Keep Perry open",
};

pub type Action = Rc<dyn Fn()>;
pub type Confirm = Rc<dyn Fn(&ConfirmationText) -> LocalBoxFuture<'static, bool>>;
pub type Async = Rc<dyn Fn() -> LocalBoxFuture<'static, ()>>;
pub type Fallible = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<(), String>>>;
pub type Erasing = LocalBoxFuture<'static, ErasureReport>;

/// What maintenance does to the rest of the app, in the order `MaintenanceCoordinator` calls it.
pub struct MaintenanceHost {
    pub set_status: Rc<dyn Fn(&str)>,
    pub speak: Rc<dyn Fn(&str)>,
    /// MCP suspend, agent, brain and Home admission closed, notch presence suspended, panel hidden.
    pub close_admission: Action,
    /// The reverse, then custom connectors reconnect.
    pub reopen_admission: Action,
    pub close_background_controls: Action,
    pub reopen_background_controls: Action,
    pub stop_click_observation: Action,
    pub prepare_guide_for_termination: Action,
    pub cancel_authorization: Action,
    pub open_home: Action,
    pub has_unsaved_home_requests: Rc<dyn Fn() -> bool>,
    pub confirm: Confirm,
    pub cancel_confirmation: Action,
    /// Stops every subsystem before the workers shut down (`prepareForTermination`).
    pub prepare_for_termination: Fallible,
    pub shutdown_workers: Fallible,
    pub stop_mcp: Async,
    /// Joins every subsystem's work after the workers stopped.
    pub join_after_worker_shutdown: Async,
    /// Pauses owned background tasks and cancels the foreground supervisor.
    pub pause_owned_background_tasks: Fallible,
    /// Runs `body` with every screen worker stopped.
    pub with_workers_stopped: Rc<dyn Fn(Erasing) -> LocalBoxFuture<'static, Result<ErasureReport, String>>>,
    /// Stops and joins every subsystem before erasing (`stopWorkForErasure`).
    pub stop_work_for_erasure: Async,
    pub erase: Rc<dyn Fn() -> Erasing>,
    /// Brain preferences, Home and suggestion cards reload after erasing.
    pub reload_after_erasure: Async,
    /// The shell's answer to a quit request that `request_termination` deferred.
    pub reply_to_termination: Rc<dyn Fn(bool)>,
}

struct Inner {
    host: MaintenanceHost,
    owner: Cell<Option<Operation>>,
    termination_prepared: Cell<bool>,
    erasure_in_progress: Cell<bool>,
    confirming: Cell<bool>,
    skip_erase_confirmation: Cell<bool>,
    barrier: RefCell<Option<Fallible>>,
}

/// Main actor only. Clones share one coordinator.
#[derive(Clone)]
pub struct MaintenanceCoordinator {
    inner: Rc<Inner>,
}

impl MaintenanceCoordinator {
    pub fn new(host: MaintenanceHost) -> Self {
        Self {
            inner: Rc::new(Inner {
                host,
                owner: Cell::new(None),
                termination_prepared: Cell::new(false),
                erasure_in_progress: Cell::new(false),
                confirming: Cell::new(false),
                skip_erase_confirmation: Cell::new(false),
                barrier: RefCell::new(None),
            }),
        }
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    fn host(&self) -> &MaintenanceHost {
        &self.inner.host
    }

    pub fn is_idle(&self) -> bool {
        self.inner.owner.get().is_none() && !self.inner.termination_prepared.get()
    }

    pub fn is_under_maintenance(&self) -> bool {
        self.inner.owner.get().is_some()
    }

    pub fn is_erasure_in_progress(&self) -> bool {
        self.inner.erasure_in_progress.get()
    }

    pub fn termination_prepared(&self) -> bool {
        self.inner.termination_prepared.get()
    }

    /// Debug fixture seam: skip the erase card and wait on `barrier` before erasing.
    pub fn debug_set_fixture(&self, skip_erase_confirmation: bool, barrier: Option<Fallible>) {
        self.inner.skip_erase_confirmation.set(skip_erase_confirmation);
        *self.inner.barrier.borrow_mut() = barrier;
    }

    fn conflict_message(&self) -> &'static str {
        match self.inner.owner.get() {
            Some(Operation::Termination) => "I’m already getting ready to quit.",
            Some(Operation::Erasure) => "I’m finishing a data erase.",
            None => "I’m already stopping my work.",
        }
    }

    fn acquire(&self, operation: Operation) -> bool {
        if self.inner.owner.get().is_some() {
            return false;
        }
        self.inner.owner.set(Some(operation));
        (self.host().close_admission)();
        true
    }

    fn release(&self, operation: Operation) {
        if self.inner.owner.get() != Some(operation) {
            return;
        }
        self.inner.owner.set(None);
        if !self.inner.termination_prepared.get() {
            (self.host().reopen_admission)();
        }
    }

    pub fn request_termination(&self) -> TerminateReply {
        if self.inner.termination_prepared.get() {
            return TerminateReply::Now;
        }
        if !self.acquire(Operation::Termination) {
            (self.host().set_status)(self.conflict_message());
            (self.host().reply_to_termination)(false);
            return TerminateReply::Later;
        }
        (self.host().close_background_controls)();
        (self.host().prepare_guide_for_termination)();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let Some(this) = Self::upgrade(&weak) else { return };
            let show_recovery = this.terminate().await;
            this.release(Operation::Termination);
            if show_recovery {
                (this.host().open_home)();
            }
        });
        TerminateReply::Later
    }

    async fn terminate(&self) -> bool {
        let host = self.host();
        let stopped = async {
            (host.prepare_for_termination)().await?;
            (host.shutdown_workers)().await?;
            (host.stop_mcp)().await;
            (host.join_after_worker_shutdown)().await;
            Ok::<(), String>(())
        }
        .await;
        if stopped.is_err() {
            (host.reopen_background_controls)();
            (host.set_status)("I couldn’t stop my work safely.");
            (host.reply_to_termination)(false);
            return false;
        }
        if !self.confirm_quit_discarding_unsaved_requests().await {
            (host.reopen_background_controls)();
            (host.set_status)("Perry stayed open. Recover your requests before quitting.");
            (host.reply_to_termination)(false);
            return true;
        }
        self.inner.termination_prepared.set(true);
        (host.reply_to_termination)(true);
        false
    }

    async fn confirm_quit_discarding_unsaved_requests(&self) -> bool {
        if !(self.host().has_unsaved_home_requests)() {
            return true;
        }
        self.inner.confirming.set(true);
        let confirmed = (self.host().confirm)(&UNSAVED_QUIT_CONFIRMATION).await;
        self.inner.confirming.set(false);
        confirmed
    }

    pub fn request_complete_erasure(&self) {
        if self.inner.confirming.get() {
            return;
        }
        if self.inner.owner.get().is_some() {
            (self.host().set_status)(self.conflict_message());
            return;
        }
        self.inner.confirming.set(true);
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let Some(this) = Self::upgrade(&weak) else { return };
            let confirmed =
                this.inner.skip_erase_confirmation.get() || (this.host().confirm)(&ERASE_CONFIRMATION).await;
            this.inner.confirming.set(false);
            if !confirmed {
                return;
            }
            if !this.acquire(Operation::Erasure) {
                (this.host().set_status)(this.conflict_message());
                return;
            }
            (this.host().close_background_controls)();
            (this.host().stop_click_observation)();
            this.perform_complete_erasure().await;
        });
    }

    pub fn cancel_confirmation(&self) {
        (self.host().cancel_confirmation)();
    }

    async fn perform_complete_erasure(&self) {
        if self.inner.owner.get() != Some(Operation::Erasure) || self.inner.erasure_in_progress.get() {
            return;
        }
        self.inner.erasure_in_progress.set(true);
        let host = self.host();
        (host.close_background_controls)();
        (host.stop_click_observation)();
        (host.cancel_authorization)();
        let barrier = self.inner.barrier.borrow().clone();
        let result = async {
            if let Some(barrier) = barrier {
                barrier().await?;
            }
            (host.pause_owned_background_tasks)().await?;
            let stop = host.stop_work_for_erasure.clone();
            let erase = host.erase.clone();
            let reload = host.reload_after_erasure.clone();
            (host.with_workers_stopped)(Box::pin(async move {
                stop().await;
                let report = erase().await;
                reload().await;
                report
            }))
            .await
        }
        .await;
        match result {
            Ok(report) => (host.speak)(&report.summary()),
            Err(_) => (host.set_status)("I couldn’t stop my work before erasing data."),
        }
        self.inner.erasure_in_progress.set(false);
        (host.reopen_background_controls)();
        self.release(Operation::Erasure);
    }
}
