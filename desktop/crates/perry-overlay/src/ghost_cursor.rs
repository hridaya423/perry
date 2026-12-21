//! `GhostCursorLayer` (`Packages/PerryOverlay/Sources/PerryOverlay/GhostCursor.swift`):
//! a working-mood character for each external cursor on this screen, its
//! tip on the cursor's point, with an accent glow and an optional caption.

use perry_platform::displays::Display;
use perry_platform::geometry::{Point, Rect};

use crate::caption_layer::{self, MeasureText};
use crate::character::{self, Rig};
use crate::companion_follower::space;
use crate::state::ExternalCursor;
use crate::theme::paint::{Affine, Canvas};
use crate::theme::{accent_color, with_opacity};

pub const SIZE: f64 = 30.0;

/// The character's centre for a cursor at a global point.
pub fn target(cursor: &ExternalCursor, frame: Rect) -> Point {
    space::character_center(space::local_point(cursor.location, frame), SIZE)
}

/// Draws one ghost cursor whose character centre is at `position` (already
/// animated by the caller with `TRAVEL_FAST`).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas,
    cursor: &ExternalCursor,
    position: Point,
    rig: &Rig,
    obstacles: &[Rect],
    display: &Display,
    caption_opacity: f64,
    measure: MeasureText,
) {
    let color = accent_color(cursor.accent_hex.as_deref());
    let pose = rig.pose();
    let silhouette = character::body::unit_path().transformed(
        &Affine::scale(SIZE, SIZE).then(Affine::translate(position.x, position.y - pose.hop * SIZE * 0.32)),
    );
    canvas.shadow(&silhouette, with_opacity(color, 0.90), 10.0, Point::default());
    character::draw(canvas, &pose, position, SIZE, character::SAGE);
    if let Some(caption) = cursor.caption.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        let anchor = Rect::new(position.x - 15.0, position.y - 15.0, 30.0, 30.0);
        let placed = caption_layer::caption_rect(
            caption_layer::estimated_caption_bubble_size(caption),
            anchor,
            obstacles,
            &[],
            display,
        );
        caption_layer::draw_caption_bubble(
            canvas,
            caption,
            Point::new(placed.mid_x(), placed.mid_y()),
            caption_opacity,
            measure,
        );
    }
}
