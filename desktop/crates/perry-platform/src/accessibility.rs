//! The focused element and app menus, in place of the AX API.

use std::path::PathBuf;
#[cfg(any(windows, test))]
use std::sync::mpsc;
#[cfg(any(windows, test))]
use std::time::{Duration, Instant};

use crate::geometry::{Point, Rect};
#[cfg(any(windows, test))]
use crate::service::ServiceError;
use crate::service::{Events, ServiceResult};
use crate::workspace::AppRef;

#[cfg(target_os = "linux")]
pub(crate) mod atspi;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
pub mod roles;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemAccessibility;
#[cfg(windows)]
pub use windows::SystemAccessibility;

#[derive(Debug, Clone, PartialEq)]
pub struct FocusedElement {
    pub app: AppRef,
    pub role: String,
    pub label: Option<String>,
    pub frame: Option<Rect>,
    pub is_editable: bool,
    pub is_secure: bool,
}

/// An element around a point, as `LocalTalkObserver.describe` reads it. `role` is the
/// system's own role name (a UI Automation control type name, an AT-SPI role name), which
/// `perry_drivers::cua::window_state::ax_guide_role` maps.
#[derive(Debug, Clone, PartialEq)]
pub struct NearbyElement {
    pub role: String,
    pub label: Option<String>,
    /// On the logical desktop of `displays::layout::DesktopLayout`.
    pub frame: Rect,
    pub is_secure: bool,
}

/// `LocalTalkObserver.maxSiblingDescribes` and `maxHitChildDescribes`.
pub const MAX_SIBLING_DESCRIBES: usize = 30;
pub const MAX_HIT_CHILD_DESCRIBES: usize = 10;

/// `LocalTalkObserver.elementIndex`'s order: the element at the point, its parent, up to 30
/// of the parent's children (the hit's own when the parent is the app itself or missing), then up
/// to 10 of the hit's children when they were not already the siblings. Each element once.
pub fn neighbourhood<N: Clone + PartialEq>(
    hit: N,
    parent: Option<N>,
    parent_is_application: bool,
    children: impl Fn(&N) -> Vec<N>,
) -> Vec<N> {
    let mut seen: Vec<N> = Vec::new();
    let mut include = |node: N| {
        if !seen.contains(&node) {
            seen.push(node);
        }
    };
    include(hit.clone());
    let source = match &parent {
        Some(parent) if !parent_is_application => parent.clone(),
        _ => hit.clone(),
    };
    if let Some(parent) = parent {
        include(parent);
    }
    for sibling in children(&source).into_iter().take(MAX_SIBLING_DESCRIBES) {
        include(sibling);
    }
    if source != hit {
        for child in children(&hit).into_iter().take(MAX_HIT_CHILD_DESCRIBES) {
            include(child);
        }
    }
    seen
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub title: String,
    pub children: Vec<MenuItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppChange {
    Activated(AppRef),
    Launched(AppRef),
    Terminated(AppRef),
}

pub trait Accessibility: Send + Sync {
    fn focused_element(&self) -> ServiceResult<Option<FocusedElement>>;
    fn focused_value(&self) -> ServiceResult<Option<String>>;
    fn set_focused_value(&self, value: &str) -> ServiceResult<()>;
    fn focused_document_path(&self) -> ServiceResult<Option<PathBuf>>;
    fn app_menu(&self, app: &AppRef) -> ServiceResult<Vec<MenuItem>>;
    /// The elements around `point` in `app`'s window, in [`neighbourhood`] order. Refused
    /// for a protected app; `NotAvailable` when another app's window is at the point.
    fn elements_at(&self, app: &AppRef, point: Point) -> ServiceResult<Vec<NearbyElement>>;
    fn app_change_events(&self) -> Events<AppChange>;
}

/// What changed between two lists of running apps: launches in `after`'s order, then exits.
pub fn app_changes(before: &[AppRef], after: &[AppRef]) -> Vec<AppChange> {
    let launched = after
        .iter()
        .filter(|app| !before.iter().any(|known| known.process_id == app.process_id))
        .map(|app| AppChange::Launched(app.clone()));
    let terminated = before
        .iter()
        .filter(|app| !after.iter().any(|known| known.process_id == app.process_id))
        .map(|app| AppChange::Terminated(app.clone()));
    launched.chain(terminated).collect()
}

/// The error of a job its caller stopped waiting for.
pub const NO_ANSWER_IN_TIME: &str = "the app did not answer UI Automation in time";

#[cfg(any(windows, test))]
type Job<C> = Box<dyn FnOnce(&C) + Send>;

/// One thread that owns a context, such as a UI Automation client that must
/// live and die on one COM apartment, and runs jobs on it in order. A job
/// whose caller has stopped waiting is dropped unrun, so a write the caller
/// gave up on never lands after it moved on.
#[cfg(any(windows, test))]
pub(crate) struct JobQueue<C> {
    jobs: mpsc::Sender<(Instant, Job<C>)>,
    timeout: Duration,
}

#[cfg(any(windows, test))]
impl<C: 'static> JobQueue<C> {
    pub(crate) fn start(
        name: &str,
        timeout: Duration,
        context: impl FnOnce() -> ServiceResult<C> + Send + 'static,
    ) -> ServiceResult<Self> {
        let (jobs, inbox) = mpsc::channel::<(Instant, Job<C>)>();
        let (ready, started) = mpsc::channel::<ServiceResult<()>>();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let context = match context() {
                    Ok(context) => context,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                while let Ok((deadline, job)) = inbox.recv() {
                    if Instant::now() < deadline {
                        job(&context);
                    }
                }
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        started.recv().map_err(|_| ServiceError::Failed(format!("the {name} thread ended")))??;
        Ok(Self { jobs, timeout })
    }

    pub(crate) fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&C) -> ServiceResult<T> + Send + 'static,
    ) -> ServiceResult<T> {
        let (reply, answer) = mpsc::sync_channel(1);
        let job: Job<C> = Box::new(move |context| {
            let _ = reply.send(job(context));
        });
        let deadline = Instant::now() + self.timeout;
        self.jobs.send((deadline, job)).map_err(|_| ServiceError::Failed("the worker thread ended".into()))?;
        answer
            .recv_timeout(self.timeout)
            .map_err(|_| ServiceError::Failed(NO_ANSWER_IN_TIME.into()))?
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn a_job_whose_caller_gave_up_never_runs() {
        let queue = JobQueue::start("test-worker", Duration::from_millis(50), || Ok(())).unwrap();
        let slow = queue.run(|_| {
            std::thread::sleep(Duration::from_millis(300));
            Ok(())
        });
        assert_eq!(slow, Err(ServiceError::Failed(NO_ANSWER_IN_TIME.into())));
        let wrote = Arc::new(AtomicBool::new(false));
        let late = wrote.clone();
        let queued = queue.run(move |_| {
            late.store(true, Ordering::SeqCst);
            Ok(())
        });
        assert!(queued.is_err());
        std::thread::sleep(Duration::from_millis(500));
        assert!(!wrote.load(Ordering::SeqCst), "a timed-out write ran after its caller moved on");
    }
}
