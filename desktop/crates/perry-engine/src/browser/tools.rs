//! `BrowserTools`: the `browser.*` tools, which drive a Chromium tab over the DevTools protocol.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use base64::Engine as _;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ModelCapabilities, ModelContentPart, ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_core::TrustTier;
use perry_drivers::models::computer_action::{ComputerAction, ComputerTarget, Operation};
use perry_drivers::models::screen::ScreenTargetHint;
use perry_platform::clipboard::Clipboard;
use perry_platform::service::{ServiceError, ServiceResult};
use perry_platform::workspace::{AppRef, Workspace};
use uuid::Uuid;

use crate::agent::worker_context::{ToolWorkerContext, application_resources, cancellable};
use crate::browser::devtools::{BrowserError, ChromeEndpoint, Environment, Os, RunningApp};
use crate::browser::lane::{BrowserLane, COMMAND_TIMEOUT, keys};

/// Opens `url` in the running browser `app`, bringing it to the front.
pub type BrowserOpener = Arc<dyn Fn(&AppRef, &str) -> ServiceResult<()> + Send + Sync>;

const TEXT_LIMIT: usize = 20_000;
const EVALUATE_TIMEOUT: Duration = Duration::from_secs(30);
const LOST_BROWSER_LIMIT: Duration = Duration::from_secs(3);
const INSPECT_URL: &str = "chrome://inspect/#remote-debugging";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(120);

impl From<BrowserError> for BrainError {
    fn from(error: BrowserError) -> Self {
        BrainError::Other(error.to_string())
    }
}

pub struct BrowserTools {
    pub lane: Arc<BrowserLane>,
    pub worker: ToolWorkerContext,
    pub workspace: Arc<dyn Workspace>,
    pub opener: Option<BrowserOpener>,
    pub clipboard: Option<Arc<dyn Clipboard>>,
}

struct Tool {
    spec: ToolSpec,
    tools: Arc<BrowserTools>,
}

fn string(description: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string("string")), ("description", JsonValue::string(description))])
}

fn typed(kind: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string(kind))])
}

fn number() -> JsonValue {
    typed("number")
}

fn choice(options: &[&str]) -> JsonValue {
    JsonValue::object([
        ("type", JsonValue::string("string")),
        ("enum", JsonValue::Array(options.iter().map(|option| JsonValue::string(*option)).collect())),
    ])
}

struct Shape {
    name: &'static str,
    description: &'static str,
    properties: Vec<(&'static str, JsonValue)>,
    required: &'static [&'static str],
    tier: TrustTier,
    read_only: bool,
    vision: bool,
}

impl Shape {
    fn new(name: &'static str, description: &'static str, properties: Vec<(&'static str, JsonValue)>) -> Self {
        Self { name, description, properties, required: &[], tier: TrustTier::Green, read_only: false, vision: false }
    }

    fn required(mut self, required: &'static [&'static str]) -> Self {
        self.required = required;
        self
    }

    fn tier(mut self, tier: TrustTier) -> Self {
        self.tier = tier;
        self
    }

    fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    fn vision(mut self) -> Self {
        self.vision = true;
        self
    }

    fn spec(self) -> ToolSpec {
        let mut schema =
            vec![("type", JsonValue::string("object")), ("properties", JsonValue::object(self.properties))];
        if !self.required.is_empty() {
            schema.push((
                "required",
                JsonValue::Array(self.required.iter().map(|name| JsonValue::string(*name)).collect()),
            ));
        }
        let capabilities = if self.vision {
            ModelCapabilities::TOOLS.union(ModelCapabilities::VISION)
        } else {
            ModelCapabilities::TOOLS
        };
        ToolSpec::new(self.name, self.description, JsonValue::object(schema))
            .tier(self.tier)
            .surfaces(&[ToolSurface::Agent])
            .read_only(self.read_only)
            .requiring(capabilities)
    }
}

