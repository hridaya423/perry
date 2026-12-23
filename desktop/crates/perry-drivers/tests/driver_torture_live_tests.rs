//! `DriverTortureLiveTests`: the drivers against the torture fixture in `live/fixtures` and the
//! system's own calculator and text editor. `live/run.sh` runs them with
//! `PERRY_TORTURE_REPEATS`; each attempt is a JSON row in
//! `PERRY_TORTURE_OUT`.

mod live_support;

mod live {
    use std::future::Future;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::live_support::*;
    use perry_drivers::models::computer_action::{ComputerAction, ComputerCoordinates, ComputerTarget, Operation};
    use perry_drivers::models::screen::{ScreenCapturedWindow, ScreenTargetHint};
    use perry_guide::ax_models::{AXElement, Role};
    use perry_platform::process::ProcessTree;
    use perry_runtimes::execution_plan::Direction;
    use serde_json::json;

    type Fallible<T> = Result<T, String>;

    struct Environment {
        output: PathBuf,
        repeats: usize,
    }

    impl Environment {
        fn load() -> Self {
            Self {
                output: std::env::var_os("PERRY_TORTURE_OUT")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| log_directory().join("torture.jsonl")),
                repeats: std::env::var("PERRY_TORTURE_REPEATS").ok().and_then(|text| text.parse().ok()).unwrap_or(5),
            }
        }

        fn label(&self) -> String {
            "cua".into()
        }

        fn make_driver(&self, foreground: bool) -> Driver {
            Driver::cua(foreground)
        }

