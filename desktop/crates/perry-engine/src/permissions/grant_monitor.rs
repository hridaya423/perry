//! `GrantMonitor` and `PermissionCheck`: watches one privacy permission until it is granted.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use perry_platform::permissions::PermissionProbe;
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub use crate::talk::session::PrivacyPane;

pub const CHECK_PERMISSION_FLAG: &str = "--check-permission";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantStatus {
    NotGranted,
    Granted,
    NeedsRelaunch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub fresh: bool,
    pub in_process: bool,
}

pub fn raw_value(pane: PrivacyPane) -> &'static str {
    match pane {
        PrivacyPane::Accessibility => "accessibility",
        PrivacyPane::ScreenRecording => "screenRecording",
        PrivacyPane::InputMonitoring => "inputMonitoring",
        PrivacyPane::Microphone => "microphone",
    }
}

pub fn pane_from_raw(raw: &str) -> Option<PrivacyPane> {
    [PrivacyPane::Accessibility, PrivacyPane::ScreenRecording, PrivacyPane::InputMonitoring, PrivacyPane::Microphone]
        .into_iter()
        .find(|pane| raw_value(*pane) == raw)
}

pub fn relaunch_likely_after_grant(pane: PrivacyPane) -> bool {
    matches!(pane, PrivacyPane::ScreenRecording | PrivacyPane::InputMonitoring)
}

pub fn granted(probe: &dyn PermissionProbe, pane: PrivacyPane) -> bool {
    match pane {
        PrivacyPane::Accessibility => probe.check_accessibility(),
        PrivacyPane::ScreenRecording => probe.check_screen_recording().is_usable(),
        PrivacyPane::InputMonitoring => probe.check_input_monitoring(),
        PrivacyPane::Microphone => probe.check_microphone().is_usable(),
    }
}

/// `PermissionCheck.output(for:)`: the reply a `--check-permission <pane>` child process prints.
pub fn check_output(probe: &dyn PermissionProbe, arguments: &[String]) -> Option<String> {
    let index = arguments.iter().position(|argument| argument == CHECK_PERMISSION_FLAG)?;
    let pane = arguments.get(index + 1).and_then(|raw| pane_from_raw(raw));
    Some(format!(r#"{{"granted":{}}}"#, pane.is_some_and(|pane| granted(probe, pane))))
}

pub fn status(pane: PrivacyPane, fresh: bool, in_process: bool) -> GrantStatus {
    if in_process {
        return GrantStatus::Granted;
    }
    if fresh && relaunch_likely_after_grant(pane) {
        return GrantStatus::NeedsRelaunch;
    }
    if fresh { GrantStatus::Granted } else { GrantStatus::NotGranted }
}

pub type Read = Rc<dyn Fn(PrivacyPane) -> LocalBoxFuture<'static, Reading>>;

/// Windows and Linux apply a grant to the running process, so the live reading asks this
/// process only and `fresh` repeats its answer; no grant there ever needs a relaunch.
pub fn live_read(probe: Arc<dyn PermissionProbe>) -> Read {
    Rc::new(move |pane| {
        let in_process = granted(probe.as_ref(), pane);
        Box::pin(async move { Reading { fresh: in_process, in_process } })
    })
}

/// Main actor only.
pub struct GrantMonitor {
    on_status: RefCell<Rc<dyn Fn(GrantStatus)>>,
    read: Read,
    idle_interval: Duration,
    fast_interval: Duration,
    fast_until: Rc<Cell<Instant>>,
    task: RefCell<Option<JoinHandle<()>>>,
}

impl GrantMonitor {
    pub fn new(read: Read) -> Self {
        Self::with_intervals(read, Duration::from_millis(750), Duration::from_millis(250))
    }

    pub fn with_intervals(read: Read, idle_interval: Duration, fast_interval: Duration) -> Self {
        Self {
            on_status: RefCell::new(Rc::new(|_| {})),
            read,
            idle_interval,
            fast_interval,
            fast_until: Rc::new(Cell::new(Instant::now())),
            task: RefCell::new(None),
        }
    }

    pub fn set_on_status(&self, on_status: impl Fn(GrantStatus) + 'static) {
        *self.on_status.borrow_mut() = Rc::new(on_status);
    }

    pub fn start(&self, pane: PrivacyPane) {
        self.stop();
        let read = self.read.clone();
        let on_status = self.on_status.borrow().clone();
        let fast_until = self.fast_until.clone();
        let (idle, fast) = (self.idle_interval, self.fast_interval);
        *self.task.borrow_mut() = Some(tokio::task::spawn_local(async move {
            let mut last = None;
            loop {
                let reading = read(pane).await;
                let current = status(pane, reading.fresh, reading.in_process);
                if last != Some(current) {
                    last = Some(current);
                    on_status(current);
                }
                if current == GrantStatus::Granted {
                    return;
                }
                tokio::time::sleep(if Instant::now() < fast_until.get() { fast } else { idle }).await;
            }
        }));
    }

    /// The settings window lost focus or the app became active: poll fast for five seconds.
    pub fn note_dropped(&self) {
        self.fast_until.set(Instant::now() + Duration::from_secs(5));
    }

    pub fn stop(&self) {
        if let Some(task) = self.task.borrow_mut().take() {
            task.abort();
        }
    }
}

impl Drop for GrantMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}
