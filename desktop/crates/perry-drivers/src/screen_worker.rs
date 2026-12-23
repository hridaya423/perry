//! What a task holds while it controls the screen: `ScreenWorkerHandle`.

use std::collections::BTreeSet;

use futures::future::BoxFuture;
use perry_runtimes::runtime_types::StepResult;

use crate::models::computer_action::ComputerAction;
use crate::models::screen::{
    BackgroundTaskResource, ScreenCapturedWindow, ScreenTargetHint, ScreenWindowTarget, ScreenWorkerError,
};

pub type WorkerResult<T> = Result<T, ScreenWorkerError>;

/// One allocation of a screen driver. Every call after `retire` fails with
/// [`ScreenWorkerError::Retired`].
pub trait ScreenWorker: Send + Sync {
    fn capture<'a>(
        &'a self,
        target: Option<&'a ScreenTargetHint>,
        include_screenshot: bool,
    ) -> BoxFuture<'a, WorkerResult<ScreenCapturedWindow>>;
    fn execute<'a>(&'a self, action: &'a ComputerAction) -> BoxFuture<'a, WorkerResult<StepResult>>;
    fn insert_text<'a>(
        &'a self,
        text: &'a str,
        target: &'a ScreenTargetHint,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>>;
    fn probe_target<'a>(
        &'a self,
        target: Option<&'a ScreenTargetHint>,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>>;
    fn claim_resources<'a>(
        &'a self,
        resources: &'a BTreeSet<BackgroundTaskResource>,
    ) -> BoxFuture<'a, WorkerResult<()>>;
    fn retire(&self) -> BoxFuture<'_, WorkerResult<()>>;
}
