//! `AgentObservationStore`: per-run window targets and the last observation,
//! shared by the screen, draw and ui tools.

use std::collections::HashMap;
use std::sync::Mutex;

use perry_brain::geometry::{CgPoint, CgRect, CgSize};
use perry_brain::talk::deixis_resolver::ObservedElement;
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_drivers::models::screen::{ScreenElementDetail, ScreenTargetHint, ScreenWindowTarget};
use perry_guide::ax_models::{AXElement, AXSensitivity};
use perry_guide::guide_plan::GuideObservation;
use uuid::Uuid;

/// `AgentObservationStore.Snapshot`. Frames are screen points with a top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub index: ElementIndex,
    pub window: Option<ScreenWindowTarget>,
    pub screenshot_data: Option<Vec<u8>>,
    pub window_bounds: Option<CgRect>,
    pub image_size: Option<CgSize>,
    pub driver_scale: f64,
}

impl Snapshot {
    pub fn new(index: ElementIndex) -> Self {
        Self { index, window: None, screenshot_data: None, window_bounds: None, image_size: None, driver_scale: 1.0 }
    }

    pub fn screen_point(&self, point: CgPoint) -> CgPoint {
        let (Some(bounds), Some(size)) = (self.window_bounds, self.image_size) else { return point };
        if size.width <= 0.0 {
            return point;
        }
        let scale = size.width / bounds.width();
        CgPoint::new(bounds.min_x() + point.x / scale, bounds.min_y() + point.y / scale)
    }

    pub fn image_rect(&self, rect: CgRect) -> CgRect {
        let (Some(bounds), Some(size)) = (self.window_bounds, self.image_size) else { return rect };
        if size.width <= 0.0 || bounds.width() <= 0.0 {
            return rect;
        }
        let scale = size.width / bounds.width();
        CgRect::new(
            (rect.min_x() - bounds.min_x()) * scale,
            (rect.min_y() - bounds.min_y()) * scale,
            rect.width() * scale,
            rect.height() * scale,
        )
    }
}

#[derive(Debug, Clone, Default)]
struct Context {
    target: Option<ScreenTargetHint>,
    snapshot: Option<Snapshot>,
}

#[derive(Debug, Default)]
struct State {
    contexts: HashMap<Uuid, Context>,
    generations: HashMap<Uuid, u64>,
}

/// The error `prepareCapture` throws when no window is known for the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetRequired;

impl std::fmt::Display for TargetRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Choose a window or specify an application before asking Perry to inspect it.")
    }
}

impl std::error::Error for TargetRequired {}

#[derive(Debug, Default)]
pub struct AgentObservationStore {
    state: Mutex<State>,
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value.map(perry_core::text::trim).filter(|value| !value.is_empty()).map(str::to_owned)
}

fn same_ignoring_case(a: Option<&str>, b: &str) -> bool {
    a.is_some_and(|a| a.to_lowercase() == b.to_lowercase())
}

