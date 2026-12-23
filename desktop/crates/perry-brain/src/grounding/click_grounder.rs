use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::future::BoxFuture;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};
use unicode_segmentation::UnicodeSegmentation;
use url::Url;

use crate::error::BrainError;
use crate::geometry::{CgPoint, CgRect, CgSize};
use crate::http::{HttpRequest, ReqwestLineStreaming, urls};
use crate::json_value::{JsonLookup, JsonValue};
use crate::providers::base64;
use crate::talk::deixis_resolver::ObservedElement;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url: Url,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Located {
    pub point: CgPoint,
    pub confident: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroundingError {
    UnreadableScreenshot,
    NoPoint(String),
}

impl std::fmt::Display for GroundingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnreadableScreenshot => f.write_str("The screenshot could not be read."),
            Self::NoPoint(reply) => {
                write!(
                    f,
                    "The local model gave no click point: {}",
                    reply.graphemes(true).take(120).collect::<String>()
                )
            }
        }
    }
}

pub type EndpointProvider = Arc<dyn Fn() -> BoxFuture<'static, Result<Endpoint, BrainError>> + Send + Sync>;
pub type Sender = Arc<dyn Fn(HttpRequest) -> BoxFuture<'static, Result<Vec<u8>, BrainError>> + Send + Sync>;
pub type Accepts = Arc<dyn Fn(CgPoint) -> bool + Send + Sync>;

/// `ClickGrounder`: asks a local vision model where to click, sampling and zooming until it agrees with itself.
#[derive(Clone)]
pub struct ClickGrounder {
    endpoint: EndpointProvider,
    send: Sender,
    codec: Arc<dyn ImageCodec>,
}

static SNAPPABLE_ROLES: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "AXButton",
        "AXCheckBox",
        "AXRadioButton",
        "AXPopUpButton",
        "AXMenuButton",
        "AXMenuItem",
        "AXMenuBarItem",
        "AXLink",
        "AXTab",
        "AXTextField",
        "AXSearchField",
        "AXComboBox",
        "AXDisclosureTriangle",
        "AXIncrementor",
        "AXSlider",
        "AXSegment",
        "AXCell",
        "AXRow",
    ]
    .into_iter()
    .collect()
});

impl ClickGrounder {
    pub const FIRST_PASS_PIXELS: u64 = 1280 * 720;
    pub const ZOOM_PASS_PIXELS: u64 = 1920 * 1088;
    pub const SAMPLES: usize = 2;
    pub const AGREEMENT: f64 = 0.03;
    pub const ZOOM_FRACTION: f64 = 0.5;
    pub const SYSTEM_PROMPT: &'static str = "You control a Mac. Reply with one JSON object only: {\"action\": \"click\", \"x\": int, \"y\": int}. x and y are relative coordinates from 0 to 1000, where (0,0) is the top left and (1000,1000) the bottom right.";

    pub fn new(endpoint: EndpointProvider, send: Option<Sender>) -> Self {
        Self::with_codec(endpoint, send, Arc::new(RustImageCodec))
    }

    pub fn with_codec(endpoint: EndpointProvider, send: Option<Sender>, codec: Arc<dyn ImageCodec>) -> Self {
        Self { endpoint, send: send.unwrap_or_else(Self::post), codec }
    }

    /// `ClickGrounder.post`: a 2xx body, or `badServerResponse`.
    pub fn post() -> Sender {
        Arc::new(|request| {
            Box::pin(async move {
                let (response, data) = ReqwestLineStreaming::shared().data(request).await?;
                if !response.is_success() {
                    return Err(BrainError::other(
                        "The operation couldn’t be completed. (NSURLErrorDomain error -1011.)",
                    ));
                }
                Ok(data)
            })
        })
    }