fn shapes() -> Vec<Shape> {
    vec![
        Shape::new(
            "browser.connect",
            "Let Perry into the user's Chrome, Edge, Brave or Arc when the browser.* tools say remote debugging is off. With the user's approval it opens chrome://inspect/#remote-debugging in that browser and ticks “Allow remote debugging for this browser instance”, then waits while the user clicks Allow on the browser's own prompt. name: the browser app's name, e.g. Google Chrome; omit it to use the browser whose window is in front.",
            vec![("name", string("Browser app name, e.g. Google Chrome"))],
        )
        .tier(TrustTier::Orange),
        Shape::new(
            "browser.page",
            "For web pages in Chrome, Edge, Brave or Arc, use the browser.* tools instead of screen.observe and ui.*: they read the page itself and act in the background. browser.page returns the attached tab's URL, title, viewport size, scroll position and page size, or the open JavaScript dialog if one blocks the page. The first browser call attaches to the tab in front.",
            vec![],
        )
        .read_only(),
        Shape::new(
            "browser.screenshot",
            "Screenshot the attached tab's viewport. Image pixels are page CSS pixels, the same x, y that browser.click, browser.hover, browser.drag and browser.scroll take.",
            vec![],
        )
        .read_only()
        .vision(),
        Shape::new(
            "browser.text",
            "Read the visible text of the attached tab, or of the first element matching a CSS selector. Up to 20,000 characters.",
            vec![("selector", string("CSS selector; omit for the whole page"))],
        )
        .read_only(),
        Shape::new(
            "browser.tabs",
            "List the browser's open tabs with their ids, titles and URLs, and which one Perry is attached to.",
            vec![],
        )
        .read_only(),
        Shape::new(
            "browser.open",
            "Open a URL in a new background tab and attach to it, without changing the tab the user sees.",
            vec![("url", string("Absolute URL"))],
        )
        .required(&["url"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.switch",
            "Attach to another tab by id, URL fragment or title. show: true also brings it to the front for the user.",
            vec![("tab", string("Tab id, URL fragment or title")), ("show", typed("boolean"))],
        )
        .required(&["tab"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.close",
            "Close a tab by id, URL fragment or title. Close only tabs you opened.",
            vec![("tab", string("Tab id, URL fragment or title"))],
        )
        .required(&["tab"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.goto",
            "Load a URL in the attached tab and wait for it to finish loading.",
            vec![("url", string("Absolute URL"))],
        )
        .required(&["url"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.click",
            "Click at x, y in page CSS pixels (as in browser.screenshot). Real mouse events: hover, press, release. count 2 double-clicks; button right opens a context menu.",
            vec![
                ("x", number()),
                ("y", number()),
                ("button", choice(&["left", "right", "middle"])),
                ("count", typed("integer")),
            ],
        )
        .required(&["x", "y"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.hover",
            "Move the mouse to x, y in page CSS pixels without clicking, for hover menus and tooltips.",
            vec![("x", number()), ("y", number())],
        )
        .required(&["x", "y"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.drag",
            "Drag from one point to another in page CSS pixels with the mouse held down. Works for sliders, canvases and HTML drag and drop.",
            vec![("fromX", number()), ("fromY", number()), ("toX", number()), ("toY", number())],
        )
        .required(&["fromX", "fromY", "toX", "toY"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.type",
            "Type text into the focused element (click it first). keys: true sends one key event per character, for fields that format or validate on each keystroke.",
            vec![("text", string("Text to type")), ("keys", typed("boolean"))],
        )
        .required(&["text"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.key",
            "Press a key in the attached tab: Enter, Tab, Escape, Backspace, Delete, arrows, Home, End, PageUp, PageDown, Space or one character, with optional modifiers (cmd, ctrl, alt, shift).",
            vec![
                ("key", string("Key name or character")),
                ("modifiers", JsonValue::object([("type", JsonValue::string("array")), ("items", typed("string"))])),
            ],
        )
        .required(&["key"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.scroll",
            "Scroll with the mouse wheel at x, y in page CSS pixels (default: viewport centre). amount is in CSS pixels (default 600).",
            vec![
                ("direction", choice(&["up", "down", "left", "right"])),
                ("amount", number()),
                ("x", number()),
                ("y", number()),
            ],
        )
        .required(&["direction"])
        .tier(TrustTier::Yellow),
        Shape::new(
            "browser.js",
            "Run JavaScript in the attached tab and return its JSON value (promises are awaited; a top-level return works). frame: a URL fragment of an iframe to run inside it. Use it to read the DOM, find element positions, or act when the mouse can’t.",
            vec![("expression", string("JavaScript")), ("frame", string("URL fragment of an iframe"))],
        )
        .required(&["expression"])
        .tier(TrustTier::Orange),
        Shape::new(
            "browser.wait",
            "Wait until the page has loaded and, if given, a CSS selector exists or some text appears. Up to 30 seconds.",
            vec![("selector", string("CSS selector")), ("text", string("Text to wait for")), ("seconds", number())],
        )
        .read_only(),
        Shape::new(
            "browser.dialog",
            "Answer the page's open alert, confirm or prompt. accept: true clicks OK; text fills a prompt.",
            vec![("accept", typed("boolean")), ("text", string("Prompt answer"))],
        )
        .required(&["accept"])
        .tier(TrustTier::Yellow),
    ]
}

fn literal(text: &str) -> String {
    JsonValue::string(text).to_json_string()
}

fn json(value: &JsonValue) -> String {
    value.to_json_string()
}

fn truncated(text: String) -> String {
    if text.len() <= TEXT_LIMIT {
        return text;
    }
    let mut chars = text.chars();
    chars.nth(TEXT_LIMIT - 1);
    if chars.as_str().is_empty() {
        return text;
    }
    let end = text.len() - chars.as_str().len();
    let suffix = "\n…truncated";
    let mut output = String::with_capacity(end + suffix.len());
    output.push_str(&text[..end]);
    output.push_str(suffix);
    output
}

fn params(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::object(entries)
}

impl BrowserTools {
    pub fn executors(self) -> Vec<Arc<dyn ToolExecutor>> {
        let tools = Arc::new(self);
        shapes()
            .into_iter()
            .map(|shape| Arc::new(Tool { spec: shape.spec(), tools: tools.clone() }) as Arc<dyn ToolExecutor>)
            .collect()
    }

    async fn run(&self, name: &str, arguments: &JsonValue, run: Uuid) -> Result<Vec<ModelContentPart>, BrainError> {
        let lane = self.lane.as_ref();
        let text_argument = |key: &str| arguments.get(key).and_then(JsonValue::as_str).map(str::to_owned);
        let number_argument = |key: &str| arguments.get(key).and_then(JsonValue::as_f64);
        let flag = |key: &str| arguments.get(key).and_then(JsonValue::as_bool);
        let reply = |text: String| Ok(vec![ModelContentPart::text(text)]);
        match name {
            "browser.connect" => reply(self.connect(text_argument("name").as_deref(), run).await?),
            "browser.page" => {
                if let Some(dialog) = lane.dialog(run).await? {
                    return reply(format!("dialog open: {}. Answer it with browser.dialog.", json(&dialog)));
                }
                let tab = lane.current_tab(run).await?;
                let info = Self::evaluate(
                    "JSON.stringify({url:location.href,title:document.title,width:innerWidth,height:innerHeight,scrollX:scrollX,scrollY:scrollY,pageWidth:document.documentElement.scrollWidth,pageHeight:document.documentElement.scrollHeight})",
                    None,
                    lane,
                    run,
                )
                .await?;
                reply(format!("tab {}: {}", tab.id, info.as_str().map_or_else(|| json(&info), str::to_owned)))
            }
            "browser.screenshot" => self.screenshot(run).await,
            "browser.text" => {
                let target = text_argument("selector").map_or_else(
                    || "document.body".to_owned(),
                    |selector| format!("document.querySelector({})", literal(&selector)),
                );
                let text = Self::evaluate(&format!("({target}||{{innerText:''}}).innerText"), None, lane, run).await?;
                reply(match text {
                    JsonValue::String(text) => truncated(text),
                    _ => String::new(),
                })
            }
            "browser.tabs" => {
                let current = lane.current_tab(run).await.ok().map(|tab| tab.id);
                let lines: Vec<String> = lane
                    .tabs()
                    .await?
                    .into_iter()
                    .filter(|tab| !BrowserLane::is_internal(&tab.url) || Some(&tab.id) == current.as_ref())
                    .map(|tab| {
                        if BrowserLane::is_protected(&tab) {
                            format!("  {}  (protected page)", tab.id)
                        } else {
                            let marker = if Some(&tab.id) == current.as_ref() { "* " } else { "  " };
                            format!("{marker}{}  {}  {}", tab.id, tab.title, tab.url)
                        }
                    })
                    .collect();
                reply(if lines.is_empty() { "no tabs".into() } else { lines.join("\n") })
            }
            "browser.open" => {
                let url = text_argument("url").unwrap_or_else(|| "about:blank".into());
                let created = lane
                    .devtools
                    .send(
                        "Target.createTarget",
                        params(vec![("url", JsonValue::string("about:blank")), ("background", JsonValue::Bool(true))]),
                        None,
                        COMMAND_TIMEOUT,
                    )
                    .await?;
                let Some(target) = created.get("targetId").and_then(JsonValue::as_str) else {
                    return Err(BrowserError::Chrome("Chrome didn’t open a tab.".into()).into());
                };
                lane.attach(run, target).await?;
                reply(Self::navigate(&url, lane, run).await?)
            }
            "browser.switch" => {
                let tab = lane.resolve(&text_argument("tab").unwrap_or_default()).await?;
                lane.attach(run, &tab.id).await?;
                if flag("show") == Some(true) {
                    lane.devtools
                        .send(
                            "Target.activateTarget",
                            params(vec![("targetId", JsonValue::string(&tab.id))]),
                            None,
                            COMMAND_TIMEOUT,
                        )
                        .await?;
                }
                reply(format!("attached to {}: {} — {}", tab.id, tab.title, tab.url))
            }
            "browser.close" => {
                let tab = lane.resolve(&text_argument("tab").unwrap_or_default()).await?;
                if lane.current_tab(run).await.ok().map(|current| current.id).as_ref() == Some(&tab.id) {
                    lane.release(run).await;
                }
                lane.devtools
                    .send(
                        "Target.closeTarget",
                        params(vec![("targetId", JsonValue::string(&tab.id))]),
                        None,
                        COMMAND_TIMEOUT,
                    )
                    .await?;
                reply(format!("closed {}", tab.title))
            }
            "browser.goto" => reply(Self::navigate(&text_argument("url").unwrap_or_default(), lane, run).await?),
            "browser.click" => {
                let x = arguments.get("x").cloned().unwrap_or(JsonValue::Number(0.0));
                let y = arguments.get("y").cloned().unwrap_or(JsonValue::Number(0.0));
                let button = JsonValue::string(text_argument("button").unwrap_or_else(|| "left".into()));
                let count = (number_argument("count").unwrap_or(1.0) as i64).clamp(1, 3);
                Self::mouse(
                    lane,
                    run,
                    params(vec![("type", JsonValue::string("mouseMoved")), ("x", x.clone()), ("y", y.clone())]),
                )
                .await?;
                for click in 1..=count {
                    for kind in ["mousePressed", "mouseReleased"] {
                        Self::mouse(
                            lane,
                            run,
                            params(vec![
                                ("type", JsonValue::string(kind)),
                                ("x", x.clone()),
                                ("y", y.clone()),
                                ("button", button.clone()),
                                ("clickCount", JsonValue::Number(click as f64)),
                            ]),
                        )
                        .await?;
                    }
                }
                reply(format!("clicked {}, {}", json(&x), json(&y)))
            }
            "browser.hover" => {
                let x = arguments.get("x").cloned().unwrap_or(JsonValue::Number(0.0));
                let y = arguments.get("y").cloned().unwrap_or(JsonValue::Number(0.0));
                Self::mouse(lane, run, params(vec![("type", JsonValue::string("mouseMoved")), ("x", x), ("y", y)]))
                    .await?;
                reply("hovering".into())
            }
            "browser.drag" => {
                Self::drag(arguments, lane, run).await?;
                reply("dragged".into())
            }
            "browser.type" => {
                let text = text_argument("text").unwrap_or_default();
                if flag("keys") == Some(true) {
                    for character in text.chars() {
                        let key = if character == '\n' { "Enter".to_owned() } else { character.to_string() };
                        Self::press(&keys::stroke(&key, 0), lane, run).await?;
                    }
                } else {
                    lane.command(
                        "Input.insertText",
                        params(vec![("text", JsonValue::string(&text))]),
                        run,
                        COMMAND_TIMEOUT,
                    )
                    .await?;
                }
                reply(format!("typed {} characters", text.chars().count()))
            }
            "browser.key" => {
                let names: Vec<&str> = arguments
                    .get("modifiers")
                    .and_then(JsonValue::as_array)
                    .map(|items| items.iter().filter_map(JsonValue::as_str).collect())
                    .unwrap_or_default();
                let stroke = keys::stroke(&text_argument("key").unwrap_or_default(), keys::modifiers(&names));
                Self::press(&stroke, lane, run).await?;
                reply("pressed".into())
            }
            "browser.scroll" => {
                let amount = number_argument("amount").unwrap_or(600.0);
                let direction = text_argument("direction").unwrap_or_else(|| "down".into());
                let mut point = [arguments.get("x").cloned(), arguments.get("y").cloned()];
                if point.iter().any(Option::is_none) {
                    let center = Self::evaluate("[innerWidth/2,innerHeight/2]", None, lane, run).await?;
                    let center = center.as_array();
                    point = [
                        point[0].clone().or_else(|| center.and_then(|items| items.first()).cloned()),
                        point[1].clone().or_else(|| center.and_then(|items| items.last()).cloned()),
                    ];
                }
                let delta = |positive: &str, negative: &str| {
                    JsonValue::Number(if direction == positive {
                        amount
                    } else if direction == negative {
                        -amount
                    } else {
                        0.0
                    })
                };
                let [x, y] = point;
                Self::mouse(
                    lane,
                    run,
                    params(vec![
                        ("type", JsonValue::string("mouseWheel")),
                        ("x", x.unwrap_or(JsonValue::Number(400.0))),
                        ("y", y.unwrap_or(JsonValue::Number(300.0))),
                        ("deltaX", delta("right", "left")),
                        ("deltaY", delta("down", "up")),
                    ]),
                )
                .await?;
                let position = Self::evaluate("JSON.stringify([scrollX,scrollY])", None, lane, run).await?;
                reply(format!("scrolled; window scroll is now {}", position.as_str().unwrap_or("")))
            }
            "browser.js" => {
                let value = Self::evaluate(
                    &text_argument("expression").unwrap_or_default(),
                    text_argument("frame").as_deref(),
                    lane,
                    run,
                )
                .await?;
                reply(truncated(match value {
                    JsonValue::String(text) => text,
                    _ => json(&value),
                }))
            }
            "browser.wait" => {
                let seconds = number_argument("seconds").unwrap_or(10.0).min(30.0);
                let mut check = "document.readyState==='complete'".to_owned();
                if let Some(selector) = text_argument("selector") {
                    check += &format!("&&!!document.querySelector({})", literal(&selector));
                }
                if let Some(text) = text_argument("text") {
                    check += &format!("&&document.body.innerText.includes({})", literal(&text));
                }
                let seconds = seconds.max(0.0);
                let deadline = Instant::now() + Duration::from_secs_f64(seconds);
                if seconds == 0.0 {
                    return reply("still waiting after 0 s".into());
                }
                // Let Chrome finish attaching so the lane can release the session even if setup takes the whole budget.
                let session = lane.pin_wait(run).await?;
                cancel::check()?;
                let mut delay = Duration::from_millis(50);
                while Instant::now() < deadline {
                    let check_tab = async {
                        lane.check_wait(run, &session).await?;
                        runtime_evaluate(&check, |params| {
                            lane.devtools.send("Runtime.evaluate", params, Some(&session), EVALUATE_TIMEOUT)
                        })
                        .await
                    };
                    let result = tokio::select! {
                        biased;
                        timer = cancel::sleep(deadline.saturating_duration_since(Instant::now())) => {
                            timer?;
                            break;
                        }
                        result = check_tab => result,
                    };
                    match result {
                        Ok(JsonValue::Bool(true)) if Instant::now() < deadline => return reply("ready".into()),
                        Ok(_) => {}
                        Err(BrowserError::Chrome(message)) if message.contains("Execution context was destroyed") => {}
                        Err(error) => return Err(error.into()),
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    let pause = delay.min((remaining / 2).max(Duration::from_millis(30)));
                    cancel::sleep(pause.min(remaining)).await?;
                    delay = (delay + Duration::from_millis(50)).min(Duration::from_millis(250));
                }
                reply(format!("still waiting after {seconds} s"))
            }
            "browser.dialog" => {
                let mut entries = vec![("accept", JsonValue::Bool(flag("accept").unwrap_or(true)))];
                if let Some(text) = text_argument("text") {
                    entries.push(("promptText", JsonValue::string(text)));
                }
                lane.command("Page.handleJavaScriptDialog", params(entries), run, COMMAND_TIMEOUT).await?;
                reply("answered".into())
            }
            _ => Err(BrainError::other(format!("{name} is not a browser tool"))),
        }
    }

    async fn screenshot(&self, run: Uuid) -> Result<Vec<ModelContentPart>, BrainError> {
        let lane = self.lane.as_ref();
        let metrics = lane.command("Page.getLayoutMetrics", JsonValue::empty_object(), run, COMMAND_TIMEOUT).await?;
        let viewport = metrics.get("cssVisualViewport");
        let field = |key: &str| viewport.and_then(|viewport| viewport.get(key));
        let ratio = Self::evaluate("window.devicePixelRatio", None, lane, run).await?.as_f64().unwrap_or(1.0);
        let width = field("clientWidth").and_then(JsonValue::as_f64).unwrap_or(1280.0);
        let height = field("clientHeight").and_then(JsonValue::as_f64).unwrap_or(800.0);
        let clip = params(vec![
            ("x", field("pageX").cloned().unwrap_or(JsonValue::Number(0.0))),
            ("y", field("pageY").cloned().unwrap_or(JsonValue::Number(0.0))),
            ("width", JsonValue::Number(width)),
            ("height", JsonValue::Number(height)),
            ("scale", JsonValue::Number(1.0 / ratio.max(0.1))),
        ]);
        let shot = lane
            .command(
                "Page.captureScreenshot",
                params(vec![
                    ("format", JsonValue::string("jpeg")),
                    ("quality", JsonValue::Number(80.0)),
                    ("clip", clip),
                ]),
                run,
                Duration::from_secs(30),
            )
            .await?;
        let Some(data) = shot
            .get("data")
            .and_then(JsonValue::as_str)
            .and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded).ok())
        else {
            return Err(BrowserError::Chrome("Chrome returned no screenshot.".into()).into());
        };
        let tab = lane.current_tab(run).await?;
        Ok(vec![
            ModelContentPart::text(format!("{} — {} ({}×{} CSS px)", tab.title, tab.url, width as i64, height as i64)),
            ModelContentPart::image(data, "image/jpeg"),
        ])
    }

    async fn mouse(lane: &BrowserLane, run: Uuid, event: JsonValue) -> Result<JsonValue, BrowserError> {
        lane.command("Input.dispatchMouseEvent", event, run, COMMAND_TIMEOUT).await
    }

    async fn press(stroke: &keys::Stroke, lane: &BrowserLane, run: Uuid) -> Result<(), BrowserError> {
        for event in keys::events(stroke) {
            lane.command("Input.dispatchKeyEvent", event, run, COMMAND_TIMEOUT).await?;
        }
        Ok(())
    }

    async fn navigate(url: &str, lane: &BrowserLane, run: Uuid) -> Result<String, BrainError> {
        let mut loads = lane.devtools.loads();
        let result = lane
            .command("Page.navigate", params(vec![("url", JsonValue::string(url))]), run, Duration::from_secs(30))
            .await?;
        if let Some(failure) = result.get("errorText").and_then(JsonValue::as_str) {
            return Err(BrowserError::Chrome(format!("The page didn’t load: {failure}")).into());
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        // A dropped socket can recover while Chrome is still accepting connections.
        let mut lost_since = None;
        while Instant::now() < deadline {
            let started = Instant::now();
            let state = Self::evaluate("document.readyState", None, lane, run).await;
            cancel::check()?;
            match state {
                Ok(state) if state.as_str() == Some("complete") => break,
                Err(
                    error @ (BrowserError::ConnectionRefused
                    | BrowserError::NotRunning
                    | BrowserError::RemoteDebuggingOff),
                ) => match lost_since {
                    Some(since) if Instant::now() - since >= LOST_BROWSER_LIMIT => return Err(error.into()),
                    Some(_) => {}
                    None => lost_since = Some(started),
                },
                _ => lost_since = None,
            }
            let session = lane.attached_session(run);
            let mut fallback = std::pin::pin!(cancel::sleep(Duration::from_millis(250)));
            loop {
                tokio::select! {
                    timer = &mut fallback => break timer?,
                    load = loads.recv() => if load.ok() == session { break },
                }
            }
            cancel::check()?;
        }
        let tab = lane.current_tab(run).await?;
        BrowserLane::ensure_allowed(&tab)?;
        Ok(format!("loaded {} — {}", tab.title, tab.url))
    }

    /// Runs `expression` in the run's tab, or in its iframe whose URL contains `frame`, and returns its JSON value.
    pub async fn evaluate(
        expression: &str,
        frame: Option<&str>,
        lane: &BrowserLane,
        run: Uuid,
    ) -> Result<JsonValue, BrowserError> {
        let Some(frame) = frame else {
            return runtime_evaluate(expression, |params| {
                lane.command("Runtime.evaluate", params, run, EVALUATE_TIMEOUT)
            })
            .await;
        };
        lane.session(run).await?;
        let targets = lane.devtools.send("Target.getTargets", JsonValue::empty_object(), None, COMMAND_TIMEOUT).await?;
        let iframe = targets.get("targetInfos").and_then(JsonValue::as_array).and_then(|infos| {
            infos
                .iter()
                .find(|info| {
                    info.get("type").and_then(JsonValue::as_str) == Some("iframe")
                        && info.get("url").and_then(JsonValue::as_str).unwrap_or("").contains(frame)
                })
                .and_then(|info| info.get("targetId").cloned())
        });
        if let Some(target) = iframe {
            let attached = lane
                .devtools
                .send(
                    "Target.attachToTarget",
                    params(vec![("targetId", target), ("flatten", JsonValue::Bool(true))]),
                    None,
                    COMMAND_TIMEOUT,
                )
                .await?;
            let session = attached.get("sessionId").and_then(JsonValue::as_str).map(str::to_owned);
            let result = runtime_evaluate(expression, |params| {
                lane.devtools.send("Runtime.evaluate", params, session.as_deref(), EVALUATE_TIMEOUT)
            })
            .await;
            if let Some(session) = session {
                let devtools = lane.devtools.clone();
                tokio::spawn(async move {
                    let _ = devtools
                        .send(
                            "Target.detachFromTarget",
                            params(vec![("sessionId", JsonValue::string(session))]),
                            None,
                            COMMAND_TIMEOUT,
                        )
                        .await;
                });
            }
            return result;
        }
        let tree = lane.command("Page.getFrameTree", JsonValue::empty_object(), run, COMMAND_TIMEOUT).await?;
        let Some(frame_id) = frame_id(tree.get("frameTree"), frame) else {
            return Err(BrowserError::Chrome(format!("No frame’s URL contains “{frame}”.")));
        };
        let world = lane
            .command(
                "Page.createIsolatedWorld",
                params(vec![
                    ("frameId", JsonValue::string(frame_id)),
                    ("worldName", JsonValue::string("perry")),
                    ("grantUniveralAccess", JsonValue::Bool(true)),
                ]),
                run,
                COMMAND_TIMEOUT,
            )
            .await?;
        let Some(context) = world.get("executionContextId").cloned() else {
            return Err(BrowserError::Chrome("Chrome couldn’t open that frame.".into()));
        };
        runtime_evaluate(expression, |mut params| {
            if let JsonValue::Object(map) = &mut params {
                map.insert("contextId".into(), context.clone());
            }
            lane.command("Runtime.evaluate", params, run, EVALUATE_TIMEOUT)
        })
        .await
    }

    async fn drag(arguments: &JsonValue, lane: &BrowserLane, run: Uuid) -> Result<(), BrainError> {
        let value = |key: &str| arguments.get(key).and_then(JsonValue::as_f64).unwrap_or(0.0);
        let from = (value("fromX"), value("fromY"));
        let to = (value("toX"), value("toY"));
        let mouse = |kind: &'static str, point: (f64, f64), buttons: i64| {
            Self::mouse(
                lane,
                run,
                params(vec![
                    ("type", JsonValue::string(kind)),
                    ("x", JsonValue::Number(point.0)),
                    ("y", JsonValue::Number(point.1)),
                    ("button", JsonValue::string(if kind == "mouseMoved" && buttons == 0 { "none" } else { "left" })),
                    ("buttons", JsonValue::Number(buttons as f64)),
                    ("clickCount", JsonValue::Number(1.0)),
                ]),
            )
        };
        let intercept = |enabled: bool| {
            lane.command(
                "Input.setInterceptDrags",
                params(vec![("enabled", JsonValue::Bool(enabled))]),
                run,
                COMMAND_TIMEOUT,
            )
        };
        let session = lane.session(run).await?;
        intercept(true).await?;
        let dragged: Result<(), BrainError> = async {
            mouse("mouseMoved", from, 0).await?;
            mouse("mousePressed", from, 1).await?;
            let steps = 12;
            for step in 1..=steps {
                let t = f64::from(step) / f64::from(steps);
                mouse("mouseMoved", (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t), 1).await?;
                cancel::sleep(Duration::from_millis(16)).await?;
            }
            if let Some(data) = lane.devtools.take_drag_data(&session) {
                for kind in ["dragEnter", "dragOver", "drop"] {
                    lane.command(
                        "Input.dispatchDragEvent",
                        params(vec![
                            ("type", JsonValue::string(kind)),
                            ("x", JsonValue::Number(to.0)),
                            ("y", JsonValue::Number(to.1)),
                            ("data", data.clone()),
                        ]),
                        run,
                        COMMAND_TIMEOUT,
                    )
                    .await?;
                }
            }
            mouse("mouseReleased", to, 0).await?;
            Ok(())
        }
        .await;
        if let Err(error) = dragged {
            let _ = intercept(false).await;
            return Err(error);
        }
        intercept(false).await?;
        Ok(())
    }

    async fn connect(&self, name: Option<&str>, run: Uuid) -> Result<String, BrainError> {
        let lane = self.lane.as_ref();
        match lane.devtools.send("Browser.getVersion", JsonValue::empty_object(), None, CONNECT_TIMEOUT).await {
            Ok(_) => return Ok("Perry can already use the browser.".into()),
            Err(BrowserError::RemoteDebuggingOff | BrowserError::NotRunning) => {}
            Err(error) => return Err(error.into()),
        }
        let os = Os::current();
        let apps = self.workspace.running_apps();
        let running: Vec<RunningApp> =
            apps.iter().map(|app| RunningApp { app_id: app.id.clone(), name: app.name.clone() }).collect();
        let mut windows: Vec<_> = self.workspace.windows().into_iter().filter(|window| window.is_on_screen).collect();
        windows.sort_by_key(|window| window.z);
        let order: Vec<String> = windows.iter().map(|window| window.app.id.clone()).collect();
        let found = ChromeEndpoint::browser(os, name, &running, &order).and_then(|browser| {
            windows
                .iter()
                .map(|window| &window.app)
                .chain(apps.iter())
                .find(|app| app.id.eq_ignore_ascii_case(browser.app_id))
                .map(|app| (browser, app.clone()))
        });
        let Some((browser, app)) = found else {
            return Err(BrowserError::Chrome(name.map_or_else(
                || "Open Chrome, Edge, Brave or Arc and bring it to the front, or name the browser.".to_owned(),
                |name| format!("{name} isn’t open, or isn’t a Chrome-family browser."),
            ))
            .into());
        };
        let environment: Environment = std::env::vars().collect();
        let port_file = ChromeEndpoint::active_port_file(&browser, &environment, &ChromeEndpoint::home());
        let started = SystemTime::now();
        let cannot_open = || -> Result<String, BrainError> {
            Err(BrowserError::Chrome(format!(
                "Perry can’t open {INSPECT_URL} in {} on this system. Ask the user to open it and tick “Allow remote debugging for this browser instance”.",
                app.name
            ))
            .into())
        };
        match self.opener.as_ref().map(|opener| opener(&app, INSPECT_URL)) {
            None | Some(Err(ServiceError::Denied(_))) => return cannot_open(),
            Some(Err(error)) => return Err(BrainError::other(error.to_string())),
            Some(Ok(())) => {}
        }
        let _ = self.workspace.activate(&app);
        let clipboard = self.clipboard.clone();
        self.worker
            .with_worker(run, application_resources(Some(&app.id)), |worker| async move {
                let hint = ScreenTargetHint { bundle_id: Some(app.id.clone()), ..ScreenTargetHint::default() };
                let shown = |wait: Duration| {
                    let (worker, hint) = (worker.clone(), hint.clone());
                    async move {
                        let deadline = Instant::now() + wait;
                        while Instant::now() < deadline {
                            let captured = cancellable(worker.capture(Some(&hint), false)).await.ok();
                            if captured
                                .as_ref()
                                .and_then(|captured| captured.accessibility_snapshot.as_deref())
                                .is_some_and(|snapshot| {
                                    snapshot.contains("Allow remote debugging for this browser instance")
                                })
                            {
                                return Ok(true);
                            }
                            cancel::sleep(Duration::from_millis(300)).await?;
                        }
                        Ok::<_, BrainError>(false)
                    }
                };
                let mut page = shown(Duration::from_millis(1500)).await?;
                if !page && let Some(clipboard) = clipboard {
                    let _ = cancellable(worker.capture(Some(&hint), false)).await;
                    cancel::check()?;
                    let saved = clipboard.get_text();
                    clipboard.set_text(INSPECT_URL);
                    let mut pasted = Ok(());
                    for keys in [["ctrl", "l"], ["ctrl", "v"]] {
                        let operation = Operation::Hotkey { keys: keys.map(str::to_owned).into(), target: None };
                        pasted = cancellable(worker.execute(&ComputerAction::new("inspect-address", operation)))
                            .await
                            .map(drop);
                        if pasted.is_err() {
                            break;
                        }
                    }
                    if let Some(saved) = saved {
                        clipboard.set_text(&saved);
                    }
                    pasted?;
                    let enter = Operation::PressKey { key: "return".into(), modifiers: None, target: None };
                    cancellable(worker.execute(&ComputerAction::new("inspect-address", enter))).await?;
                    page = shown(Duration::from_secs(5)).await?;
                }
                if !page {
                    return Err(
                        BrowserError::Chrome("The browser didn’t show its remote debugging page.".into()).into()
                    );
                }
                let click = |step: &str, label: &str| ComputerAction {
                    step_id: step.into(),
                    operation: Operation::Click(ComputerTarget::Label { label: label.into(), point: None }),
                    expected_window: None,
                };
                let _ = cancellable(worker.execute(&click("inspect-section", "Remote debugging"))).await;
                cancellable(
                    worker.execute(&click("inspect-allow", "Allow remote debugging for this browser instance")),
                )
                .await?;
                Ok(())
            })
            .await?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !port_is_fresh(&port_file, started) && Instant::now() < deadline {
            cancel::sleep(Duration::from_millis(200)).await?;
        }
        if !port_is_fresh(&port_file, started) {
            return Err(BrowserError::Chrome("I opened chrome://inspect/#remote-debugging but couldn’t confirm the switch turned on. Ask the user to tick “Allow remote debugging for this browser instance” there.".into()).into());
        }
        match lane.devtools.send("Browser.getVersion", JsonValue::empty_object(), None, CONNECT_TIMEOUT).await {
            Ok(_) => {}
            Err(BrowserError::TimedOut(_)) => {
                return Err(BrowserError::Chrome("Remote debugging is on. The browser is asking the user to click Allow; ask them to click it, then try again.".into()).into());
            }
            Err(error) => return Err(error.into()),
        }
        let inspect_tabs = lane.tabs().await?.into_iter().filter(|tab| tab.url.starts_with("chrome://inspect"));
        for tab in inspect_tabs {
            let _ = lane
                .devtools
                .send(
                    "Target.closeTarget",
                    params(vec![("targetId", JsonValue::string(&tab.id))]),
                    None,
                    COMMAND_TIMEOUT,
                )
                .await;
        }
        Ok("Remote debugging is on and the user allowed Perry in. The browser.* tools work now.".into())
    }
}

fn port_is_fresh(port_file: &Path, started: SystemTime) -> bool {
    let threshold = started.checked_sub(Duration::from_secs(1)).unwrap_or(started);
    std::fs::metadata(port_file).and_then(|metadata| metadata.modified()).is_ok_and(|modified| modified >= threshold)
}

fn frame_id(node: Option<&JsonValue>, fragment: &str) -> Option<String> {
    let node = node?;
    let frame = node.get("frame");
    if let Some(url) = frame.and_then(|frame| frame.get("url")).and_then(JsonValue::as_str)
        && url.contains(fragment)
        && frame.and_then(|frame| frame.get("parentId")).is_some()
    {
        return frame.and_then(|frame| frame.get("id")).and_then(JsonValue::as_str).map(str::to_owned);
    }
    node.get("childFrames").and_then(JsonValue::as_array)?.iter().find_map(|child| frame_id(Some(child), fragment))
}

async fn runtime_evaluate<F, Fut>(expression: &str, send: F) -> Result<JsonValue, BrowserError>
where
    F: Fn(JsonValue) -> Fut,
    Fut: std::future::Future<Output = Result<JsonValue, BrowserError>>,
{
    let request = |expression: String| {
        JsonValue::object([
            ("returnByValue", JsonValue::Bool(true)),
            ("awaitPromise", JsonValue::Bool(true)),
            ("expression", JsonValue::string(expression)),
        ])
    };
    let mut response = send(request(expression.to_owned())).await?;
    if exception_text(&response).is_some_and(|text| text.contains("Illegal return statement")) {
        response = send(request(format!("(async function(){{{expression}\n}})()"))).await?;
    }
    if let Some(failure) = exception_text(&response) {
        return Err(BrowserError::Chrome(format!("JavaScript failed: {failure}")));
    }
    let result = response.get("result");
    if let Some(value) = result.and_then(|result| result.get("value")) {
        return Ok(value.clone());
    }
    if let Some(unserializable) =
        result.and_then(|result| result.get("unserializableValue")).and_then(JsonValue::as_str)
    {
        return Ok(JsonValue::string(unserializable));
    }
    Ok(JsonValue::Null)
}

fn exception_text(response: &JsonValue) -> Option<String> {
    let text = |value: Option<&JsonValue>| value.and_then(JsonValue::as_str).map(str::to_owned);
    let Some(details) = response.get("exceptionDetails") else {
        let result = response.get("result")?;
        return (result.get("subtype").and_then(JsonValue::as_str) == Some("error"))
            .then(|| text(result.get("description")).unwrap_or_else(|| "error".into()));
    };
    Some(
        text(details.get("exception").and_then(|exception| exception.get("description")))
            .or_else(|| text(details.get("text")))
            .unwrap_or_else(|| "error".into()),
    )
}

#[async_trait]
impl ToolExecutor for Tool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let content = self.tools.run(&self.spec.name, &call.arguments, context.run_id).await?;
        Ok(ToolResult::new(call.id, content, false))
    }
}