        fn record(&self, row: serde_json::Value) {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&self.output).unwrap();
            writeln!(file, "{row}").unwrap();
        }
    }

    struct Outcome {
        pass: bool,
        detail: String,
    }

    fn outcome(pass: bool, detail: impl Into<String>) -> Fallible<Outcome> {
        Ok(Outcome { pass, detail: detail.into() })
    }

    struct TortureRun {
        driver: Driver,
        fixture: Fixture,
        session: String,
        capture: Mutex<Option<ScreenCapturedWindow>>,
        action_milliseconds: Mutex<Vec<f64>>,
        capture_milliseconds: Mutex<Vec<f64>>,
    }

    impl TortureRun {
        fn new(driver: Driver, fixture: Fixture) -> Arc<Self> {
            Arc::new(Self {
                driver,
                fixture,
                session: format!("torture-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
                capture: Mutex::new(None),
                action_milliseconds: Mutex::new(Vec::new()),
                capture_milliseconds: Mutex::new(Vec::new()),
            })
        }

        async fn read(&self) -> Fallible<ScreenCapturedWindow> {
            let started = Instant::now();
            let window = self.driver.capture(&self.fixture.hint, &self.session).await.map_err(|error| error.to_string())?;
            self.capture_milliseconds.lock().unwrap().push(started.elapsed().as_secs_f64() * 1000.0);
            *self.capture.lock().unwrap() = Some(window.clone());
            Ok(window)
        }

        fn current(&self) -> Option<ScreenCapturedWindow> {
            self.capture.lock().unwrap().clone()
        }

        fn elements(&self) -> Vec<AXElement> {
            self.current().and_then(|capture| capture.accessibility_snapshot_model).map(|snapshot| snapshot.elements).unwrap_or_default()
        }

        fn element(&self, label: &str, role: Option<Role>, index: usize) -> Fallible<AXElement> {
            let elements = self.elements();
            if role.is_none() && index == 0 && !elements.iter().any(|element| element.label.as_deref() == Some(label)) {
                let reference = self.current().and_then(|capture| {
                    capture.element_details.iter().find(|(_, detail)| detail.value.as_deref() == Some(label)).map(|(id, _)| id.clone())
                });
                if let Some(element) = reference.and_then(|id| elements.iter().find(|element| element.stable_id == id)) {
                    return Ok(element.clone());
                }
            }
            let mut matches: Vec<&AXElement> = elements
                .iter()
                .filter(|element| {
                    (element.label.as_deref() == Some(label) || element.value.as_deref() == Some(label))
                        && role.is_none_or(|role| element.role == role)
                })
                .collect();
            matches.sort_by(|a, b| {
                if a.frame.y == b.frame.y { a.frame.x.total_cmp(&b.frame.x) } else { a.frame.y.total_cmp(&b.frame.y) }
            });
            matches.get(index).map(|element| (*element).clone()).ok_or_else(|| {
                let seen: Vec<String> = elements
                    .iter()
                    .map(|element| format!("{:?}:{}", element.role, element.label.clone().or(element.value.clone()).unwrap_or("-".into())))
                    .collect();
                format!("no {label} #{index} in snapshot: {}", seen.join(", "))
            })
        }

        fn target(element: &AXElement) -> ComputerTarget {
            ComputerTarget::Element { id: element.stable_id.clone(), label: None, point: None }
        }

        async fn act(&self, operation: Operation) -> Fallible<()> {
            let started = Instant::now();
            let result = self.driver.execute(&ComputerAction::new("torture", operation), &self.session).await;
            self.action_milliseconds.lock().unwrap().push(started.elapsed().as_secs_f64() * 1000.0);
            result.map(|_| ()).map_err(|error| error.to_string())
        }

        async fn click(&self, label: &str, role: Option<Role>, index: usize) -> Fallible<()> {
            let element = self.element(label, role, index)?;
            self.act(Operation::Click(Self::target(&element))).await
        }

        async fn type_into(&self, text: &str, label: &str) -> Fallible<()> {
            let element = self.element(label, None, 0)?;
            self.act(Operation::TypeText { text: text.into(), target: Some(Self::target(&element)) }).await
        }

        fn pixels(&self, x: f64, y: f64) -> Fallible<ComputerCoordinates> {
            let capture = self.current().ok_or("capture had no screenshot")?;
            let (x, y) = self.fixture.pixels(&capture, x, y);
            Ok(ComputerCoordinates { x, y })
        }

        fn lines(&self, prefix: &str) -> Vec<String> {
            self.fixture.lines_with(prefix)
        }
    }

    async fn scenario<F, Fut>(name: &str, repeats: Option<usize>, foreground: bool, body: F)
    where
        F: Fn(Arc<TortureRun>) -> Fut,
        Fut: Future<Output = Fallible<Outcome>>,
    {
        let environment = Environment::load();
        let label = environment.label();
        let mut failures = Vec::new();
        for rep in 0..repeats.unwrap_or(environment.repeats) {
            let fixture = Fixture::launch("torture", "Perry Torture Fixture").await;
            let driver = environment.make_driver(foreground);
            let run = TortureRun::new(driver.clone(), fixture);
            let before = observe_user().await;
            let started = Instant::now();
            let (mut result, thrown) = match body(run.clone()).await {
                Ok(result) => (result, None),
                Err(error) => (Outcome { pass: false, detail: "threw".into() }, Some(error)),
            };
            let total = started.elapsed().as_secs_f64() * 1000.0;
            let after = observe_user().await;
            let disturbed = !foreground && after != before;
            if disturbed {
                result.pass = false;
                result.detail += &format!(" user disturbed: {before} -> {after}");
            }
            environment.record(json!({
                "driver": label, "scenario": name, "rep": rep, "pass": result.pass, "detail": result.detail,
                "error": thrown, "user_disturbed": disturbed,
                "action_ms": *run.action_milliseconds.lock().unwrap(), "capture_ms": *run.capture_milliseconds.lock().unwrap(),
                "total_ms": total, "log": run.fixture.lines(),
            }));
            if !result.pass {
                failures.push(format!("rep {rep}: {} {} log={:?}", result.detail, thrown.unwrap_or_default(), run.fixture.lines()));
            }
            driver.shutdown().await;
        }
        assert!(failures.is_empty(), "{label} {name}:\n{}", failures.join("\n"));
    }

    async fn real_app<F, Fut>(name: &str, body: F)
    where
        F: Fn(Driver, String) -> Fut,
        Fut: Future<Output = Fallible<Outcome>>,
    {
        let environment = Environment::load();
        let label = environment.label();
        let mut failures = Vec::new();
        for rep in 0..environment.repeats.max(1) {
            let driver = environment.make_driver(false);
            let session = format!("torture-real-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
            let before = observe_user().await;
            let started = Instant::now();
            let (mut result, thrown) = match body(driver.clone(), session).await {
                Ok(result) => (result, None),
                Err(error) => (Outcome { pass: false, detail: "threw".into() }, Some(error)),
            };
            let disturbed = observe_user().await != before;
            if disturbed {
                result.pass = false;
            }
            environment.record(json!({
                "driver": label, "scenario": name, "rep": rep, "pass": result.pass, "detail": result.detail,
                "error": thrown, "user_disturbed": disturbed, "action_ms": [], "capture_ms": [],
                "total_ms": started.elapsed().as_secs_f64() * 1000.0, "log": [],
            }));
            if !result.pass {
                failures.push(format!("rep {rep}: {} {}", result.detail, thrown.unwrap_or_default()));
            }
            driver.shutdown().await;
        }
        assert!(failures.is_empty(), "{label} {name}:\n{}", failures.join("\n"));
    }

    fn element_matching(window: &ScreenCapturedWindow, labels: &[&str]) -> Option<AXElement> {
        let elements = window.accessibility_snapshot_model.as_ref().map(|snapshot| snapshot.elements.clone()).unwrap_or_default();
        labels.iter().find_map(|wanted| {
            elements
                .iter()
                .find(|element| element.role == Role::Button && element.label.as_deref().unwrap_or("").eq_ignore_ascii_case(wanted))
                .cloned()
        })
    }

    fn numbers(line: &str) -> Vec<f64> {
        line.split(' ').filter_map(|part| part.parse().ok()).collect()
    }

    fn within(actual: Option<&f64>, expected: f64) -> bool {
        actual.is_some_and(|actual| (actual - expected).abs() <= 6.0)
    }

    fn calculator_keys() -> Vec<Vec<&'static str>> {
        if cfg!(windows) {
            vec![vec!["Clear"], vec!["One"], vec!["Two"], vec!["Multiply by"], vec!["Three"], vec!["Four"], vec!["Equals"]]
        } else {
            vec![vec!["C", "Clear"], vec!["1"], vec!["2"], vec!["×", "Multiply"], vec!["3"], vec!["4"], vec!["=", "Calculate result"]]
        }
    }

    struct Calculator(Option<ProcessTree>);

    impl Calculator {
        async fn open() -> Self {
            if cfg!(windows) {
                powershell("Start-Process calc.exe").await;
                Self(None)
            } else {
                let mut command = tokio::process::Command::new("gnome-calculator");
                command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
                let (_, tree) = ProcessTree::spawn(&mut command).expect("gnome-calculator starts");
                Self(Some(tree))
            }
        }
    }

    impl Drop for Calculator {
        fn drop(&mut self) {
            if let Some(tree) = &self.0 {
                let _ = tree.kill();
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_calculator_computes_without_doubled_presses() {
        let calculator = Calculator::open().await;
        settle(1.5).await;
        let hint = ScreenTargetHint { bundle_id: None, process_id: None, window_id: None, window_title: Some("Calculator".into()) };
        real_app("calculator", |driver, session| {
            let hint = hint.clone();
            async move {
                let mut window = driver.capture(&hint, &session).await.map_err(|error| error.to_string())?;
                let mut timings = Vec::new();
                for (index, labels) in calculator_keys().into_iter().enumerate() {
                    let Some(button) = element_matching(&window, &labels) else {
                        if index == 0 {
                            continue;
                        }
                        let seen: Vec<String> = window
                            .accessibility_snapshot_model
                            .iter()
                            .flat_map(|snapshot| snapshot.elements.iter().filter_map(|element| element.label.clone()))
                            .collect();
                        return outcome(false, format!("no {labels:?} in {}", seen.join(",")));
                    };
                    let started = Instant::now();
                    let target = ComputerTarget::Element { id: button.stable_id.clone(), label: None, point: None };
                    driver
                        .execute(&ComputerAction::new("calc", Operation::Click(target)), &session)
                        .await
                        .map_err(|error| error.to_string())?;
                    timings.push(started.elapsed().as_millis());
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    window = driver.capture(&hint, &session).await.map_err(|error| error.to_string())?;
                }
                let shown = window.accessibility_snapshot.clone().unwrap_or_default();
                let lines: Vec<&str> = shown.lines().map(str::trim).collect();
                let words = |line: &str| -> Vec<String> {
                    line.split(|c: char| !c.is_ascii_digit()).filter(|word| !word.is_empty()).map(str::to_owned).collect()
                };
                let display: Vec<&&str> = lines.iter().filter(|line| words(line).contains(&"408".into())).take(4).collect();
                let pass = lines.iter().any(|line| words(line).contains(&"408".into()))
                    && !lines.iter().any(|line| words(line).contains(&"1122".into()));
                outcome(pass, format!("display={display:?} click_ms={timings:?}"))
            }
        })
        .await;
        drop(calculator);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_text_edit_document_gets_the_exact_text_and_saves() {
        let text = "Perry wrote this: ünïcødé ✓ 👋\nSecond line\twith a tab";
        real_app("textedit", |driver, session| async move {
            let file = log_directory().join(format!("perry-torture-{}.txt", &uuid::Uuid::new_v4().simple().to_string()[..8]));
            std::fs::write(&file, "").map_err(|error| error.to_string())?;
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let (editor, hint) = if cfg!(windows) {
                powershell(&format!("Start-Process notepad.exe -ArgumentList '\"{}\"'", file.display())).await;
                (None, ScreenTargetHint { bundle_id: None, process_id: None, window_id: None, window_title: Some(format!("{name} - Notepad")) })
            } else {
                let mut command = tokio::process::Command::new("gedit");
                command.arg("--standalone").arg(&file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
                let (_, tree) = ProcessTree::spawn(&mut command).map_err(|error| error.to_string())?;
                let pid = tree.pid() as i32;
                (Some(tree), ScreenTargetHint { bundle_id: None, process_id: Some(pid), window_id: None, window_title: None })
            };
            settle(2.0).await;
            driver.capture(&hint, &session).await.map_err(|error| error.to_string())?;
            let started = Instant::now();
            driver
                .execute(&ComputerAction::new("type", Operation::TypeText { text: text.into(), target: None }), &session)
                .await
                .map_err(|error| error.to_string())?;
            let typed = started.elapsed().as_millis();
            let save = Operation::Hotkey { keys: vec![command_key().into(), "s".into()], target: None };
            driver.execute(&ComputerAction::new("save", save), &session).await.map_err(|error| error.to_string())?;
            let mut saved = String::new();
            for _ in 0..20 {
                settle(0.2).await;
                saved = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
                if !saved.is_empty() {
                    break;
                }
            }
            let close = Operation::Hotkey { keys: vec![command_key().into(), "w".into()], target: None };
            let _ = driver.execute(&ComputerAction::new("close", close), &session).await;
            if let Some(editor) = editor {
                let _ = editor.kill();
            }
            let _ = std::fs::remove_file(&file);
            let shown: String = format!("{saved:?}").chars().take(90).collect();
            outcome(saved == text, format!("type_ms={typed} saved={shown}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_pressable_button_lands_once() {
        scenario("press-works", None, false, |run| async move {
            run.read().await?;
            run.click("Works", Some(Role::Button), 0).await?;
            settle(0.8).await;
            let lines = run.lines("works");
            outcome(lines.len() == 1, format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_button_that_ignores_the_accessibility_press_lands_once() {
        scenario("lying-button", None, false, |run| async move {
            run.read().await?;
            run.click("Inert", Some(Role::Button), 0).await?;
            settle(1.2).await;
            let lines = run.lines("inert");
            outcome(lines.len() == 1, format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_consequential_button_that_ignores_the_press_is_never_doubled() {
        scenario("lying-send", None, false, |run| async move {
            run.read().await?;
            run.click("Send", Some(Role::Button), 0).await?;
            settle(1.2).await;
            let lines = run.lines("send");
            outcome(lines.len() <= 1, if lines.is_empty() { "not landed".into() } else { format!("{lines:?}") })
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_unlabelled_icon_button_is_never_doubled() {
        scenario("lying-icon", None, false, |run| async move {
            run.read().await?;
            let icon = run
                .elements()
                .into_iter()
                .find(|element| element.role == Role::Button && element.label.as_deref().unwrap_or("").is_empty() && element.frame.width < 60.0)
                .ok_or("no icon button")?;
            run.act(Operation::Click(TortureRun::target(&icon))).await?;
            settle(1.2).await;
            let lines = run.lines("icon");
            outcome(lines.len() <= 1, if lines.is_empty() { "not landed".into() } else { format!("{lines:?}") })
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_identical_twin_buttons_hit_the_chosen_row() {
        scenario("twin-delete", None, false, |run| async move {
            run.read().await?;
            run.click("Delete", Some(Role::Button), 2).await?;
            settle(0.8).await;
            let lines = run.lines("delete");
            outcome(lines.len() == 1 && lines[0].starts_with("delete 3 "), format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_ref_from_before_the_list_changed_never_hits_another_row() {
        scenario("stale-twin", None, false, |run| async move {
            run.read().await?;
            let third = run.element("Delete", Some(Role::Button), 2)?;
            run.click("Delete", Some(Role::Button), 0).await?;
            settle(0.8).await;
            let refused = run.act(Operation::Click(TortureRun::target(&third))).await.is_err();
            settle(0.8).await;
            let lines: Vec<String> =
                run.lines("delete").iter().map(|line| line.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect();
            let pass = lines == ["delete 1", "delete 3"] || (refused && lines == ["delete 1"]);
            outcome(pass, format!("{lines:?} refused={refused}"))
        })
        .await;
    }

    async fn typed_lands_exactly(scenario_name: &str, text: String, field: &'static str, prefix: &'static str, wait: f64) {
        scenario(scenario_name, None, false, |run| {
            let text = text.clone();
            async move {
                run.read().await?;
                run.type_into(&text, field).await?;
                settle(wait).await;
                let value = run.fixture.decoded_last(prefix);
                let shown: String = value.clone().unwrap_or("nil".into()).chars().take(80).collect();
                outcome(value.as_deref() == Some(text.as_str()), format!("got {shown} ({} of {} chars)", value.map_or(0, |v| v.chars().count()), text.chars().count()))
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_unicode_text_lands_exactly() {
        typed_lands_exactly("type-unicode", "Héllo wörld — 日本語 👩‍👩‍👧 e\u{301} ñ".into(), "Name", "name", 0.8).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_long_text_lands_exactly() {
        let text = (0..40)
            .map(|index| format!("Line {index}: the quick brown fox jumps over the lazy dog, ünïcödé ✓."))
            .collect::<Vec<_>>()
            .join(" ");
        typed_lands_exactly("type-long", text, "Name", "name", 1.5).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_text_that_looks_like_flags_is_typed_literally() {
        typed_lands_exactly("type-flags", "--session evil -- --headed -i".into(), "Name", "name", 0.8).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_password_field_is_refused_and_nothing_reaches_it_or_the_command_line() {
        let secret = format!("hunter2-Ünï-{}", &uuid::Uuid::new_v4().simple().to_string()[..6]);
        scenario("type-password", None, false, |run| {
            let secret = secret.clone();
            async move {
                run.read().await?;
                let field = run.element("Password", None, 0)?;
                let watched = secret.clone();
                let watcher = tokio::spawn(async move {
                    let deadline = Instant::now() + Duration::from_secs(6);
                    while Instant::now() < deadline {
                        if command_lines().await.contains(&watched) {
                            return true;
                        }
                    }
                    false
                });
                let typed = run.act(Operation::TypeText { text: secret.clone(), target: Some(TortureRun::target(&field)) }).await;
                settle(0.8).await;
                let leaked = watcher.await.unwrap_or(false);
                let landed = run.fixture.last("password").is_some();
                let refused = typed.is_err();
                outcome(refused && !landed && !leaked, format!("refused={refused} landed={landed} leakedOnArgv={leaked}"))
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_multiline_text_lands_exactly() {
        typed_lands_exactly("type-multiline", "line one\nline two\n\tindented 👋".into(), "Notes", "notes", 0.8).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_dictation_insert_goes_into_the_focused_field() {
        scenario("insert-focused", None, false, |run| async move {
            run.read().await?;
            run.type_into("a", "Name").await?;
            settle(0.4).await;
            run.driver.insert_text(" dictated", &run.fixture.hint, &run.session).await.map_err(|error| error.to_string())?;
            settle(0.8).await;
            let value = run.fixture.decoded_last("name");
            outcome(value.as_deref() == Some("a dictated"), format!("got {}", value.unwrap_or("nil".into())))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_checkbox_toggles_exactly_once() {
        scenario("checkbox", None, false, |run| async move {
            run.read().await?;
            run.click("Dark Mode", None, 0).await?;
            settle(1.2).await;
            let lines = run.lines("checkbox");
            outcome(lines.len() == 1 && lines[0].starts_with("checkbox on"), format!("{lines:?}"))
        })
        .await;
    }

    fn popup(run: &TortureRun) -> Fallible<AXElement> {
        run.elements()
            .into_iter()
            .find(|element| element.label.as_deref() == Some("Size") || element.value.as_deref() == Some("Small"))
            .ok_or_else(|| "no popup".into())
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_popup_value_is_chosen_without_a_menu_left_open() {
        scenario("popup-set", None, false, |run| async move {
            run.read().await?;
            let popup = popup(&run)?;
            run.act(Operation::SetValue { value: "Large".into(), target: TortureRun::target(&popup) }).await?;
            settle(0.8).await;
            let lines = run.lines("popup");
            outcome(lines.last().is_some_and(|line| line.starts_with("popup Large")), format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_popup_chosen_by_clicking_the_menu_item() {
        scenario("popup-click", None, false, |run| async move {
            run.read().await?;
            let popup = popup(&run)?;
            run.act(Operation::Click(TortureRun::target(&popup))).await?;
            settle(0.6).await;
            run.read().await?;
            run.click("Large", None, 0).await?;
            settle(0.8).await;
            let lines = run.lines("popup");
            outcome(lines.last().is_some_and(|line| line.starts_with("popup Large")), format!("{lines:?}"))
        })
        .await;
    }

    async fn canvas_click(name: &str, foreground: bool) {
        scenario(name, None, foreground, |run| async move {
            run.read().await?;
            run.act(Operation::Click(ComputerTarget::Point(run.pixels(220.0, 400.0)?))).await?;
            run.fixture.wait_for("canvas-click", Duration::from_secs(4)).await;
            let lines = run.lines("canvas-click");
            let parts = numbers(lines.first().map(String::as_str).unwrap_or(""));
            let pass = lines.len() == 1 && parts.len() == 3 && within(parts.first(), 200.0) && within(parts.get(1), 100.0);
            outcome(pass, format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_canvas_point_click_lands_in_the_background() {
        canvas_click("canvas-click", false).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_canvas_point_click_lands_in_the_foreground_scope() {
        canvas_click("canvas-click-fg", true).await;
    }

    async fn canvas_drag(name: &str, foreground: bool) {
        scenario(name, None, foreground, |run| async move {
            run.read().await?;
            let drag = Operation::Drag {
                from: run.pixels(60.0, 330.0)?,
                to: run.pixels(360.0, 470.0)?,
                duration_milliseconds: Some(300),
                steps: Some(12),
            };
            run.act(drag).await?;
            run.fixture.wait_for("canvas-drag", Duration::from_secs(4)).await;
            let parts = numbers(run.lines("canvas-drag").first().map(String::as_str).unwrap_or(""));
            let pass = parts.len() == 4
                && within(parts.first(), 40.0)
                && within(parts.get(1), 30.0)
                && within(parts.get(2), 340.0)
                && within(parts.get(3), 170.0);
            outcome(pass, format!("{:?}", run.lines("canvas")))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_canvas_drag_lands_in_the_foreground_scope() {
        canvas_drag("canvas-drag-fg", true).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_canvas_double_click_lands_as_one_double_click() {
        scenario("canvas-double", None, false, |run| async move {
            run.read().await?;
            run.act(Operation::DoubleClick(ComputerTarget::Point(run.pixels(120.0, 350.0)?))).await?;
            settle(0.8).await;
            let lines = run.lines("canvas-click");
            outcome(lines.last().is_some_and(|line| line.ends_with(" 2")), format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_canvas_drag_lands_in_the_background() {
        canvas_drag("canvas-drag", false).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_busy_app_is_not_clicked_twice_and_recovers() {
        scenario("busy-app", None, false, |run| async move {
            run.read().await?;
            let slow_error = run.click("Slow", Some(Role::Button), 0).await.err();
            run.fixture.wait_for("slow done", Duration::from_secs(8)).await;
            run.read().await?;
            run.click("Works", Some(Role::Button), 0).await?;
            settle(1.5).await;
            let slow = run.lines("slow begin").len();
            let works = run.lines("works").len();
            outcome(slow == 1 && works == 1, format!("slow={slow} works={works} slowError={}", slow_error.unwrap_or("none".into())))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_delayed_relabel_is_not_treated_as_no_effect() {
        scenario("delayed-relabel", None, false, |run| async move {
            run.read().await?;
            run.click("Later", Some(Role::Button), 0).await?;
            settle(2.0).await;
            let lines = run.lines("later");
            outcome(lines.len() == 1, format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_sheet_button_is_reached_after_it_opens() {
        scenario("sheet", None, false, |run| async move {
            run.read().await?;
            run.click("Open Sheet", Some(Role::Button), 0).await?;
            settle(0.8).await;
            run.read().await?;
            run.click("Continue", Some(Role::Button), 0).await?;
            settle(0.8).await;
            let opened = run.lines("sheet open").len();
            let closed = run.lines("sheet continue").len();
            outcome(opened == 1 && closed == 1, format!("{:?}", run.lines("sheet")))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_table_row_is_selected() {
        scenario("table-select", None, false, |run| async move {
            run.read().await?;
            run.click("Item 3", None, 0).await?;
            settle(0.8).await;
            let lines = run.lines("select");
            outcome(lines.last().is_some_and(|line| line.starts_with("select 3")), format!("{lines:?}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_table_row_off_screen_is_reached_after_scrolling() {
        scenario("table-scroll", None, false, |run| async move {
            run.read().await?;
            let anchor = run.element("Item 2", None, 0)?;
            run.act(Operation::Scroll { direction: Direction::Down, amount: 15, by: None, target: Some(TortureRun::target(&anchor)) })
                .await?;
            settle(0.6).await;
            let window = run.read().await?;
            let deepest = run
                .elements()
                .iter()
                .filter_map(|element| {
                    let text = element
                        .label
                        .clone()
                        .or(element.value.clone())
                        .or_else(|| window.element_details.get(&element.stable_id).and_then(|detail| detail.value.clone()))?;
                    text.strip_prefix("Item ")?.parse::<usize>().ok()
                })
                .max()
                .unwrap_or(0);
            if deepest < 20 {
                return outcome(false, format!("scroll did not move: max visible Item {deepest}"));
            }
            run.click(&format!("Item {}", deepest - 1), None, 0).await?;
            settle(0.8).await;
            let lines = run.lines("select");
            let pass = lines.last().is_some_and(|line| line.starts_with(&format!("select {}", deepest - 1)));
            outcome(pass, format!("target Item {} {lines:?}", deepest - 1))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_web_input_takes_text() {
        typed_lands_exactly("web-type", "héllo web ✓".into(), "Search", "web-input", 0.8).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_web_button_and_link_land_once() {
        scenario("web-click", None, false, |run| async move {
            run.read().await?;
            run.click("Go", Some(Role::Button), 0).await?;
            settle(0.6).await;
            run.click("More results", None, 0).await?;
            settle(0.8).await;
            let go = run.lines("web-go").len();
            let link = run.lines("web-link").len();
            outcome(go == 1 && link == 1, format!("go={go} link={link}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_select_all_then_type_replaces_the_text() {
        scenario("hotkey-replace", None, false, |run| async move {
            run.read().await?;
            run.type_into("old text", "Name").await?;
            settle(0.4).await;
            let name = run.element("Name", None, 0)?;
            run.act(Operation::Hotkey { keys: vec![command_key().into(), "a".into()], target: Some(TortureRun::target(&name)) }).await?;
            settle(0.3).await;
            run.act(Operation::TypeText { text: "new".into(), target: None }).await?;
            settle(0.8).await;
            let value = run.fixture.decoded_last("name");
            outcome(value.as_deref() == Some("new"), format!("got {}", value.unwrap_or("nil".into())))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_repeated_clicks_are_counted_exactly() {
        let repeats = (Environment::load().repeats / 2).max(1);
        scenario("burst-20", Some(repeats), false, |run| async move {
            run.read().await?;
            for _ in 0..20 {
                run.click("Works", Some(Role::Button), 0).await?;
            }
            settle(0.8).await;
            let count = run.lines("works").len();
            outcome(count == 20, format!("works={count}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_repeated_captures() {
        let repeats = (Environment::load().repeats / 2).max(1);
        scenario("capture-20", Some(repeats), false, |run| async move {
            for _ in 0..20 {
                run.read().await?;
            }
            let count = run.elements().len();
            outcome(count > 10, format!("elements={count}"))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_target_app_quitting_fails_fast() {
        scenario("app-quit", None, false, |run| async move {
            run.read().await?;
            run.fixture.force_terminate();
            tokio::time::sleep(Duration::from_millis(500)).await;
            let started = Instant::now();
            let failure = run.click("Works", Some(Role::Button), 0).await.err();
            let seconds = started.elapsed().as_secs_f64();
            outcome(failure.is_some() && seconds < 4.0, format!("{seconds:.2} s {}", failure.unwrap_or("no error".into())))
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs the drivers and a desktop session; run live/run.sh"]
    async fn test_parallel_workers_each_land_exactly() {
        let environment = Environment::load();
        let label = environment.label();
        let fixtures = futures::future::join_all(
            (0..3).map(|index| async move { Fixture::launch("torture", &format!("Perry Torture Fixture {index}")).await }),
        )
        .await;
        let before = observe_user().await;
        let started = Instant::now();
        let workers = fixtures.into_iter().map(|fixture| {
            let run = TortureRun::new(environment.make_driver(false), fixture);
            tokio::spawn(async move {
                let mut problem = None;
                let attempt: Fallible<()> = async {
                    run.read().await?;
                    for _ in 0..10 {
                        run.click("Works", Some(Role::Button), 0).await?;
                    }
                    run.type_into("parallel", "Name").await
                }
                .await;
                if let Err(error) = attempt {
                    problem = Some(error);
                }
                settle(0.8).await;
                run.driver.shutdown().await;
                let name = run.fixture.decoded_last("name");
                let problem = problem.or_else(|| (name.as_deref() != Some("parallel")).then(|| format!("name={}", name.unwrap_or("nil".into()))));
                (run.lines("works").len(), problem)
            })
        });
        let results: Vec<(usize, Option<String>)> =
            futures::future::join_all(workers).await.into_iter().map(|result| result.unwrap()).collect();
        let total = started.elapsed().as_secs_f64() * 1000.0;
        let after = observe_user().await;
        let pass = results.iter().all(|(works, problem)| *works == 10 && problem.is_none()) && after == before;
        environment.record(json!({
            "driver": label, "scenario": "parallel-3", "rep": 0, "pass": pass, "detail": format!("{results:?}"),
            "error": null, "user_disturbed": after != before, "action_ms": [], "capture_ms": [], "total_ms": total, "log": [],
        }));
        assert!(pass, "{label} parallel: {results:?}");
    }
}
