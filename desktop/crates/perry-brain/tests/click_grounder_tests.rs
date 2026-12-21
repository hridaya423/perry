use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use base64::Engine;
use perry_brain::error::BrainError;
use perry_brain::geometry::{CgPoint, CgRect, CgSize};
use perry_brain::grounding::click_grounder::{ClickGrounder, Endpoint, GroundingError, Located};
use perry_brain::http::HttpRequest;
use perry_brain::json_value::JsonLookup;
use perry_brain::talk::deixis_resolver::ObservedElement;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};
use url::Url;

#[derive(Default)]
struct Replies {
    queue: Mutex<VecDeque<String>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl Replies {
    fn new(replies: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(replies.iter().map(|reply| (*reply).to_owned()).collect()),
            requests: Mutex::default(),
        })
    }

    fn next(&self, request: HttpRequest) -> Vec<u8> {
        self.requests.lock().unwrap().push(request);
        let content = self.queue.lock().unwrap().pop_front().unwrap();
        serde_json::json!({"choices": [{"message": {"content": content}}]}).to_string().into_bytes()
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let pixel = [51u8, 102, 230, 255];
    let rgba = pixel.iter().copied().cycle().take((width * height * 4) as usize).collect();
    RustImageCodec.encode_png(&Image { width, height, rgba }).unwrap()
}

fn grounder(replies: Arc<Replies>) -> ClickGrounder {
    ClickGrounder::new(
        Arc::new(|| {
            Box::pin(async {
                Ok::<_, BrainError>(Endpoint {
                    base_url: Url::parse("http://127.0.0.1:9999/v1").unwrap(),
                    api_key: Some("secret".into()),
                })
            })
        }),
        Some(Arc::new(move |request| {
            let body = replies.next(request);
            Box::pin(async move { Ok::<_, BrainError>(body) })
        })),
    )
}

fn sent_image_url(request: &HttpRequest) -> String {
    let body = request.body_json().unwrap();
    body.at("messages").arr().unwrap()[1].at("content").arr().unwrap()[1]
        .at("image_url")
        .at("url")
        .str()
        .unwrap_or("")
        .to_owned()
}

fn sent_image_size(request: &HttpRequest) -> CgSize {
    let url = sent_image_url(request);
    let data = base64::engine::general_purpose::STANDARD.decode(url.split(',').nth(1).unwrap()).unwrap();
    let image = RustImageCodec.decode(&data).unwrap();
    CgSize::new(image.width as f64, image.height as f64)
}

fn assert_close(actual: f64, expected: f64, accuracy: f64) {
    assert!((actual - expected).abs() <= accuracy, "{actual} is not within {accuracy} of {expected}");
}