    pub async fn locate(
        &self,
        description: &str,
        screenshot: &[u8],
        window_size: CgSize,
        accepts: Option<Accepts>,
    ) -> Result<Located, BrainError> {
        let Some(image) = self.codec.decode(screenshot) else {
            return Err(GroundingError::UnreadableScreenshot.into());
        };
        let server = (self.endpoint)().await?;
        let whole = CgRect::new(0.0, 0.0, image.width as f64, image.height as f64);
        let Some(overview) = self.jpeg(&image, whole, Self::FIRST_PASS_PIXELS) else {
            return Err(GroundingError::UnreadableScreenshot.into());
        };
        let first = self.ask(description, &overview, 0.0, &server).await?;
        if accepts.as_ref().is_some_and(|accepts| accepts(Self::window_point(first, window_size))) {
            return Ok(Located { point: Self::window_point(first, window_size), confident: true });
        }
        let mut points = vec![first];
        for _ in 0..Self::SAMPLES {
            points.push(self.ask(description, &overview, 0.7, &server).await?);
        }
        if Self::spread(&points) <= Self::AGREEMENT {
            return Ok(Located { point: Self::window_point(first, window_size), confident: true });
        }
        let region = Self::zoom_region(first, CgSize::new(image.width as f64, image.height as f64));
        let Some(detail) = self.jpeg(&image, region, Self::ZOOM_PASS_PIXELS) else {
            return Err(GroundingError::UnreadableScreenshot.into());
        };
        let zoomed = self.ask(description, &detail, 0.0, &server).await?;
        let mapped = CgPoint::new(
            (region.min_x() + zoomed.x * region.width()) / image.width as f64,
            (region.min_y() + zoomed.y * region.height()) / image.height as f64,
        );
        Ok(Located { point: Self::window_point(mapped, window_size), confident: false })
    }

    async fn ask(
        &self,
        description: &str,
        jpeg: &[u8],
        temperature: f64,
        server: &Endpoint,
    ) -> Result<CgPoint, BrainError> {
        let body = Self::request_body(description, jpeg, temperature);
        let mut request = HttpRequest::new(urls::appending_path(&server.base_url, "chat/completions"));
        request.method = "POST".into();
        request.timeout = Duration::from_secs(60);
        request.set_header("Content-Type", "application/json");
        if let Some(key) = &server.api_key {
            request.set_header("Authorization", format!("Bearer {key}"));
        }
        request.body = Some(body.data());
        let mut last_reply = String::new();
        for _ in 0..2 {
            let reply = JsonValue::parse(&(self.send)(request.clone()).await?)?;
            last_reply = reply
                .at("choices")
                .arr()
                .and_then(|choices| choices.first())
                .at("message")
                .at("content")
                .str()
                .unwrap_or("")
                .to_owned();
            if let Some(point) = Self::parse_point(&last_reply) {
                return Ok(point);
            }
        }
        Err(GroundingError::NoPoint(last_reply).into())
    }

    pub fn request_body(description: &str, jpeg: &[u8], temperature: f64) -> JsonValue {
        let integer = || JsonValue::object([("type", JsonValue::string("integer"))]);
        JsonValue::object([
            ("model", JsonValue::string("local")),
            ("temperature", JsonValue::Number(temperature)),
            ("max_tokens", JsonValue::Number(40.0)),
            ("chat_template_kwargs", JsonValue::object([("enable_thinking", JsonValue::Bool(false))])),
            (
                "response_format",
                JsonValue::object([
                    ("type", JsonValue::string("json_schema")),
                    (
                        "json_schema",
                        JsonValue::object([
                            ("name", JsonValue::string("click")),
                            (
                                "schema",
                                JsonValue::object([
                                    ("type", JsonValue::string("object")),
                                    (
                                        "properties",
                                        JsonValue::object([
                                            ("action", JsonValue::object([("const", JsonValue::string("click"))])),
                                            ("x", integer()),
                                            ("y", integer()),
                                        ]),
                                    ),
                                    (
                                        "required",
                                        JsonValue::Array(vec![
                                            JsonValue::string("action"),
                                            JsonValue::string("x"),
                                            JsonValue::string("y"),
                                        ]),
                                    ),
                                    ("additionalProperties", JsonValue::Bool(false)),
                                ]),
                            ),
                        ]),
                    ),
                ]),
            ),
            (
                "messages",
                JsonValue::Array(vec![
                    JsonValue::object([
                        ("role", JsonValue::string("system")),
                        ("content", JsonValue::string(Self::SYSTEM_PROMPT)),
                    ]),
                    JsonValue::object([
                        ("role", JsonValue::string("user")),
                        (
                            "content",
                            JsonValue::Array(vec![
                                JsonValue::object([
                                    ("type", JsonValue::string("text")),
                                    ("text", JsonValue::string(format!("Goal: {description}"))),
                                ]),
                                JsonValue::object([
                                    ("type", JsonValue::string("image_url")),
                                    (
                                        "image_url",
                                        JsonValue::object([(
                                            "url",
                                            JsonValue::string(format!("data:image/jpeg;base64,{}", base64(jpeg))),
                                        )]),
                                    ),
                                ]),
                            ]),
                        ),
                    ]),
                ]),
            ),
        ])
    }

