//! `ScreenGuideTreeReader`: the guide engine's eyes, a screen worker reading one window.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use perry_drivers::models::screen::{ScreenDriverError, ScreenTargetHint, ScreenWindowTarget, ScreenWorkerError};
use perry_drivers::screen_worker::{ScreenWorker, WorkerResult};
use perry_guide::ax_models::{AXElementFrame, AXSnapshot};
use perry_guide::guide_plan::{GuideError, GuideObservation, GuideObserving, GuideResult};

/// `ScreenGuideTargetStore`: the window the guide is reading.
#[derive(Debug, Default)]
pub struct ScreenGuideTargetStore {
    hint: Mutex<Option<ScreenTargetHint>>,
}

impl ScreenGuideTargetStore {
    pub fn set(&self, hint: Option<ScreenTargetHint>) {
        *self.hint.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = hint;
    }

    pub fn current(&self) -> Option<ScreenTargetHint> {
        self.hint.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }
}

pub struct ScreenGuideTreeReader {
    pub worker: Arc<dyn ScreenWorker>,
    pub target_store: Arc<ScreenGuideTargetStore>,
}

fn bounds(target: &ScreenWindowTarget) -> AXElementFrame {
    AXElementFrame { x: target.x, y: target.y, width: target.width, height: target.height }
}

fn guide_error(error: ScreenWorkerError) -> GuideError {
    GuideError::other(error)
}

impl ScreenGuideTreeReader {
    pub fn new(worker: Arc<dyn ScreenWorker>, target_store: Arc<ScreenGuideTargetStore>) -> Self {
        Self { worker, target_store }
    }

    /// Reads with the stored target; a stale window ID is retried once by process and title.
    async fn rebinding_stale_window<'a, T>(
        &'a self,
        hint: Option<ScreenTargetHint>,
        read: impl Fn(Option<ScreenTargetHint>) -> BoxFuture<'a, WorkerResult<T>>,
    ) -> WorkerResult<T> {
        match read(hint.clone()).await {
            Err(ScreenWorkerError::Driver(ScreenDriverError::NoTargetWindow)) => {
                let Some(hint) = hint.filter(|hint| {
                    hint.window_id.is_some()
                        && hint.process_id.is_some()
                        && hint.window_title.as_deref().is_some_and(|title| !title.trim().is_empty())
                }) else {
                    return Err(ScreenWorkerError::Driver(ScreenDriverError::NoTargetWindow));
                };
                read(Some(ScreenTargetHint {
                    bundle_id: hint.bundle_id,
                    process_id: hint.process_id,
                    window_id: None,
                    window_title: hint.window_title,
                }))
                .await
            }
            other => other,
        }
    }

    async fn observation(&self, include_screenshot: bool) -> GuideResult<GuideObservation> {
        let hint = self.target_store.current();
        let worker = self.worker.clone();
        let capture = self
            .rebinding_stale_window(hint, move |hint| {
                let worker = worker.clone();
                Box::pin(async move { worker.capture(hint.as_ref(), include_screenshot).await })
            })
            .await
            .map_err(guide_error)?;
        let Some(snapshot) = capture.accessibility_snapshot_model.clone() else {
            perry_platform::log::warning(
                "ai.perry.guide",
                "guide",
                &format!(
                    "guide capture of pid {} window {} came back without an accessibility tree: the snapshot did not finish in time or the app was busy; shown as noTargetWindow, as on the Mac",
                    capture.target.process_id, capture.target.window_id
                ),
            );
            return Err(guide_error(ScreenWorkerError::Driver(ScreenDriverError::NoTargetWindow)));
        };
        let target = capture.target.clone();
        self.target_store.set(Some(target.hint()));
        let mut observation = GuideObservation::new(snapshot)
            .identified(Some(target.process_id), Some(target.window_id), Some(target.connection_generation))
            .with_window_bounds(bounds(&target));
        if !capture.screenshot_data.is_empty() {
            observation = observation.with_screenshot(capture.screenshot_data.clone(), &capture.screenshot_mime_type);
        }
        if let Some(id) = &capture.snapshot_id {
            observation = observation.with_observation_id(id.clone());
        }
        Ok(observation)
    }
}

/// `ForegroundTaskController+Routine.swift:38-42`: a routine replays against the window
/// the guide's tree reader observes for the routine's app, with its identity and screenshot.
pub fn routine_observer() -> crate::tasks::foreground::RoutineObserver {
    Arc::new(|worker, hint| {
        Box::pin(async move {
            let targets = Arc::new(ScreenGuideTargetStore::default());
            targets.set(Some(hint));
            ScreenGuideTreeReader::new(worker, targets).observe().await.map_err(|error| error.to_string())
        })
    })
}

impl GuideObserving for ScreenGuideTreeReader {
    fn observe(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        Box::pin(self.observation(true))
    }

    fn observe_elements(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        Box::pin(self.observation(false))
    }

    fn probe_target(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        Box::pin(async move {
            let hint = self.target_store.current();
            let worker = self.worker.clone();
            let target = self
                .rebinding_stale_window(hint, move |hint| {
                    let worker = worker.clone();
                    Box::pin(async move { worker.probe_target(hint.as_ref()).await })
                })
                .await
                .map_err(guide_error)?;
            self.target_store.set(Some(target.hint()));
            Ok(GuideObservation::new(AXSnapshot::new(target.bundle_id.clone(), target.title.clone(), Vec::new()))
                .identified(Some(target.process_id), Some(target.window_id), Some(target.connection_generation))
                .with_window_bounds(bounds(&target)))
        })
    }

    fn await_ui_change(&self, within: Duration) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            tokio::time::sleep(within.min(Duration::from_millis(250))).await;
            false
        })
    }
}
