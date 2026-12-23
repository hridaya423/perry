//! `CaptionPlacer` (`Packages/PerryOverlay/Sources/PerryOverlay/CaptionPlacer.swift`):
//! where a caption goes beside its anchor, in top-left local coordinates.

use perry_platform::geometry::{Rect, Size};

use crate::theme::rect;

pub const DEFAULT_MARGIN: f64 = 10.0;
pub const DEFAULT_GAP: f64 = 8.0;

fn candidates(size: Size, anchor: Rect, screen: Rect, margin: f64, gap: f64) -> [Rect; 8] {
    let (w, h) = (size.width, size.height);
    let inset = rect::inset(screen, margin, margin);
    [
        Rect::new(anchor.mid_x() - w / 2.0, anchor.max_y() + gap, w, h),
        Rect::new(anchor.mid_x() - w / 2.0, anchor.min_y() - gap - h, w, h),
        Rect::new(anchor.max_x() + gap, anchor.mid_y() - h / 2.0, w, h),
        Rect::new(anchor.min_x() - gap - w, anchor.mid_y() - h / 2.0, w, h),
        Rect::new(inset.min_x(), inset.min_y(), w, h),
        Rect::new(inset.max_x() - w, inset.min_y(), w, h),
        Rect::new(inset.min_x(), inset.max_y() - h, w, h),
        Rect::new(inset.max_x() - w, inset.max_y() - h, w, h),
    ]
}

pub fn overlap_area(a: Rect, b: Rect) -> f64 {
    rect::intersection(a, b).map_or(0.0, |i| i.width * i.height)
}

fn overflow_area(r: Rect, screen: Rect) -> f64 {
    r.width * r.height - overlap_area(r, screen)
}

/// `CaptionPlacer.place`: below, above, right or left of `anchor` first,
/// then the screen corners; the slot covering the least of `anchor` and
/// `avoiding` (and the least screen overflow, four times as costly) wins.
/// Among equal beside-the-anchor slots, the one covering the least of
/// `preferably_avoiding` wins.
pub fn place(
    size: Size,
    anchor: Rect,
    avoiding: &[Rect],
    preferably_avoiding: &[Rect],
    screen: Rect,
    margin: f64,
    gap: f64,
) -> Rect {
    let bounds = rect::inset(screen, margin, margin);
    let obstacles: Vec<Rect> = std::iter::once(anchor).chain(avoiding.iter().copied()).collect();
    let mut best: Option<(Rect, f64, f64)> = None;
    for (index, slot) in candidates(size, anchor, screen, margin, gap).into_iter().enumerate() {
        let clamped = clamp(slot, bounds);
        let overlap: f64 = obstacles.iter().map(|o| overlap_area(clamped, *o)).sum();
        let score = overlap + 4.0 * overflow_area(clamped, screen);
        let soft = if index < 4 { preferably_avoiding.iter().map(|o| overlap_area(clamped, *o)).sum() } else { 0.0 };
        match best {
            None => best = Some((clamped, score, soft)),
            Some((_, best_score, best_soft)) => {
                if score < best_score - 0.5
                    || (index < 4 && (score - best_score).abs() <= 0.5 && soft < best_soft - 0.5)
                {
                    best = Some((clamped, score, soft));
                }
            }
        }
    }
    best.map_or_else(|| clamp(Rect::new(0.0, 0.0, size.width, size.height), bounds), |(r, _, _)| r)
}

/// `CaptionPlacer.clamp(_:into:)`: centred when too big, else pushed inside.
pub fn clamp(r: Rect, bounds: Rect) -> Rect {
    let mut out = r;
    out.x = if r.width > bounds.width {
        bounds.mid_x() - r.width / 2.0
    } else {
        r.min_x().max(bounds.min_x()).min(bounds.max_x() - r.width)
    };
    out.y = if r.height > bounds.height {
        bounds.mid_y() - r.height / 2.0
    } else {
        r.min_y().max(bounds.min_y()).min(bounds.max_y() - r.height)
    };
    out
}