    pub fn parse_point(text: &str) -> Option<CgPoint> {
        let number = |key: &str| -> Option<f64> {
            let pattern =
                regex::Regex::new(&format!(r#""{}"\s*:\s*(-?[0-9]+(?:\.[0-9]+)?)"#, regex::escape(key))).ok()?;
            let value: f64 = pattern.captures(text)?.get(1)?.as_str().parse().ok()?;
            value.is_finite().then(|| value.clamp(0.0, 1000.0) / 1000.0)
        };
        Some(CgPoint::new(number("x")?, number("y")?))
    }

    pub fn spread(points: &[CgPoint]) -> f64 {
        let Some(first) = points.first() else { return 0.0 };
        points.iter().map(|point| (point.x - first.x).abs().max((point.y - first.y).abs())).fold(0.0, f64::max)
    }

    pub fn zoom_region(center: CgPoint, image_size: CgSize) -> CgRect {
        let width = image_size.width * Self::ZOOM_FRACTION;
        let height = image_size.height * Self::ZOOM_FRACTION;
        let x = (center.x * image_size.width - width / 2.0).max(0.0).min(image_size.width - width);
        let y = (center.y * image_size.height - height / 2.0).max(0.0).min(image_size.height - height);
        CgRect::new(x, y, width, height).integral()
    }

    pub fn snap_target(point: CgPoint, elements: &[ObservedElement], window: CgRect) -> Option<ObservedElement> {
        let limit = window.width() * window.height() / 4.0;
        let mut best: Option<&ObservedElement> = None;
        for element in elements.iter().filter(|element| {
            SNAPPABLE_ROLES.contains(element.role.as_str())
                && element.frame.contains(point)
                && element.frame.width() * element.frame.height() < limit
        }) {
            let area = element.frame.width() * element.frame.height();
            if best.is_none_or(|best| area < best.frame.width() * best.frame.height()) {
                best = Some(element);
            }
        }
        best.cloned()
    }

    pub fn window_point(fraction: CgPoint, window_size: CgSize) -> CgPoint {
        CgPoint::new(fraction.x * window_size.width, fraction.y * window_size.height)
    }

    /// The region cropped, scaled to at most `max_pixels`, as JPEG at quality 0.9.
    pub fn jpeg(&self, image: &Image, region: CgRect, max_pixels: u64) -> Option<Vec<u8>> {
        let cropped = self.codec.crop(
            image,
            region.min_x().max(0.0) as u32,
            region.min_y().max(0.0) as u32,
            region.width() as u32,
            region.height() as u32,
        )?;
        let scale = (max_pixels as f64 / (cropped.width as f64 * cropped.height as f64)).sqrt().min(1.0);
        let width = ((cropped.width as f64 * scale).round() as u32).max(1);
        let height = ((cropped.height as f64 * scale).round() as u32).max(1);
        let scaled = self.codec.resize(&cropped, width, height);
        self.codec.encode_jpeg(&scaled, 0.9)
    }
}