#[tokio::test]
async fn test_agreeing_samples_click_the_first_point_without_zooming() {
    let replies = Replies::new(&[r#"{"action": "click", "x": 250, "y": 500}"#; 3]);
    let located = grounder(replies.clone())
        .locate("the Save button", &png(2880, 1800), CgSize::new(1440.0, 900.0), None)
        .await
        .unwrap();
    assert_eq!(located, Located { point: CgPoint::new(360.0, 450.0), confident: true });
    let requests = replies.requests();
    assert_eq!(requests.len(), 3);
    let first = &requests[0];
    assert_eq!(first.url.as_str(), "http://127.0.0.1:9999/v1/chat/completions");
    assert_eq!(first.header("Authorization"), Some("Bearer secret"));
    let body = first.body_json().unwrap();
    assert_eq!(body.at("temperature").num(), Some(0.0));
    assert_eq!(body.at("response_format").at("json_schema").at("name").str(), Some("click"));
    assert_eq!(
        body.at("messages").arr().unwrap()[1].at("content").arr().unwrap()[0].at("text").str(),
        Some("Goal: the Save button")
    );
    let size = sent_image_size(first);
    assert!((size.width * size.height) as u64 <= ClickGrounder::FIRST_PASS_PIXELS + 2000);
    assert_close(size.width / size.height, 1.6, 0.01);
}

#[tokio::test]
async fn test_accepted_first_point_skips_the_check_passes() {
    let replies = Replies::new(&[r#"{"action": "click", "x": 250, "y": 500}"#]);
    let located = grounder(replies.clone())
        .locate(
            "the Save button",
            &png(2880, 1800),
            CgSize::new(1440.0, 900.0),
            Some(Arc::new(|point| point == CgPoint::new(360.0, 450.0))),
        )
        .await
        .unwrap();
    assert_eq!(located, Located { point: CgPoint::new(360.0, 450.0), confident: true });
    assert_eq!(replies.requests().len(), 1);
}

#[tokio::test]
async fn test_scattered_samples_zoom_into_the_region_and_map_back() {
    let replies = Replies::new(&[
        r#"{"action":"click","x":100,"y":100}"#,
        r#"{"action":"click","x":200,"y":120}"#,
        r#"{"action":"click","x":120,"y":110}"#,
        r#"{"action":"click","x":500,"y":500}"#,
    ]);
    let located = grounder(replies.clone())
        .locate("a gear icon", &png(2000, 1000), CgSize::new(1000.0, 500.0), None)
        .await
        .unwrap();
    let requests = replies.requests();
    assert_eq!(requests.len(), 4);
    assert!(!located.confident);
    assert_close(located.point.x, 250.0, 0.5);
    assert_close(located.point.y, 125.0, 0.5);
    assert_eq!(sent_image_size(&requests[3]), CgSize::new(1000.0, 500.0));
}

#[tokio::test]
async fn test_the_zoom_centres_on_the_first_answer_not_on_stray_samples() {
    let replies = Replies::new(&[
        r#"{"action":"click","x":900,"y":900}"#,
        r#"{"action":"click","x":100,"y":100}"#,
        r#"{"action":"click","x":120,"y":100}"#,
        r#"{"action":"click","x":500,"y":500}"#,
    ]);
    let located = grounder(replies.clone())
        .locate("Search this folder", &png(2000, 1000), CgSize::new(1000.0, 500.0), None)
        .await
        .unwrap();
    assert_close(located.point.x, 750.0, 0.5);
    assert_close(located.point.y, 375.0, 0.5);
    let images: HashSet<String> = replies.requests().iter().take(3).map(sent_image_url).collect();
    assert_eq!(images.len(), 1);
}

#[tokio::test]
async fn test_a_malformed_reply_is_retried_once_then_reported() {
    let replies = Replies::new(&["I think the button is on the left", "still no"]);
    let error =
        grounder(replies.clone()).locate("x", &png(100, 100), CgSize::new(100.0, 100.0), None).await.unwrap_err();
    assert_eq!(error, BrainError::Grounding(GroundingError::NoPoint("still no".into())));
    assert_eq!(replies.requests().len(), 2);
}

#[test]
fn test_parsing_tolerates_spacing_and_clamps_to_the_image() {
    assert_eq!(
        ClickGrounder::parse_point(r#"{"action": "click", "x":687, "y": 78 }"#),
        Some(CgPoint::new(0.687, 0.078))
    );
    assert_eq!(ClickGrounder::parse_point(r#"{"action":"click","x":-116,"y":1200}"#), Some(CgPoint::new(0.0, 1.0)));
    assert!(ClickGrounder::parse_point(r#"{"point_2d": [10, 20]}"#).is_none());
}

#[test]
fn test_zoom_region_shifts_inward_at_the_edges() {
    let size = CgSize::new(2000.0, 1000.0);
    assert_eq!(ClickGrounder::zoom_region(CgPoint::new(0.98, 0.02), size), CgRect::new(1000.0, 0.0, 1000.0, 500.0));
    assert_eq!(ClickGrounder::zoom_region(CgPoint::new(0.5, 0.5), size), CgRect::new(500.0, 250.0, 1000.0, 500.0));
}

#[test]
fn test_snap_picks_the_smallest_clickable_element_under_the_point() {
    let window = CgRect::new(0.0, 0.0, 1000.0, 800.0);
    let elements = [
        ObservedElement::new("toolbar", "AXGroup", "", CgRect::new(0.0, 0.0, 1000.0, 60.0), 1),
        ObservedElement::new("row", "AXRow", "Downloads", CgRect::new(0.0, 0.0, 300.0, 40.0), 1),
        ObservedElement::new("gear", "AXButton", "Action", CgRect::new(10.0, 10.0, 24.0, 24.0), 1),
        ObservedElement::new("pane", "AXButton", "", CgRect::new(0.0, 0.0, 900.0, 700.0), 1),
    ];
    let id = |point: CgPoint| ClickGrounder::snap_target(point, &elements, window).map(|element| element.id);
    assert_eq!(id(CgPoint::new(20.0, 20.0)).as_deref(), Some("gear"));
    assert_eq!(id(CgPoint::new(200.0, 20.0)).as_deref(), Some("row"));
    assert!(id(CgPoint::new(500.0, 300.0)).is_none());
}
