//! `App/Talk/LocalTalkObserver.swift`: reads the window a talk turn is about
//! without a screen driver, through the platform's window list, its elements
//! around the pointer and window capture.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use perry_drivers::cua::window_state::{ax_guide_role, ax_guide_role_is_actionable};
use perry_drivers::models::screen::ScreenTargetHint;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot};
use perry_guide::guide_plan::{GuideError, GuideObservation, GuideTargetValidator};
use perry_platform::accessibility::{Accessibility, NearbyElement};
use perry_platform::geometry::Point;
use perry_platform::image_codec::{Image, ImageCodec};
use perry_platform::window_capture::WindowCapture;
use perry_platform::workspace::{AppRef, Window, Workspace};

pub const OVERALL_TIMEOUT: Duration = Duration::from_secs(4);
pub const SCREENSHOT_MAX_POINTS: f64 = 1600.0;
pub const JPEG_QUALITY: f32 = 0.75;

/// `LocalTalkObserver.Failure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObserveFailure {
    NoTargetWindow,
    Timeout,
}

impl fmt::Display for ObserveFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoTargetWindow => "noTargetWindow",
            Self::Timeout => "timeout",
        })
    }
}

impl std::error::Error for ObserveFailure {}

/// `resolveWindow(hint:anchor:)`: the hinted window if it is on screen, else
/// the frontmost window under the pointer, else the hinted process's window,
/// else the frontmost app's. Perry's own windows never count.
pub fn resolve_window(
    windows: &[Window],
    hint: &ScreenTargetHint,
    anchor: Option<Point>,
    own_process_id: u32,
    frontmost: Option<&AppRef>,
) -> Option<Window> {
    if let Some(window_id) = hint.window_id
        && let Some(window) =
            windows.iter().find(|window| i64::try_from(window.id) == Ok(window_id) && window.is_on_screen)
    {
        return Some(window.clone());
    }
    let mut on_screen: Vec<&Window> =
        windows.iter().filter(|window| window.is_on_screen && window.app.process_id != own_process_id).collect();
    on_screen.sort_by_key(|window| window.z);
    let first =
        |predicate: &dyn Fn(&Window) -> bool| on_screen.iter().find(|window| predicate(window)).map(|w| (*w).clone());
    anchor
        .and_then(|anchor| first(&|window| window.frame.contains(anchor)))
        .or_else(|| {
            let pid = u32::try_from(hint.process_id?).ok()?;
            first(&|window| window.app.process_id == pid)
        })
        .or_else(|| {
            let app = frontmost.filter(|app| app.process_id != own_process_id)?;
            first(&|window| window.app.process_id == app.process_id)
        })
}

/// `LocalTalkObserver`.
#[derive(Clone)]
pub struct LocalTalkObserver {
    workspace: Arc<dyn Workspace>,
    accessibility: Arc<dyn Accessibility>,
    capture: Arc<dyn WindowCapture>,
    codec: Arc<dyn ImageCodec>,
}

impl LocalTalkObserver {
    pub fn new(
        workspace: Arc<dyn Workspace>,
        accessibility: Arc<dyn Accessibility>,
        capture: Arc<dyn WindowCapture>,
        codec: Arc<dyn ImageCodec>,
    ) -> Self {
        Self { workspace, accessibility, capture, codec }
    }

    /// The window and its screenshot. A protected window is refused before
    /// anything is captured.
    pub async fn observe(
        &self,
        hint: &ScreenTargetHint,
        anchor: Option<Point>,
    ) -> Result<GuideObservation, GuideError> {
        match tokio::time::timeout(OVERALL_TIMEOUT, self.observation(hint, anchor)).await {
            Ok(result) => result,
            Err(_) => Err(GuideError::other(ObserveFailure::Timeout)),
        }
    }

    async fn observation(
        &self,
        hint: &ScreenTargetHint,
        anchor: Option<Point>,
    ) -> Result<GuideObservation, GuideError> {
        let frontmost = self.workspace.frontmost();
        let window = resolve_window(
            &self.workspace.windows(),
            hint,
            anchor,
            self.workspace.current_process_id(),
            frontmost.as_ref(),
        )
        .ok_or_else(|| GuideError::other(ObserveFailure::NoTargetWindow))?;
        let window_id = i64::try_from(window.id).map_err(|_| GuideError::other(ObserveFailure::NoTargetWindow))?;
        let mut observation =
            GuideObservation::new(AXSnapshot::new(window.app.id.clone(), window.title.clone(), Vec::new()))
                .with_observation_id(format!(
                    "local-{window_id}-{}",
                    (perry_core::date::Date::now().unix() * 1000.0) as i64
                ))
                .identified(i32::try_from(window.app.process_id).ok(), Some(window_id), None)
                .with_window_bounds(AXElementFrame {
                    x: window.frame.x,
                    y: window.frame.y,
                    width: window.frame.width,
                    height: window.frame.height,
                });
        GuideTargetValidator::require_unprotected(&observation).map_err(GuideError::Planner)?;
        let anchor = anchor.unwrap_or_else(|| Point::new(window.frame.mid_x(), window.frame.mid_y()));
        let nearby = self.accessibility.elements_at(&window.app, anchor).unwrap_or_default();
        observation.snapshot.elements =
            nearby.into_iter().enumerate().map(|(index, found)| element(index, found)).collect();
        if let Some(jpeg) = self.screenshot(&window).await {
            observation = observation.with_screenshot(jpeg, "image/jpeg");
        }
        Ok(observation)
    }

    async fn screenshot(&self, window: &Window) -> Option<Vec<u8>> {
        if !self.capture.can_capture() {
            return None;
        }
        let captured = self.capture.capture(window.id).await.ok()?;
        let (width, height) = (window.frame.width, window.frame.height);
        let scale = (SCREENSHOT_MAX_POINTS / width.max(height)).min(2.0);
        let image = Image { width: captured.width, height: captured.height, rgba: captured.rgba };
        let sized = self.codec.resize(&image, (width * scale) as u32, (height * scale) as u32);
        self.codec.encode_jpeg(&sized, JPEG_QUALITY)
    }
}

/// `describe(_:index:)`.
fn element(index: usize, found: NearbyElement) -> AXElement {
    let role = ax_guide_role(&found.role);
    let frame =
        AXElementFrame { x: found.frame.x, y: found.frame.y, width: found.frame.width, height: found.frame.height };
    let sensitivity = if found.is_secure { AXSensitivity::Secure } else { AXSensitivity::Unknown };
    AXElement::new(format!("local-{index}"), role, found.label.as_deref(), frame, ax_guide_role_is_actionable(role))
        .with_value(None, sensitivity)
        .with_raw_role(Some(&found.role), None)
}
