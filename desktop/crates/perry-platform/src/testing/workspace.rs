use std::sync::Mutex;

use crate::geometry::Point;
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::{AppRef, Window, Workspace, check_url_for};

/// Apps and windows set by the test. `activate` brings the app to the front and records it;
/// `open_url_in` records the URL in `opened` and activates the app.
#[derive(Debug, Default)]
pub struct MemoryWorkspace {
    pub apps: Mutex<Vec<AppRef>>,
    pub windows: Mutex<Vec<Window>>,
    pub front: Mutex<Option<AppRef>>,
    pub activated: Mutex<Vec<AppRef>>,
    pub opened: Mutex<Vec<(AppRef, String)>>,
    pub process_id: u32,
}

impl Workspace for MemoryWorkspace {
    fn frontmost(&self) -> Option<AppRef> {
        self.front.lock().unwrap().clone()
    }

    fn running_apps(&self) -> Vec<AppRef> {
        self.apps.lock().unwrap().clone()
    }

    fn windows(&self) -> Vec<Window> {
        let mut windows = self.windows.lock().unwrap().clone();
        windows.sort_by_key(|window| window.z);
        windows
    }

    fn window_at(&self, point: Point) -> Option<Window> {
        self.windows().into_iter().find(|window| window.is_on_screen && window.frame.contains(point))
    }

    fn activate(&self, app: &AppRef) -> ServiceResult<()> {
        if !self.apps.lock().unwrap().contains(app) {
            return Err(ServiceError::Failed(format!("{} is not running", app.name)));
        }
        *self.front.lock().unwrap() = Some(app.clone());
        self.activated.lock().unwrap().push(app.clone());
        Ok(())
    }

    fn open_url_in(&self, app: &AppRef, url: &str) -> ServiceResult<()> {
        check_url_for(app, url)?;
        self.activate(app)?;
        self.opened.lock().unwrap().push((app.clone(), url.to_owned()));
        Ok(())
    }

    fn current_process_id(&self) -> u32 {
        self.process_id
    }
}
