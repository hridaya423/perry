use std::sync::Mutex;

use futures::future::BoxFuture;

use crate::service::{Events, ServiceError, ServiceResult};
use crate::testing::events::EventSource;
use crate::updater::{AvailableUpdate, UpdateStatus, Updater};

/// Offers `available` once checked; download and apply follow the real order.
#[derive(Debug, Default)]
pub struct ScriptedUpdater {
    pub available: Option<AvailableUpdate>,
    pub downloaded: Mutex<bool>,
    pub applied: Mutex<bool>,
    source: EventSource<UpdateStatus>,
}

impl Updater for ScriptedUpdater {
    fn check(&self) -> BoxFuture<'_, ServiceResult<Option<AvailableUpdate>>> {
        self.source.send(UpdateStatus::Checking);
        let status = self.available.clone().map_or(UpdateStatus::UpToDate, UpdateStatus::Available);
        self.source.send(status);
        let available = self.available.clone();
        Box::pin(async move { Ok(available) })
    }

    fn download(&self) -> BoxFuture<'_, ServiceResult<()>> {
        let result = match &self.available {
            Some(update) => {
                *self.downloaded.lock().unwrap() = true;
                self.source.send(UpdateStatus::ReadyToApply(update.clone()));
                Ok(())
            }
            None => Err(ServiceError::Failed("no update to download".into())),
        };
        Box::pin(async move { result })
    }

    fn apply_on_restart(&self) -> ServiceResult<()> {
        if !*self.downloaded.lock().unwrap() {
            return Err(ServiceError::Failed("nothing downloaded".into()));
        }
        *self.applied.lock().unwrap() = true;
        Ok(())
    }

    fn status(&self) -> Events<UpdateStatus> {
        self.source.subscribe()
    }
}
