//! `ClickAdvanceMatcher.swift`.

use crate::ax_models::{AXElement, Point, Rect, element_with_stable_id};
use crate::guide_plan::Target;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClickAdvanceMatcher {
    pub tolerance: f64,
}

impl Default for ClickAdvanceMatcher {
    fn default() -> Self {
        Self { tolerance: 8.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickOutcome {
    Hit { stable_id: String },
    Miss,
}

impl ClickAdvanceMatcher {
    const MIN_HIT_SIDE: f64 = 24.0;

    pub fn new(tolerance: f64) -> Self {
        Self { tolerance }
    }

    pub fn outcome(&self, click_point: Point, target: Option<&Target>, elements: &[AXElement]) -> ClickOutcome {
        let Some(Target::AxElement { stable_id }) = target else { return ClickOutcome::Miss };
        let Some(element) = element_with_stable_id(elements, stable_id) else { return ClickOutcome::Miss };
        let frame = element.frame;
        let tolerance = self.tolerance;
        let padded = Rect::new(
            frame.x - tolerance,
            frame.y - tolerance,
            frame.width + tolerance * 2.0,
            frame.height + tolerance * 2.0,
        );
        let hit_rect = if padded.width < Self::MIN_HIT_SIDE || padded.height < Self::MIN_HIT_SIDE {
            let center_x = frame.x + frame.width / 2.0;
            let center_y = frame.y + frame.height / 2.0;
            Rect::new(
                center_x - Self::MIN_HIT_SIDE / 2.0,
                center_y - Self::MIN_HIT_SIDE / 2.0,
                Self::MIN_HIT_SIDE,
                Self::MIN_HIT_SIDE,
            )
        } else {
            padded
        };
        if hit_rect.contains(click_point) {
            ClickOutcome::Hit { stable_id: stable_id.clone() }
        } else {
            ClickOutcome::Miss
        }
    }

    pub fn element_under<'a>(
        &self,
        click_point: Point,
        elements: &'a [AXElement],
        excluding: Option<&str>,
    ) -> Option<&'a AXElement> {
        let mut best: Option<&AXElement> = None;
        for element in elements.iter().filter(|e| Some(e.stable_id.as_str()) != excluding && e.is_actionable) {
            let frame = element.frame;
            if !Rect::new(frame.x, frame.y, frame.width, frame.height).contains(click_point) {
                continue;
            }
            let area = frame.width * frame.height;
            match best {
                Some(current) if current.frame.width * current.frame.height <= area => {}
                _ => best = Some(element),
            }
        }
        best
    }
}
