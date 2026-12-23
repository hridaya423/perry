mod support;

use perry_overlay::notch_shape::NotchShape;
use perry_overlay::theme::paint::Canvas;
use perry_overlay::theme::{rect, white};
use perry_platform::geometry::{Point, Rect};

#[test]
fn test_path_is_closed_and_stays_inside_its_rect() {
    let r = Rect::new(0.0, 0.0, 476.0, 256.0);
    for shape in [NotchShape::CLOSED, NotchShape::OPEN] {
        let path = shape.path(r);
        assert!(rect::contains_rect(rect::inset(r, -0.5, -0.5), path.bounds().unwrap()), "{shape:?}");
        assert!(path.has_close(), "{shape:?}");
        assert!(path.contains(Point::new(r.mid_x(), r.mid_y())));
        assert!(!path.contains(Point::new(1.0, r.max_y() - 1.0)), "bottom corner is rounded away");
    }
}

#[test]
fn test_radii_animate_together() {
    let mut shape = NotchShape::CLOSED;
    shape.set_animatable_data(NotchShape::OPEN.animatable_data());
    assert_eq!(shape.top_radius, 18.0);
    assert_eq!(shape.bottom_radius, 22.0);
}

#[test]
fn test_render_closed_and_open() {
    for (name, shape, width, height) in
        [("closed", NotchShape::CLOSED, 240.0, 38.0), ("open", NotchShape::OPEN, 476.0, 256.0)]
    {
        let mut canvas = Canvas::new();
        let body = Rect::new(24.0, 24.0, width, height);
        shape.surface(&mut canvas, body, 40.0, true);
        let list = canvas.into_list();
        for scale in [1.0, 2.0] {
            let pixmap = support::render(&list, width + 48.0, height + 48.0, scale, Some(white(0.85, 1.0)));
            assert_eq!(pixmap.width(), ((width + 48.0) * scale) as u32);
            let top = support::pixel(&pixmap, ((24.0 + width / 2.0) * scale) as u32, (26.0 * scale) as u32);
            assert!(top[0] < 0.05 && top[3] > 0.99, "the crown is black at the top: {top:?}");
            let corner = support::pixel(&pixmap, (25.0 * scale) as u32, ((24.0 + height - 1.0) * scale) as u32);
            assert!(corner[0] > 0.5, "the bottom corner is rounded away: {corner:?}");
            pixmap.save_png(support::evidence(&format!("notch-shape-{name}@{scale}x.png"))).unwrap();
        }
    }
}
