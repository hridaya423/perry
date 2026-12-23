//! `PerryCursorState+Guide`: the guide's marks on the `overlay` slice. Accessibility frames and
//! overlay points share one top-left screen space here, so no conversion is needed.

use perry_guide::ax_models::Point as AxPoint;
use perry_guide::guide_engine::GuidePresentation;
use perry_guide::guide_support::EverythingViewPlan;
use perry_overlay::state::{GuidanceKind, GuidanceOverlay, GuidanceStyle, OverlayState, VoicePhase};
use perry_platform::geometry::{Point, Rect};
use uuid::Uuid;

fn unix_now() -> f64 {
    perry_core::date::Date::now().unix()
}

/// `PerryGuidanceOverlay.pointMark`: a lead-in stroke and a ring around `center`.
pub fn point_mark(center: Point, accent_hex: Option<&str>, caption: Option<String>, duration: f64) -> GuidanceOverlay {
    let radius = 13.0;
    let start = -std::f64::consts::PI * 0.75;
    let mut points = vec![
        Point { x: center.x - 34.0, y: center.y - 48.0 },
        Point { x: center.x + radius * start.cos(), y: center.y + radius * start.sin() },
    ];
    for i in 1..=16 {
        let theta = start + f64::from(i) / 16.0 * 2.0 * std::f64::consts::PI;
        points.push(Point { x: center.x + radius * theta.cos(), y: center.y + radius * theta.sin() });
    }
    GuidanceOverlay {
        id: Uuid::new_v4(),
        kind: GuidanceKind::Scribble,
        points,
        rect: None,
        style: GuidanceStyle { accent_hex: accent_hex.map(str::to_owned), line_width: 4.5, fill_opacity: 0.0, caption },
        duration,
        created_at: unix_now(),
        nearby_controls: None,
    }
}

pub fn present_guide(overlay: &mut OverlayState, presentation: &GuidePresentation) {
    let Some(target) = &presentation.target else {
        clear_guide_highlight(overlay);
        return;
    };
    let frame = Rect::new(target.frame.x, target.frame.y, target.frame.width, target.frame.height);
    overlay.detected_element_location = Some(Point { x: frame.mid_x(), y: frame.mid_y() });
    overlay.detected_element_frame = Some(frame);
    overlay.control_glow_rect = Some(Rect::new(frame.x - 6.0, frame.y - 6.0, frame.width + 12.0, frame.height + 12.0));
    overlay.control_glow_label = Some(target.label.clone().unwrap_or_else(|| presentation.step.instruction.clone()));
}

pub fn show_guide_full_path(overlay: &mut OverlayState, plan: &EverythingViewPlan) {
    overlay.guidance_overlays.extend(plan.markers.iter().map(|marker| {
        let AxPoint { x, y } = marker.position;
        point_mark(Point { x, y }, Some("#9CCBB6"), Some(format!("{}. {}", marker.number, marker.caption)), 20.0)
    }));
}

pub fn clear_guide_highlight(overlay: &mut OverlayState) {
    overlay.detected_element_location = None;
    overlay.detected_element_frame = None;
    overlay.control_glow_rect = None;
    overlay.control_glow_label = None;
}

pub fn clear_guide_full_path(overlay: &mut OverlayState) {
    overlay.guidance_overlays.clear();
}

pub fn clear_guide_overlays(overlay: &mut OverlayState) {
    overlay.voice_state = VoicePhase::Idle;
    overlay.task_bubble_text = None;
    overlay.agent_task_bubble_text = None;
    clear_guide_highlight(overlay);
    overlay.circle_snapped_rect = None;
    overlay.circle_snap_label = None;
    clear_guide_full_path(overlay);
}
