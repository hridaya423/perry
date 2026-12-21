//! `BackgroundTaskControlScope`: the background controls' admission, which maintenance
//! closes and drains before it stops workers or erases data.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Open,
    Draining,
    Closed,
    Reopening,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrainTimedOut;

impl std::fmt::Display for DrainTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("timedOut")
    }
}

#[derive(Default)]
struct Inner {
    admission: Cell<Option<Admission>>,
    tasks: RefCell<HashMap<Uuid, JoinHandle<()>>>,
}

/// Main actor only. Clones share one scope.
#[derive(Clone, Default)]
pub struct BackgroundTaskControlScope {
    inner: Rc<Inner>,
}

impl BackgroundTaskControlScope {
    pub fn admission(&self) -> Admission {
        self.inner.admission.get().unwrap_or(Admission::Open)
    }

    fn set(&self, admission: Admission) {
        self.inner.admission.set(Some(admission));
    }

    pub fn accepts_controls(&self) -> bool {
        self.admission() == Admission::Open
    }

    pub fn running(&self) -> usize {
        self.inner.tasks.borrow().len()
    }

    /// Runs `operation` as a control task, unless admission is closed.
    pub fn start(&self, operation: impl Future<Output = ()> + 'static) -> bool {
        if self.admission() != Admission::Open {
            return false;
        }
        let id = Uuid::new_v4();
        let scope = self.clone();
        let handle = tokio::task::spawn_local(async move {
            operation.await;
            scope.inner.tasks.borrow_mut().remove(&id);
            if scope.inner.tasks.borrow().is_empty() && scope.admission() == Admission::Reopening {
                scope.set(Admission::Open);
            }
        });
        self.inner.tasks.borrow_mut().insert(id, handle);
        true
    }

    pub fn close(&self) {
        if matches!(self.admission(), Admission::Open | Admission::Reopening) {
            self.set(Admission::Draining);
        }
    }

    pub async fn close_and_drain(&self) -> Result<(), DrainTimedOut> {
        self.close();
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self.inner.tasks.borrow().is_empty() {
            if Instant::now() >= deadline {
                return Err(DrainTimedOut);
            }
            tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(5))).await;
        }
        if self.admission() == Admission::Draining {
            self.set(Admission::Closed);
        }
        Ok(())
    }

    pub fn reopen(&self) {
        if self.admission() == Admission::Open {
            return;
        }
        self.set(if self.inner.tasks.borrow().is_empty() { Admission::Open } else { Admission::Reopening });
    }
}
