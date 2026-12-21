use std::sync::Mutex;

use crate::service::ServiceResult;
use crate::url_opener::{SettingsTarget, UrlOpener};

#[derive(Debug, Default)]
pub struct RecordingUrlOpener {
    pub opened: Mutex<Vec<String>>,
    pub settings: Mutex<Vec<SettingsTarget>>,
}

impl UrlOpener for RecordingUrlOpener {
    fn open(&self, url: &str) -> ServiceResult<()> {
        self.opened.lock().unwrap().push(url.into());
        Ok(())
    }

    fn open_settings(&self, target: SettingsTarget) -> ServiceResult<()> {
        self.settings.lock().unwrap().push(target);
        Ok(())
    }
}
