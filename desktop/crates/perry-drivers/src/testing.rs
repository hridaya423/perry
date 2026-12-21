//! A scripted [`ScreenWorker`] for engine tests.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use perry_runtimes::runtime_types::StepResult;
use tokio::sync::Semaphore;

use crate::models::computer_action::ComputerAction;
use crate::models::screen::{
    BackgroundTaskResource, ScreenCapturedWindow, ScreenTargetHint, ScreenWindowTarget, ScreenWorkerError,
};
use crate::screen_worker::{ScreenWorker, WorkerResult};

/// Returns the scripted windows in order (the last one repeats), records
/// every call, and fails the next call when `fail_next` is set. With a
/// `gate`, each `execute` waits for one permit before it finishes, so a test
/// can hold an action in flight.
#[derive(Debug, Default)]
pub struct FakeScreenWorker {
    pub windows: Mutex<Vec<ScreenCapturedWindow>>,
    pub executed: Mutex<Vec<ComputerAction>>,
    pub inserted: Mutex<Vec<(String, ScreenTargetHint)>>,
    pub claims: Mutex<Vec<BTreeSet<BackgroundTaskResource>>>,
    pub fail_next: Mutex<Option<ScreenWorkerError>>,
    pub retired: Mutex<bool>,
    pub gate: Option<Arc<Semaphore>>,
}

impl FakeScreenWorker {
    fn admit(&self) -> WorkerResult<()> {
        if *self.retired.lock().unwrap() {
            return Err(ScreenWorkerError::Retired);
        }
        match self.fail_next.lock().unwrap().take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn window(&self) -> WorkerResult<ScreenCapturedWindow> {
        let mut windows = self.windows.lock().unwrap();
        match windows.len() {
            0 => Err(ScreenWorkerError::Driver(crate::models::screen::ScreenDriverError::NoTargetWindow)),
            1 => Ok(windows[0].clone()),
            _ => Ok(windows.remove(0)),
        }
    }
}

impl ScreenWorker for FakeScreenWorker {
    fn capture<'a>(
        &'a self,
        _target: Option<&'a ScreenTargetHint>,
        include_screenshot: bool,
    ) -> BoxFuture<'a, WorkerResult<ScreenCapturedWindow>> {
        let result = self.admit().and_then(|()| self.window()).map(|mut window| {
            if !include_screenshot {
                window.screenshot_data.clear();
            }
            window
        });
        Box::pin(async move { result })
    }

    fn execute<'a>(&'a self, action: &'a ComputerAction) -> BoxFuture<'a, WorkerResult<StepResult>> {
        Box::pin(async move {
            self.admit()?;
            if let Some(gate) = &self.gate {
                gate.acquire().await.map_err(|_| ScreenWorkerError::Retired)?.forget();
            }
            self.executed.lock().unwrap().push(action.clone());
            Ok(StepResult {
                step_id: action.step_id.clone(),
                success: true,
                message: action.operation.default_message(),
            })
        })
    }

    fn insert_text<'a>(
        &'a self,
        text: &'a str,
        target: &'a ScreenTargetHint,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>> {
        let result = self.admit().and_then(|()| self.window()).map(|window| {
            self.inserted.lock().unwrap().push((text.into(), target.clone()));
            window.target
        });
        Box::pin(async move { result })
    }

    fn probe_target<'a>(
        &'a self,
        _target: Option<&'a ScreenTargetHint>,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>> {
        let result = self.admit().and_then(|()| self.window()).map(|window| window.target);
        Box::pin(async move { result })
    }

    fn claim_resources<'a>(
        &'a self,
        resources: &'a BTreeSet<BackgroundTaskResource>,
    ) -> BoxFuture<'a, WorkerResult<()>> {
        let result = self.admit().map(|()| self.claims.lock().unwrap().push(resources.clone()));
        Box::pin(async move { result })
    }

    fn retire(&self) -> BoxFuture<'_, WorkerResult<()>> {
        let result = if std::mem::replace(&mut *self.retired.lock().unwrap(), true) {
            Err(ScreenWorkerError::Retired)
        } else {
            Ok(())
        };
        Box::pin(async move { result })
    }
}
