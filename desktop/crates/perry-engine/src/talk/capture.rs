//! `App/Talk/TalkObservationCapture.swift`: what Perry reads from the screen
//! for one talk or ask turn.
//!
//! The Mac reads the element tree in process (AX) and falls back to a screen
//! worker. Here the worker (cua-driver over UI Automation or AT-SPI) goes
//! first, and the local observer (the platform's elements around the pointer
//! and its window capture) is the fallback when no worker can read the window.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use perry_brain::error::BrainError;
use perry_drivers::ScreenWorker;
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenTargetHint, ScreenWorkerScope};
use perry_guide::guide_plan::{GuideError, GuideObservation};
use perry_platform::geometry::Point;

use crate::agent::worker_lease::{ScreenWorkers, with_worker};
use crate::talk::observer::LocalTalkObserver;

/// `ScreenGuideTreeReader(worker:targetStore:).observe()`, which the guide owns.
pub type BundleIdLookup = Rc<dyn Fn(&ScreenTargetHint) -> Option<String>>;
pub type TreeReader = Rc<
    dyn Fn(Arc<dyn ScreenWorker>, ScreenTargetHint) -> LocalBoxFuture<'static, Result<GuideObservation, GuideError>>,
>;

/// `TalkObservationCapture`.
#[derive(Clone)]
pub struct TalkObservationCapture {
    pub workers: Arc<dyn ScreenWorkers>,
    pub target_hint: Rc<dyn Fn() -> ScreenTargetHint>,
    pub app_bundle_id: BundleIdLookup,
    pub read_tree: TreeReader,
    pub local: LocalTalkObserver,
    pub pointer: Rc<dyn Fn() -> Option<Point>>,
}

enum WorkerFailure {
    Guide(GuideError),
    Brain(BrainError),
}

impl TalkObservationCapture {
    pub async fn capture(&self) -> Result<GuideObservation, GuideError> {
        let hint = (self.target_hint)();
        let resources: BTreeSet<BackgroundTaskResource> =
            (self.app_bundle_id)(&hint).map(BackgroundTaskResource::Application).into_iter().collect();
        let read_tree = self.read_tree.clone();
        let target = hint.clone();
        let mut failure = None;
        let read = with_worker(self.workers.as_ref(), ScreenWorkerScope::Dictation, resources, |worker| async {
            read_tree(worker, target).await.map_err(|error| {
                let message = error.to_string();
                failure = Some(error);
                BrainError::Other(message)
            })
        })
        .await;
        let failure = match read {
            Ok(observation) => return Ok(observation),
            Err(error) => failure.map_or(WorkerFailure::Brain(error), WorkerFailure::Guide),
        };
        match failure {
            WorkerFailure::Guide(GuideError::Cancelled) | WorkerFailure::Brain(BrainError::Cancelled) => {
                Err(GuideError::Cancelled)
            }
            WorkerFailure::Guide(error @ GuideError::Planner(_)) => Err(error),
            WorkerFailure::Guide(_) | WorkerFailure::Brain(_) => self.local.observe(&hint, (self.pointer)()).await,
        }
    }
}
