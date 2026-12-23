mod agent_support;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, joined_text};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext};
use perry_core::TrustTier;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::agent::observations::AgentObservationStore;
use perry_engine::agent::worker_context::ToolWorkerContext;
use perry_engine::agent::worker_lease::testing::FakeScreenWorkers;
use perry_engine::browser::devtools::{
    BrowserError, ChromeDevTools, ChromeEndpoint, Environment, Os, ProfileBase, RunningApp,
};
use perry_engine::browser::lane::{BrowserLane, COMMAND_TIMEOUT, keys};
use perry_engine::browser::tools::BrowserTools;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

#[derive(Default)]
struct FakeState {
    pages: Vec<(String, String, String)>,
    received: Vec<String>,
    connections: Vec<(mpsc::UnboundedSender<Message>, JoinHandle<()>)>,
}

struct FakeChrome {
    state: Arc<Mutex<FakeState>>,
    url: String,
    listener: JoinHandle<()>,
}

impl FakeChrome {
    async fn new(pages: &[(&str, &str, &str)]) -> FakeChrome {
        let state = Arc::new(Mutex::new(FakeState {
            pages: pages.iter().map(|(id, title, url)| ((*id).into(), (*title).into(), (*url).into())).collect(),
            ..FakeState::default()
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://127.0.0.1:{}/devtools/browser/fake", listener.local_addr().unwrap().port());
        let accepting = state.clone();
        let listener = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(socket) = tokio_tungstenite::accept_async(stream).await else { continue };
                let (mut write, mut read) = socket.split();
                let (outgoing, mut queue) = mpsc::unbounded_channel::<Message>();
                let serving = accepting.clone();
                let replies = outgoing.clone();
                let task = tokio::spawn(async move {
                    let writer = tokio::spawn(async move {
                        while let Some(message) = queue.recv().await {
                            if write.send(message).await.is_err() {
                                return;
                            }
                        }
                    });
                    while let Some(Ok(Message::Text(text))) = read.next().await {
                        let Ok(request) = JsonValue::parse(text.as_bytes()) else { continue };
                        if let Some(reply) = Self::reply(&serving, &request) {
                            let _ = replies.send(Message::text(reply.to_json_string()));
                        }
                    }
                    writer.abort();
                });
                accepting.lock().unwrap().connections.push((outgoing, task));
            }
        });
        FakeChrome { state, url, listener }
    }

    fn reply(state: &Mutex<FakeState>, request: &JsonValue) -> Option<JsonValue> {
        let text = |value: Option<&JsonValue>| value.and_then(JsonValue::as_str).unwrap_or("").to_owned();
        let method = text(request.get("method"));
        let mut state = state.lock().unwrap();
        state.received.push(method.clone());
        let params = request.get("params");
        let session = request.get("sessionId").and_then(JsonValue::as_str).map(str::to_owned);
        let id = request.get("id").cloned().unwrap_or_default();
        let object = |entries: Vec<(&str, JsonValue)>| JsonValue::object(entries);
        let result = match method.as_str() {
            "Never.answer" => return None,
            "Broken.method" => {
                return Some(object(vec![
                    ("id", id),
                    (
                        "error",
                        object(vec![
                            ("code", JsonValue::Number(-32601.0)),
                            ("message", JsonValue::string("'Broken.method' wasn't found")),
                        ]),
                    ),
                ]));
            }
            "Browser.getVersion" => object(vec![("product", JsonValue::string("Fake/1"))]),
            "Target.getTargets" => object(vec![(
                "targetInfos",
                JsonValue::Array(
                    state
                        .pages
                        .iter()
                        .map(|(id, title, url)| {
                            object(vec![
                                ("targetId", JsonValue::string(id)),
                                ("type", JsonValue::string("page")),
                                ("title", JsonValue::string(title)),
                                ("url", JsonValue::string(url)),
                            ])
                        })
                        .collect(),
                ),
            )]),
            "Target.getTargetInfo" => {
                let target = text(params.and_then(|params| params.get("targetId")));
                let page = state.pages.iter().find(|(id, _, _)| *id == target).cloned().unwrap_or_default();
                object(vec![(
                    "targetInfo",
                    object(vec![
                        ("targetId", JsonValue::string(page.0)),
                        ("title", JsonValue::string(page.1)),
                        ("url", JsonValue::string(page.2)),
                    ]),
                )])
            }
            "Target.attachToTarget" => object(vec![(
                "sessionId",
                JsonValue::string(format!("S-{}", text(params.and_then(|params| params.get("targetId"))))),
            )]),
            "Runtime.evaluate" => {
                let expression = text(params.and_then(|params| params.get("expression")));
                if expression.starts_with("return") {
                    object(vec![
                        (
                            "result",
                            object(vec![
                                ("type", JsonValue::string("object")),
                                ("subtype", JsonValue::string("error")),
                            ]),
                        ),
                        (
                            "exceptionDetails",
                            object(vec![
                                ("text", JsonValue::string("Uncaught")),
                                (
                                    "exception",
                                    object(vec![(
                                        "description",
                                        JsonValue::string("SyntaxError: Illegal return statement"),
                                    )]),
                                ),
                            ]),
                        ),
                    ])
                } else {
                    let value = format!("evaluated {expression} in {}", session.as_deref().unwrap_or("browser"));
                    object(vec![(
                        "result",
                        object(vec![("type", JsonValue::string("string")), ("value", JsonValue::string(value))]),
                    )])
                }
            }
            _ => JsonValue::empty_object(),
        };
        Some(object(vec![("id", id), ("result", result)]))
    }

