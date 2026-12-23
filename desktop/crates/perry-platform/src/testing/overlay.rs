use std::sync::{Arc, Mutex};

use crate::geometry::Rect;
use crate::overlay::{DisplayList, OverlaySurface, OverlaySurfaces};
use crate::service::{ServiceError, ServiceResult};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct SurfaceRecord {
    pub display_id: String,
    pub frame: Rect,
    pub submitted: Vec<DisplayList>,
    pub visible: bool,
    pub excluded_from_capture: bool,
}

/// Records what each surface was asked to show.
#[derive(Debug, Default)]
pub struct RecordingOverlaySurfaces {
    pub frames: Vec<(String, Rect)>,
    pub surfaces: Arc<Mutex<Vec<SurfaceRecord>>>,
}

struct RecordingSurface {
    index: usize,
    frame: Rect,
    surfaces: Arc<Mutex<Vec<SurfaceRecord>>>,
}

impl OverlaySurface for RecordingSurface {
    fn frame(&self) -> Rect {
        self.frame
    }

    fn submit(&mut self, list: DisplayList) -> ServiceResult<()> {
        self.surfaces.lock().unwrap()[self.index].submitted.push(list);
        Ok(())
    }

    fn set_visible(&mut self, visible: bool) {
        self.surfaces.lock().unwrap()[self.index].visible = visible;
    }

    fn exclude_from_capture(&mut self, exclude: bool) -> ServiceResult<()> {
        self.surfaces.lock().unwrap()[self.index].excluded_from_capture = exclude;
        Ok(())
    }
}

impl RecordingOverlaySurfaces {
    fn record(&self, display_id: &str, panel: Option<Rect>) -> ServiceResult<Box<dyn OverlaySurface>> {
        let display = self
            .frames
            .iter()
            .find(|(id, _)| id == display_id)
            .map(|(_, frame)| *frame)
            .ok_or_else(|| ServiceError::NotAvailable(format!("no display {display_id}")))?;
        let frame = panel.unwrap_or(display);
        let mut surfaces = self.surfaces.lock().unwrap();
        surfaces.push(SurfaceRecord { display_id: display_id.into(), frame, ..SurfaceRecord::default() });
        Ok(Box::new(RecordingSurface { index: surfaces.len() - 1, frame, surfaces: self.surfaces.clone() }))
    }
}

impl OverlaySurfaces for RecordingOverlaySurfaces {
    fn create(&self, display_id: &str) -> ServiceResult<Box<dyn OverlaySurface>> {
        self.record(display_id, None)
    }

    fn create_panel(&self, display_id: &str, frame: Rect) -> ServiceResult<Box<dyn OverlaySurface>> {
        self.record(display_id, Some(frame))
    }
}