impl AgentObservationStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set_target(&self, target: ScreenTargetHint, run_id: Uuid) {
        self.lock().contexts.insert(run_id, Context { target: Some(target), snapshot: None });
    }

    /// The window to capture for `run_id`: the one named, else the run's last target.
    pub fn prepare_capture(
        &self,
        run_id: Uuid,
        bundle_id: Option<&str>,
        window_title: Option<&str>,
    ) -> Result<ScreenTargetHint, TargetRequired> {
        let mut state = self.lock();
        let bundle_id = trimmed(bundle_id);
        let window_title = trimmed(window_title);
        let previous = state.contexts.get(&run_id).and_then(|context| context.target.clone());
        let previous_bundle = previous.as_ref().and_then(|hint| hint.bundle_id.as_deref());
        let previous_title = previous.as_ref().and_then(|hint| hint.window_title.as_deref());
        let same_app = bundle_id.as_deref().is_none_or(|id| same_ignoring_case(previous_bundle, id));
        let same_window = window_title.as_deref().is_none_or(|title| same_ignoring_case(previous_title, title));
        let hint = ScreenTargetHint {
            bundle_id: bundle_id.or_else(|| previous_bundle.map(str::to_owned)),
            process_id: if same_app { previous.as_ref().and_then(|hint| hint.process_id) } else { None },
            window_id: if same_app && same_window { previous.as_ref().and_then(|hint| hint.window_id) } else { None },
            window_title: window_title.or_else(|| if same_app { previous_title.map(str::to_owned) } else { None }),
        };
        if hint.bundle_id.is_none() && hint.process_id.is_none() && hint.window_id.is_none() {
            return Err(TargetRequired);
        }
        state.contexts.insert(run_id, Context { target: Some(hint.clone()), snapshot: None });
        Ok(hint)
    }

    pub fn store(&self, snapshot: Snapshot, run_id: Uuid) {
        let mut state = self.lock();
        let target = snapshot
            .window
            .as_ref()
            .map(ScreenWindowTarget::hint)
            .or_else(|| state.contexts.get(&run_id).and_then(|context| context.target.clone()));
        state.contexts.insert(run_id, Context { target, snapshot: Some(snapshot) });
    }

    pub fn snapshot(&self, run_id: Uuid) -> Option<Snapshot> {
        self.lock().contexts.get(&run_id).and_then(|context| context.snapshot.clone())
    }

    pub fn remove(&self, run_id: Uuid) {
        let mut state = self.lock();
        state.contexts.remove(&run_id);
        state.generations.remove(&run_id);
    }

    pub fn restart_ids(&self, run_id: Uuid) -> String {
        self.lock().generations.insert(run_id, 1);
        "e".into()
    }

    pub fn next_id_prefix(&self, run_id: Uuid) -> String {
        let mut state = self.lock();
        let generation = state.generations.get(&run_id).copied().unwrap_or(0) + 1;
        state.generations.insert(run_id, generation);
        if generation == 1 { "e".into() } else { format!("v{generation}e") }
    }

    pub fn screen_point(&self, point: CgPoint, run_id: Uuid) -> CgPoint {
        self.snapshot(run_id).map_or(point, |snapshot| snapshot.screen_point(point))
    }

    pub fn resolve_element(&self, element_id: &str, run_id: Uuid) -> Option<ObservedElement> {
        self.snapshot(run_id).and_then(|snapshot| snapshot.index.element(element_id).cloned())
    }
}

/// `ObservedElement(_ element: AXElement, windowID:detail:)`.
pub fn observed_element(element: &AXElement, window_id: i64, detail: Option<&ScreenElementDetail>) -> ObservedElement {
    ObservedElement {
        id: element.stable_id.clone(),
        role: element.raw_role.clone().unwrap_or_else(|| format!("AX{}", element.role.raw_value())),
        label: element.label.clone().unwrap_or_default(),
        frame: CgRect::new(element.frame.x, element.frame.y, element.frame.width, element.frame.height),
        window_id,
        value: detail.and_then(|detail| detail.value.clone()),
    }
}

/// `GuideObservation.observedElements`: every element except secure ones.
pub fn observed_elements(observation: &GuideObservation) -> Vec<ObservedElement> {
    let window_id = observation.window_id.unwrap_or(0);
    observation
        .snapshot
        .elements
        .iter()
        .filter(|element| element.sensitivity != AXSensitivity::Secure)
        .map(|element| observed_element(element, window_id, None))
        .collect()
}

/// `CGRect` operations the tools use that `perry_brain::geometry` does not have.
pub mod rect {
    use perry_brain::geometry::{CgPoint, CgRect};

    pub fn mid(rect: &CgRect) -> CgPoint {
        CgPoint::new((rect.min_x() + rect.max_x()) / 2.0, (rect.min_y() + rect.max_y()) / 2.0)
    }

    /// `CGRect.intersection`; `None` for the null rectangle.
    pub fn intersection(a: &CgRect, b: &CgRect) -> Option<CgRect> {
        let (x, y) = (a.min_x().max(b.min_x()), a.min_y().max(b.min_y()));
        let (right, bottom) = (a.max_x().min(b.max_x()), a.max_y().min(b.max_y()));
        if x > right || y > bottom {
            return None;
        }
        Some(CgRect::new(x, y, right - x, bottom - y))
    }

    pub fn intersects(a: &CgRect, b: &CgRect) -> bool {
        intersection(a, b).is_some()
    }

    pub fn offset(rect: &CgRect, dx: f64, dy: f64) -> CgRect {
        CgRect::new(rect.min_x() + dx, rect.min_y() + dy, rect.width(), rect.height())
    }

    pub fn inset(rect: &CgRect, dx: f64, dy: f64) -> CgRect {
        CgRect::new(rect.min_x() + dx, rect.min_y() + dy, rect.width() - 2.0 * dx, rect.height() - 2.0 * dy)
    }

    pub fn is_empty(rect: &CgRect) -> bool {
        rect.width() == 0.0 || rect.height() == 0.0
    }
}