    fn methods(&self) -> Vec<String> {
        self.state.lock().unwrap().received.clone()
    }

    fn retitle(&self, id: &str, title: &str) {
        if let Some(page) = self.state.lock().unwrap().pages.iter_mut().find(|page| page.0 == id) {
            page.1 = title.into();
        }
    }

    fn push(&self, method: &str, params: JsonValue, session: &str) {
        let message = JsonValue::object([
            ("method", JsonValue::string(method)),
            ("params", params),
            ("sessionId", JsonValue::string(session)),
        ]);
        for (outgoing, _) in &self.state.lock().unwrap().connections {
            let _ = outgoing.send(Message::text(message.to_json_string()));
        }
    }

    fn drop_connections(&self) {
        for (_, task) in self.state.lock().unwrap().connections.drain(..) {
            task.abort();
        }
    }

    fn devtools(&self) -> ChromeDevTools {
        let url = self.url.clone();
        ChromeDevTools::new(Arc::new(move || {
            let url = url.clone();
            Box::pin(async move { Ok(url) })
        }))
    }

    fn lane(&self) -> BrowserLane {
        BrowserLane::new(self.devtools(), None)
    }
}

impl Drop for FakeChrome {
    fn drop(&mut self) {
        self.listener.abort();
        self.drop_connections();
    }
}

