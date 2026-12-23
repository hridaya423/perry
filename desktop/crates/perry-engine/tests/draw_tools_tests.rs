use std::sync::Arc;

use perry_brain::geometry::{CgRect, CgSize};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::ToolCall;
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::ToolContext;
use perry_engine::agent::observations::{AgentObservationStore, Snapshot};
use perry_engine::agent::tools::draw::{DrawTools, apply};
use perry_engine::agent::tools::screen::ModelImage;
use perry_overlay::state::OverlayState;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};

#[tokio::test]
async fn test_marks_at_points_land_where_the_screenshot_shows_them() {
    let (sink, mut edits) = tokio::sync::mpsc::unbounded_channel();
    let observations = Arc::new(AgentObservationStore::default());
    let context = ToolContext::new(ToolSurface::Agent);
    let mut snapshot = Snapshot::new(ElementIndex::new(&[], "e"));
    snapshot.window_bounds = Some(CgRect::new(100.0, 200.0, 400.0, 300.0));
    snapshot.image_size = Some(CgSize::new(800.0, 600.0));
    observations.store(snapshot, context.run_id);
    let tools = DrawTools { overlay: sink, observations }.executors();
    let mut overlay = OverlayState::default();
    let mut run = async |name: &str, arguments: Vec<(&str, JsonValue)>| {
        let tool = tools.iter().find(|tool| tool.spec().name == name).expect(name);
        tool.run(ToolCall::new(name, name, JsonValue::object(arguments)), context.clone()).await.unwrap();
        while let Ok(edit) = edits.try_recv() {
            apply(&mut overlay, edit);
        }
        overlay.guidance_overlays.last().cloned().expect("a mark")
    };

    let ring = run("ring", vec![("x", JsonValue::Number(200.0)), ("y", JsonValue::Number(100.0))]).await;
    let rect = ring.rect.expect("a ring has a rect");
    assert!((rect.x + rect.width / 2.0 - 200.0).abs() <= 0.5);
    assert!((rect.y + rect.height / 2.0 - 250.0).abs() <= 0.5);

    let point = |x: f64, y: f64| JsonValue::object([("x", JsonValue::Number(x)), ("y", JsonValue::Number(y))]);
    let stroke =
        run("path", vec![("points", JsonValue::Array(vec![point(0.0, 0.0), point(800.0, 600.0)]))]).await.points;
    assert_eq!(stroke.iter().map(|point| point.x).collect::<Vec<_>>(), vec![100.0, 500.0]);
    assert_eq!(stroke.iter().map(|point| point.y).collect::<Vec<_>>(), vec![200.0, 500.0]);
}

#[test]
fn test_a_retina_window_shot_reaches_the_model_at_one_pixel_per_point() {
    let codec = RustImageCodec;
    let png = codec.encode_png(&Image { width: 800, height: 600, rgba: vec![0; 800 * 600 * 4] }).unwrap();
    let fitted = ModelImage::fitting(&codec, &png, "image/png", Some(400.0));
    assert_eq!(fitted.size, CgSize::new(400.0, 300.0));
    assert_eq!(codec.decode(&fitted.data).map(|image| image.width), Some(400));
}
