use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::accessibility::{Accessibility, AppChange, FocusedElement, MenuItem, NearbyElement};
use crate::geometry::Point;
use crate::service::{Events, ServiceError, ServiceResult};
use crate::testing::events::EventSource;
use crate::workspace::AppRef;

#[derive(Debug, Default)]
pub struct MemoryAccessibility {
    pub focused: Mutex<Option<FocusedElement>>,
    pub value: Mutex<Option<String>>,
    pub document: Mutex<Option<PathBuf>>,
    pub menus: BTreeMap<String, Vec<MenuItem>>,
    /// What `elements_at` returns for any app and point, with the calls it was asked.
    pub nearby: Mutex<Vec<NearbyElement>>,
    pub nearby_asked: Mutex<Vec<(AppRef, Point)>>,
    pub denied: bool,
    source: EventSource<AppChange>,
}

impl MemoryAccessibility {
    fn allowed(&self) -> ServiceResult<()> {
        if self.denied {
            return Err(ServiceError::Denied("accessibility is not allowed".into()));
        }
        Ok(())
    }

    pub fn send(&self, change: AppChange) {
        self.source.send(change);
    }
}

impl Accessibility for MemoryAccessibility {
    fn focused_element(&self) -> ServiceResult<Option<FocusedElement>> {
        self.allowed()?;
        Ok(self.focused.lock().unwrap().clone())
    }

    fn focused_value(&self) -> ServiceResult<Option<String>> {
        self.allowed()?;
        Ok(self.value.lock().unwrap().clone())
    }

    fn set_focused_value(&self, value: &str) -> ServiceResult<()> {
        self.allowed()?;
        *self.value.lock().unwrap() = Some(value.into());
        Ok(())
    }

    fn focused_document_path(&self) -> ServiceResult<Option<PathBuf>> {
        self.allowed()?;
        Ok(self.document.lock().unwrap().clone())
    }

    fn app_menu(&self, app: &AppRef) -> ServiceResult<Vec<MenuItem>> {
        self.allowed()?;
        Ok(self.menus.get(&app.id).cloned().unwrap_or_default())
    }

    fn elements_at(&self, app: &AppRef, point: Point) -> ServiceResult<Vec<NearbyElement>> {
        self.allowed()?;
        self.nearby_asked.lock().unwrap().push((app.clone(), point));
        Ok(self.nearby.lock().unwrap().clone())
    }

    fn app_change_events(&self) -> Events<AppChange> {
        self.source.subscribe()
    }
}