fn temporary_home() -> PathBuf {
    let home = std::env::temp_dir().join(format!("perry-browser-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&home).unwrap();
    home
}

#[test]
fn test_active_port_file_gives_port_and_path() {
    assert_eq!(ChromeEndpoint::active_port("9222\n/devtools/browser/abc\n").map(|active| active.0), Some(9222));
    assert_eq!(
        ChromeEndpoint::active_port("9222\n/devtools/browser/abc\n").map(|active| active.1),
        Some("/devtools/browser/abc".to_owned())
    );
    assert_eq!(ChromeEndpoint::active_port("9222\r\n/devtools/browser/abc\r\n").map(|active| active.0), Some(9222));
    assert!(ChromeEndpoint::active_port("").is_none());
    assert!(ChromeEndpoint::active_port("nope\n/x").is_none());
}

#[test]
fn test_remote_debugging_toggle_is_read_from_local_state() {
    assert_eq!(
        ChromeEndpoint::remote_debugging_setting(br#"{"devtools":{"remote_debugging":{"user-enabled":false}}}"#),
        Some(false)
    );
    assert_eq!(
        ChromeEndpoint::remote_debugging_setting(br#"{"devtools":{"remote_debugging":{"user-enabled":true}}}"#),
        Some(true)
    );
    assert_eq!(ChromeEndpoint::remote_debugging_setting(b"{}"), None);
}

#[tokio::test]
async fn test_discovery_explains_how_to_turn_on_remote_debugging() {
    let home = temporary_home();
    let environment = Environment::new();
    let os = Os::current();
    let profile = ChromeEndpoint::profile_directory(&ChromeEndpoint::browsers(os)[0], &environment, &home);
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("Local State"), br#"{"devtools":{"remote_debugging":{"user-enabled":false}}}"#)
        .unwrap();
    let error = ChromeEndpoint::discover(&environment, &home, os).await.unwrap_err();
    assert_eq!(error, BrowserError::RemoteDebuggingOff);
    assert!(error.to_string().contains("browser.connect"));
    let overridden: Environment =
        [(ChromeEndpoint::OVERRIDE_KEY.to_owned(), "ws://127.0.0.1:1/devtools/browser/x".to_owned())].into();
    let direct = ChromeEndpoint::discover(&overridden, &home, os).await.unwrap();
    assert_eq!(direct, "ws://127.0.0.1:1/devtools/browser/x");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn test_connect_only_touches_the_browser_named_or_in_front() {
    let app = |id: &str, name: &str| RunningApp { app_id: id.into(), name: name.into() };
    let running = [
        app("com.google.Chrome", "Google Chrome"),
        app("com.google.chrome.for.testing", "Google Chrome for Testing"),
        app("com.apple.finder", "Finder"),
    ];
    let behind_chrome: Vec<String> =
        ["dev.perry.Perry", "com.google.chrome.for.testing", "com.google.Chrome"].map(String::from).into();
    let pick = |name: Option<&str>, order: &[String]| {
        ChromeEndpoint::browser(Os::MacOs, name, &running, order).map(|browser| browser.app_id)
    };
    assert_eq!(
        pick(Some("Google Chrome for Testing"), &["com.google.Chrome".into()]),
        Some("com.google.chrome.for.testing")
    );
    assert_eq!(pick(None, &behind_chrome), Some("com.google.chrome.for.testing"));
    assert_eq!(pick(Some("Brave Browser"), &behind_chrome), None, "a named browser that isn't open is never swapped");
    assert_eq!(pick(Some("Finder"), &behind_chrome), None);
    assert_eq!(pick(None, &["dev.perry.Perry".into()]), None, "with no browser window on screen, nothing is picked");
}

#[test]
fn test_connect_finds_browsers_by_windows_executable() {
    let running = [
        RunningApp { app_id: "msedge.exe".into(), name: "Microsoft Edge".into() },
        RunningApp { app_id: "explorer.exe".into(), name: "File Explorer".into() },
    ];
    let order: Vec<String> = ["explorer.exe", "MSEDGE.EXE"].map(String::from).into();
    let browser = ChromeEndpoint::browser(Os::Windows, None, &running, &order).expect("Edge is in front");
    assert_eq!(browser.app_id, "msedge.exe");
    assert_eq!(browser.base, ProfileBase::LocalAppData);
    assert!(ChromeEndpoint::browser(Os::Windows, Some("File Explorer"), &running, &order).is_none());
    let environment: Environment = [("LOCALAPPDATA".to_owned(), "C:/Users/me/AppData/Local".to_owned())].into();
    let file = ChromeEndpoint::active_port_file(&browser, &environment, &PathBuf::from("C:/Users/me"));
    assert_eq!(
        file,
        PathBuf::from("C:/Users/me/AppData/Local")
            .join("Microsoft")
            .join("Edge")
            .join("User Data")
            .join("DevToolsActivePort")
    );
    assert!(ChromeEndpoint::is_browser(Os::Windows, "chrome.exe"));
    assert!(!ChromeEndpoint::is_browser(Os::Windows, "com.google.Chrome"));
}

#[test]
fn test_connect_finds_browsers_by_linux_desktop_file() {
    let running = [RunningApp { app_id: "google-chrome.desktop".into(), name: "Google Chrome".into() }];
    let browser = ChromeEndpoint::browser(Os::Linux, Some("Google Chrome"), &running, &[]).expect("Chrome is open");
    assert_eq!(browser.base, ProfileBase::Config);
    let home = PathBuf::from("/home/me");
    let file = ChromeEndpoint::active_port_file(&browser, &Environment::new(), &home);
    assert_eq!(file, home.join(".config").join("google-chrome").join("DevToolsActivePort"));
    let environment: Environment = [("XDG_CONFIG_HOME".to_owned(), "/xdg".to_owned())].into();
    assert_eq!(
        ChromeEndpoint::active_port_file(&browser, &environment, &home),
        PathBuf::from("/xdg").join("google-chrome").join("DevToolsActivePort")
    );
    assert!(ChromeEndpoint::is_browser(Os::Linux, "chromium.desktop"));
    assert!(!ChromeEndpoint::is_browser(Os::Linux, "chrome.exe"));
}

#[test]
fn test_mac_browser_profiles_live_in_application_support() {
    let browser = ChromeEndpoint::browsers(Os::MacOs)[0];
    assert_eq!(browser.app_id, "com.google.Chrome");
    assert_eq!(
        ChromeEndpoint::active_port_file(&browser, &Environment::new(), &PathBuf::from("/Users/me")),
        PathBuf::from("/Users/me/Library/Application Support/Google/Chrome/DevToolsActivePort")
    );
    assert!(ChromeEndpoint::is_browser(Os::MacOs, "com.brave.browser"));
}

#[test]
fn test_keys_carry_the_codes_a_real_keyboard_sends() {
    let types = |events: &[JsonValue]| {
        events
            .iter()
            .map(|event| event.get("type").and_then(JsonValue::as_str).unwrap_or("").to_owned())
            .collect::<Vec<_>>()
    };
    let shifted = keys::stroke("!", 0);
    assert_eq!(shifted.code, "Digit1");
    assert_eq!(shifted.virtual_key, 49);
    assert_eq!(shifted.modifiers, 8);
    let enter = keys::events(&keys::stroke("Enter", 0));
    assert_eq!(types(&enter), ["keyDown", "keyUp"]);
    assert_eq!(enter[0].get("text").and_then(JsonValue::as_str), Some("\r"));
    let letter = keys::events(&keys::stroke("a", 0));
    assert_eq!(types(&letter), ["keyDown", "char", "keyUp"]);
    let select_all = keys::events(&keys::stroke("a", keys::modifiers(&["cmd"])));
    assert_eq!(types(&select_all), ["rawKeyDown", "keyUp"]);
    assert_eq!(select_all[0].get("commands"), Some(&JsonValue::Array(vec![JsonValue::string("SelectAll")])));
    assert!(select_all[0].get("text").is_none(), "a shortcut must not type its letter");
    assert_eq!(keys::stroke("é", 0).code, "");
    assert_eq!(keys::events(&keys::stroke("é", 0))[1].get("text").and_then(JsonValue::as_str), Some("é"));
}

#[tokio::test]
async fn test_commands_go_to_the_tab_in_front_and_replies_match_their_requests() {
    let chrome =
        FakeChrome::new(&[("T1", "Docs", "https://example.com/docs"), ("T2", "Mail", "https://example.com/mail")])
            .await;
    let lane = chrome.lane();
    let run = Uuid::new_v4();
    let value = BrowserTools::evaluate("document.title", None, &lane, run).await.unwrap();
    assert_eq!(value.as_str(), Some("evaluated document.title in S-T1"));
    let tab = lane.attach(run, "T2").await.unwrap();
    assert_eq!(tab.title, "Mail");
    let second = BrowserTools::evaluate("1+1", None, &lane, run).await.unwrap();
    assert_eq!(second.as_str(), Some("evaluated 1+1 in S-T2"));
    assert!(chrome.methods().contains(&"Target.detachFromTarget".to_owned()), "the previous tab is released");
}

#[tokio::test]
async fn test_illegal_return_is_retried_inside_a_function() {
    let chrome = FakeChrome::new(&[("T1", "Docs", "https://example.com")]).await;
    let value = BrowserTools::evaluate("return 5", None, &chrome.lane(), Uuid::new_v4()).await.unwrap();
    assert_eq!(value.as_str(), Some("evaluated (async function(){return 5\n})() in S-T1"));
}

#[tokio::test]
async fn test_sensitive_pages_are_refused_like_sensitive_windows() {
    let chrome = FakeChrome::new(&[("T1", "Acme Checkout", "https://shop.example/checkout")]).await;
    let error = BrowserTools::evaluate("document.title", None, &chrome.lane(), Uuid::new_v4()).await.unwrap_err();
    assert_eq!(error, BrowserError::ProtectedPage);
    assert!(!chrome.methods().contains(&"Runtime.evaluate".to_owned()));
    assert!(!chrome.methods().contains(&"Target.attachToTarget".to_owned()));
}

#[tokio::test]
async fn test_a_page_that_becomes_sensitive_is_refused_on_the_next_call() {
    let chrome = FakeChrome::new(&[("T1", "Cart", "https://shop.example/cart")]).await;
    let lane = chrome.lane();
    let run = Uuid::new_v4();
    BrowserTools::evaluate("1", None, &lane, run).await.unwrap();
    chrome.retitle("T1", "Payment details");
    assert_eq!(BrowserTools::evaluate("2", None, &lane, run).await.unwrap_err(), BrowserError::ProtectedPage);
    let evaluations = chrome.methods().iter().filter(|method| *method == "Runtime.evaluate").count();
    assert_eq!(evaluations, 1);
}

#[tokio::test]
async fn test_an_open_dialog_is_reported_and_chrome_errors_surface() {
    let chrome = FakeChrome::new(&[("T1", "Docs", "https://example.com")]).await;
    let lane = chrome.lane();
    let run = Uuid::new_v4();
    let session = lane.session(run).await.unwrap();
    chrome.push(
        "Page.javascriptDialogOpening",
        JsonValue::object([("type", JsonValue::string("confirm")), ("message", JsonValue::string("Leave?"))]),
        &session,
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while lane.dialog(run).await.unwrap().is_none() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let dialog = lane.dialog(run).await.unwrap().expect("the dialog is reported");
    assert_eq!(dialog.get("message").and_then(JsonValue::as_str), Some("Leave?"));
    let error = lane.command("Broken.method", JsonValue::empty_object(), run, COMMAND_TIMEOUT).await.unwrap_err();
    assert_eq!(error, BrowserError::Chrome("'Broken.method' wasn't found".into()));
}

#[tokio::test]
async fn test_an_unanswered_command_times_out_and_a_lost_connection_fails_waiting_calls() {
    let chrome = FakeChrome::new(&[("T1", "Docs", "https://example.com")]).await;
    let devtools = chrome.devtools();
    let error =
        devtools.send("Never.answer", JsonValue::empty_object(), None, Duration::from_millis(200)).await.unwrap_err();
    assert_eq!(error, BrowserError::TimedOut("Never.answer".into()));
    let waiting = {
        let devtools = devtools.clone();
        tokio::spawn(async move {
            devtools.send("Never.answer", JsonValue::empty_object(), None, Duration::from_secs(10)).await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    chrome.drop_connections();
    assert_eq!(waiting.await.unwrap().unwrap_err(), BrowserError::ConnectionLost);
    let reconnected =
        devtools.send("Target.getTargets", JsonValue::empty_object(), None, COMMAND_TIMEOUT).await.unwrap();
    assert_eq!(reconnected.get("targetInfos").and_then(JsonValue::as_array).map(Vec::len), Some(1));
}

fn browser_host(lane: BrowserLane) -> PerryToolHost {
    let tools = BrowserTools {
        lane: Arc::new(lane),
        worker: ToolWorkerContext {
            workers: Arc::new(FakeScreenWorkers::new(Arc::new(FakeScreenWorker::default()))),
            lease: None,
            observations: Arc::new(AgentObservationStore::default()),
            permissions: agent_support::granted(),
        },
        workspace: Arc::new(MemoryWorkspace::default()),
        opener: None,
        clipboard: None,
    };
    PerryToolHost::new(tools.executors())
}

#[tokio::test]
async fn test_connect_opens_the_inspect_page_only_in_the_browser_window_in_front() {
    let id = if cfg!(windows) { "chrome.exe" } else { "google-chrome.desktop" };
    let chrome =
        |process_id| perry_platform::workspace::AppRef { id: id.into(), name: "Google Chrome".into(), process_id };
    let window = |app, z| perry_platform::workspace::Window {
        id: z as u64 + 1,
        app,
        title: "Chrome".into(),
        frame: perry_platform::geometry::Rect { x: 0.0, y: 0.0, width: 800.0, height: 600.0 },
        z,
        is_on_screen: true,
    };
    let workspace = Arc::new(MemoryWorkspace::default());
    *workspace.apps.lock().unwrap() = vec![chrome(11), chrome(22)];
    *workspace.windows.lock().unwrap() = vec![window(chrome(11), 1), window(chrome(22), 0)];
    let asked = Arc::new(Mutex::new(Vec::new()));
    let opener: perry_engine::browser::tools::BrowserOpener = {
        let asked = asked.clone();
        Arc::new(move |app, _url| {
            asked.lock().unwrap().push(app.process_id);
            Err(perry_platform::service::ServiceError::Denied("lab".into()))
        })
    };
    let tools = BrowserTools {
        lane: Arc::new(BrowserLane::new(
            ChromeDevTools::new(Arc::new(|| Box::pin(async { Err(BrowserError::NotRunning) }))),
            None,
        )),
        worker: ToolWorkerContext {
            workers: Arc::new(FakeScreenWorkers::new(Arc::new(FakeScreenWorker::default()))),
            lease: None,
            observations: Arc::new(AgentObservationStore::default()),
            permissions: agent_support::granted(),
        },
        workspace: workspace.clone(),
        opener: Some(opener),
        clipboard: None,
    };
    let host = PerryToolHost::new(tools.executors());
    let call = ToolCall::new("1", "browser.connect", JsonValue::object([("name", JsonValue::string("Google Chrome"))]));
    let context = ToolContext::new(ToolSurface::Agent)
        .approving(|_, _| async { perry_brain::tools::tool_host::ToolApproval::ApprovedOnce });
    host.handle(call, context).await;
    assert_eq!(*asked.lock().unwrap(), vec![22], "only the Chrome whose window is in front is asked");
    assert!(workspace.activated.lock().unwrap().iter().all(|app| app.process_id == 22));
}

#[test]
fn test_running_page_scripts_and_connecting_need_approval() {
    let host = browser_host(BrowserLane::new(
        ChromeDevTools::new(Arc::new(|| Box::pin(async { Err(BrowserError::NotRunning) }))),
        None,
    ));
    assert_eq!(host.spec("browser.js").map(|spec| spec.tier), Some(TrustTier::Orange));
    assert_eq!(host.spec("browser.connect").map(|spec| spec.tier), Some(TrustTier::Orange));
    for name in ["browser.page", "browser.screenshot", "browser.text", "browser.tabs", "browser.wait"] {
        let spec = host.spec(name).expect(name);
        assert_eq!(spec.tier, TrustTier::Green, "{name}");
        assert!(spec.read_only, "{name}");
    }
    for name in [
        "browser.open",
        "browser.switch",
        "browser.close",
        "browser.goto",
        "browser.click",
        "browser.hover",
        "browser.drag",
        "browser.type",
        "browser.key",
        "browser.scroll",
        "browser.dialog",
    ] {
        assert_eq!(host.spec(name).map(|spec| spec.tier), Some(TrustTier::Yellow), "{name}");
    }
    assert!(host.specs(ToolSurface::Guide).iter().all(|spec| !spec.name.starts_with("browser.")));
}

#[tokio::test]
async fn test_tab_lists_hide_sensitive_pages_and_switching_to_one_is_refused() {
    let chrome = FakeChrome::new(&[
        ("T1", "Docs", "https://example.com/docs"),
        ("T2", "Acme Bank", "https://bank.example/accounts"),
        ("T3", "chrome://settings", "chrome://settings"),
    ])
    .await;
    let host = browser_host(chrome.lane());
    let context = ToolContext::new(ToolSurface::Agent);
    let listed = host.handle(ToolCall::new("1", "browser.tabs", JsonValue::empty_object()), context.clone()).await;
    let text = joined_text(&listed.content);
    assert!(text.contains("  T2  (protected page)"), "{text}");
    assert!(!text.contains("Acme Bank") && !text.contains("bank.example"), "{text}");
    assert!(!text.contains("T3"), "{text}");
    assert!(text.contains("* T1  Docs  https://example.com/docs"), "{text}");
    let switched = host
        .handle(ToolCall::new("2", "browser.switch", JsonValue::object([("tab", JsonValue::string("Bank"))])), context)
        .await;
    assert!(switched.is_error);
    assert!(joined_text(&switched.content).contains("sensitive information"));
    let attaches = chrome.methods().iter().filter(|method| *method == "Target.attachToTarget").count();
    assert_eq!(attaches, 1, "only the first page in front was attached");
}

#[tokio::test]
async fn test_closing_a_sensitive_tab_is_refused() {
    let chrome =
        FakeChrome::new(&[("T1", "Docs", "https://example.com/docs"), ("T2", "Acme Bank", "https://bank.example")])
            .await;
    let host = browser_host(chrome.lane());
    let closed = host
        .handle(
            ToolCall::new("1", "browser.close", JsonValue::object([("tab", JsonValue::string("bank.example"))])),
            ToolContext::new(ToolSurface::Agent),
        )
        .await;
    assert!(closed.is_error);
    assert!(joined_text(&closed.content).contains("sensitive information"));
    assert!(!chrome.methods().contains(&"Target.closeTarget".to_owned()));
}
