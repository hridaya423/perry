//! Test double for the child processes Perry's brain talks to. It stands in for the Swift tests'
//! Python and shell fixtures, so the same scenarios run on Windows. The mode is the first argument
//! when it names one, otherwise the leading part of this executable's file name.

use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

const MODES: [&str; 7] = ["mcp", "codex", "claude-ok", "claude-broken", "acp-readonly", "tree", "sleeper"];

fn main() {
    let first = std::env::args().nth(1).unwrap_or_default();
    let mode = if MODES.contains(&first.as_str()) {
        first
    } else {
        let stem = std::env::current_exe()
            .ok()
            .and_then(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let stem = stem.strip_prefix("fake-").unwrap_or(&stem).to_owned();
        MODES.iter().find(|mode| stem.starts_with(*mode)).map(|mode| (*mode).to_owned()).unwrap_or_default()
    };
    match mode.as_str() {
        "mcp" => mcp(),
        "codex" => Codex::run(),
        "claude-ok" => claude_ok(),
        "claude-broken" => claude_broken(),
        "acp-readonly" => acp_readonly(),
        "tree" => tree(),
        "sleeper" => sleep_forever(),
        _ => {
            eprintln!("perry-brain-fake: unknown mode");
            std::process::exit(2);
        }
    }
}

/// Python's `json.dumps` with its default separators and `ensure_ascii`.
fn dumps(value: &Value) -> String {
    let mut out = String::new();
    write_value(value, &mut out);
    out
}

fn write_value(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if number.is_i64() || number.is_u64() {
                out.push_str(&number.to_string());
            } else {
                out.push_str(&float_repr(number.as_f64().unwrap_or(0.0)));
            }
        }
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_string(key, out);
                out.push_str(": ");
                write_value(item, out);
            }
            out.push('}');
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if negative { "-" } else { "" };
    if (-4..16).contains(&exponent) {
        let point = exponent + 1;
        let body = if point <= 0 {
            format!("0.{}{}", "0".repeat((-point) as usize), digits)
        } else if point as usize >= digits.len() {
            format!("{}{}.0", digits, "0".repeat(point as usize - digits.len()))
        } else {
            format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
        };
        format!("{sign}{body}")
    } else {
        let mantissa = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        format!("{sign}{mantissa}e{exponent_sign}{:02}", exponent.abs())
    }
}

struct Output(Mutex<std::io::Stdout>);

impl Output {
    fn send(&self, message: &Value) {
        let mut stdout = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = writeln!(stdout, "{}", dumps(message));
        let _ = stdout.flush();
    }
}

fn output() -> Arc<Output> {
    Arc::new(Output(Mutex::new(std::io::stdout())))
}

fn mcp() {
    let out = output();
    let page_one = json!([{
        "name": "search",
        "description": "Search things",
        "inputSchema": {"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"]},
        "annotations": {"readOnlyHint": true},
    }]);
    let page_two = json!([{"name": "mutate", "description": "Change things", "inputSchema": {"type": "object"}}]);
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(line) else { continue };
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let Some(rid) = request.get("id").filter(|id| !id.is_null()).cloned() else { continue };
        let params = request.get("params").filter(|params| truthy(params)).cloned().unwrap_or_else(|| json!({}));
        let reply = match method {
            "initialize" => json!({"jsonrpc": "2.0", "id": rid, "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "Fake Tools", "version": "1.0"},
            }}),
            "tools/list" if params.get("cursor").and_then(Value::as_str) == Some("page2") => {
                json!({"jsonrpc": "2.0", "id": rid, "result": {"tools": page_two}})
            }
            "tools/list" => json!({"jsonrpc": "2.0", "id": rid, "result": {"tools": page_one, "nextCursor": "page2"}}),
            "tools/call" => {
                let name = params.get("name").cloned().unwrap_or_else(|| json!(""));
                if name == "fail_tool" {
                    json!({"jsonrpc": "2.0", "id": rid, "result": {
                        "content": [{"type": "text", "text": "boom"}],
                        "isError": true,
                    }})
                } else {
                    let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                    let text = dumps(&json!({"name": name, "arguments": arguments}));
                    json!({"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": text}]}})
                }
            }
            "ping" => json!({"jsonrpc": "2.0", "id": rid, "result": {}}),
            _ => json!({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "unknown method"}}),
        };
        out.send(&reply);
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn sleep_forever() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn tree() {
    let Some(pids) = std::env::args().nth(2) else {
        eprintln!("perry-brain-fake: tree needs a pid file");
        std::process::exit(2);
    };
    let exe = std::env::current_exe().expect("own path");
    let mut child = std::process::Command::new(exe)
        .arg("sleeper")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("sleeper starts");
    let partial = format!("{pids}.partial");
    std::fs::write(&partial, format!("{} {}\n", std::process::id(), child.id())).expect("pid file");
    std::fs::rename(&partial, &pids).expect("pid file");
    let _ = child.wait();
    sleep_forever();
}

fn drain_stdin() {
    let mut sink = Vec::new();
    let _ = std::io::stdin().lock().read_to_end(&mut sink);
}

fn claude_ok() {
    drain_stdin();
    let mut stdout = std::io::stdout();
    let _ = writeln!(
        stdout,
        r#"{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Hello"}}}},"parent_tool_use_id":null}}"#
    );
    let _ = writeln!(stdout, r#"{{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}}"#);
    let _ = stdout.flush();
}

fn claude_broken() {
    drain_stdin();
    eprintln!("boom");
    std::process::exit(3);
}

fn acp_readonly() {
    let out = output();
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut mode = "agent".to_owned();
    while let Some(Ok(line)) = lines.next() {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { std::process::exit(1) };
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            std::process::exit(1);
        }
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => out.send(&json!({"jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": 1,
                "agentCapabilities": {"promptCapabilities": {"image": true}},
            }})),
            "session/new" => out.send(&json!({"jsonrpc": "2.0", "id": id, "result": {
                "sessionId": "s1",
                "modes": {"availableModes": [{"id": "agent"}, {"id": "ask"}]},
            }})),
            "session/set_mode" => {
                mode = message["params"]["modeId"].as_str().unwrap_or_default().to_owned();
                out.send(&json!({"jsonrpc": "2.0", "id": id, "result": {}}));
            }
            "session/prompt" => {
                out.send(&json!({"jsonrpc": "2.0", "id": 900, "method": "session/request_permission", "params": {
                    "sessionId": "s1",
                    "toolCall": {"title": "Run shell: ls ~"},
                    "options": [{"optionId": "yes", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}],
                }}));
                let Some(Ok(answer)) = lines.next() else { std::process::exit(1) };
                let answer: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
                let chosen = answer["result"]["outcome"]["optionId"].as_str().unwrap_or_default().to_owned();
                out.send(&json!({"jsonrpc": "2.0", "method": "session/update", "params": {
                    "sessionId": "s1",
                    "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("{mode}:{chosen}")}},
                }}));
                out.send(&json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}));
                return;
            }
            _ => {}
        }
    }
}

struct CodexState {
    dynamic_tools: Option<Value>,
    turn_thread: Option<String>,
    seq: u64,
    thread_turns: BTreeMap<String, u64>,
}

struct Codex {
    out: Arc<Output>,
    scenario: String,
    state_file: String,
    log_path: String,
    log_lock: Mutex<()>,
    state: Mutex<CodexState>,
}

impl Codex {
    fn run() {
        let codex = Arc::new(Codex {
            out: output(),
            scenario: std::env::var("SCENARIO").unwrap_or_else(|_| "b".into()),
            state_file: std::env::var("FAKE_STATE").unwrap_or_default(),
            log_path: std::env::var("FAKE_LOG").unwrap_or_default(),
            log_lock: Mutex::new(()),
            state: Mutex::new(CodexState {
                dynamic_tools: None,
                turn_thread: None,
                seq: 0,
                thread_turns: BTreeMap::new(),
            }),
        });
        codex.log(&json!({"fake": "started", "scenario": codex.scenario}));
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match stdin.lock().read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let message: Value = match serde_json::from_str(&line) {
                Ok(message) => message,
                Err(_) => std::process::exit(1),
            };
            let has = |key: &str| message.get(key).is_some();
            if has("id") && (has("result") || has("error")) {
                codex.log(&message);
                if message.get("id") == Some(&json!(9001)) && codex.scenario == "c" {
                    codex.answer_tool_call(&message);
                }
                continue;
            }
            if has("method") && !has("id") {
                codex.log(&message);
                continue;
            }
            if has("method") && has("id") {
                codex.handle_request(&message);
            }
        }
    }

    fn log(&self, message: &Value) {
        if self.log_path.is_empty() {
            return;
        }
        let _guard = self.log_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let path = std::path::Path::new(&self.log_path);
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{}", dumps(message));
        }
    }

    fn effective_scenario(&self) -> String {
        if self.scenario == "d" && !self.state_file.is_empty() {
            if std::path::Path::new(&self.state_file).exists() {
                return "b".into();
            }
            let _ = std::fs::write(&self.state_file, "once");
            return "d".into();
        }
        self.scenario.clone()
    }

    fn respond(&self, id: &Value, result: Value) {
        self.out.send(&json!({"id": id, "result": result}));
    }

    fn respond_error(&self, id: &Value, message: String) {
        self.out.send(&json!({"id": id, "error": {"code": -32000, "message": message}}));
    }

    fn notify(&self, method: &str, params: Value) {
        self.out.send(&json!({"method": method, "params": params}));
    }

    fn state(&self) -> std::sync::MutexGuard<'_, CodexState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn answer_tool_call(&self, message: &Value) {
        let result = message.get("result").cloned().unwrap_or_else(|| json!({}));
        let items = result.get("contentItems").cloned().unwrap_or_else(|| json!([]));
        let first_text = items.as_array().and_then(|items| items.first()).and_then(|item| item.get("text"));
        let ok = result.get("success").is_some_and(truthy)
            && items.as_array().is_some_and(|items| !items.is_empty())
            && first_text == Some(&json!("sunny"));
        if !ok {
            eprintln!("tool call response assertion failed: {}", dumps(message));
            std::process::exit(3);
        }
        let thread = self.state().turn_thread.clone().unwrap_or_else(|| "thr_1".into());
        self.notify(
            "item/agentMessage/delta",
            json!({"threadId": thread, "turnId": "turn_1", "itemId": "it_2", "delta": "It is sunny."}),
        );
        self.notify(
            "turn/completed",
            json!({"threadId": thread, "turn": {"id": "turn_1", "status": "completed", "items": []}}),
        );
    }

    fn handle_request(self: &Arc<Self>, message: &Value) {
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let params = message.get("params").filter(|params| truthy(params)).cloned().unwrap_or_else(|| json!({}));
        let param = |key: &str| params.get(key).filter(|value| truthy(value)).cloned();
        self.log(message);
        match method {
            "initialize" => {
                if self.scenario == "delayed-initialize" {
                    let release = format!("{}.release", self.log_path);
                    while !std::path::Path::new(&release).exists() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                if self.scenario == "blocked-initialize" {
                    perry_platform::process::ignore_termination_requests();
                    self.log(&json!({"blocked_pid": std::process::id()}));
                    std::thread::sleep(Duration::from_secs(60));
                }
                self.respond(&id, json!({"userAgent": "fake-codex/0.0.0"}));
            }
            "account/read" => {
                if self.scenario == "a" {
                    self.respond(&id, json!({"requiresOpenaiAuth": true, "account": null}));
                } else {
                    self.respond(
                        &id,
                        json!({
                            "requiresOpenaiAuth": true,
                            "account": {"type": "chatgpt", "email": "tester@example.com", "planType": "pro"},
                        }),
                    );
                }
            }
            "account/login/start" => {
                self.respond(
                    &id,
                    json!({"type": "chatgpt", "authUrl": "https://example.invalid/auth?loginId=login-1", "loginId": "login-1"}),
                );
                if self.scenario == "a" {
                    let codex = self.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(200));
                        codex.notify("account/login/completed", json!({"success": true, "loginId": "login-1"}));
                    });
                }
            }
            "account/login/cancel" => self.respond(&id, json!({"status": "canceled"})),
            "account/logout" => self.respond(&id, json!({})),
            "account/rateLimits/read" => self.respond(
                &id,
                json!({
                    "rateLimits": {
                        "planType": "pro",
                        "primary": {"usedPercent": 42, "windowDurationMins": 300, "resetsAt": 1893456000},
                        "secondary": {"usedPercent": 10, "windowDurationMins": 10080, "resetsAt": 1894060800},
                    },
                    "rateLimitsByLimitId": null,
                }),
            ),
            "model/list" => self.respond(
                &id,
                json!({
                    "data": [{
                        "id": "gpt-5.5",
                        "model": "gpt-5.5",
                        "displayName": "GPT-5.5",
                        "description": "fake",
                        "hidden": false,
                        "isDefault": true,
                        "defaultReasoningEffort": "medium",
                        "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "medium"}],
                        "inputModalities": ["text", "image"],
                    }],
                    "nextCursor": null,
                }),
            ),
            "thread/start" => {
                let tid = {
                    let mut state = self.state();
                    state.seq += 1;
                    state.dynamic_tools = params.get("dynamicTools").cloned();
                    format!("thr_{}", state.seq)
                };
                self.respond(
                    &id,
                    json!({
                        "approvalPolicy": "never",
                        "approvalsReviewer": "user",
                        "cwd": param("cwd").unwrap_or_else(|| json!("/tmp")),
                        "model": param("model").unwrap_or_else(|| json!("gpt-5.5")),
                        "modelProvider": "openai",
                        "sandbox": {"type": "readOnly"},
                        "thread": {"id": tid},
                    }),
                );
            }
            "turn/start" => self.start_turn(&id, &params),
            "turn/interrupt" => {
                self.respond(&id, json!({}));
                self.notify(
                    "turn/completed",
                    json!({
                        "threadId": params.get("threadId").cloned().unwrap_or_else(|| json!("thr_1")),
                        "turn": {"id": params.get("turnId").cloned().unwrap_or_else(|| json!("turn_1")), "status": "interrupted", "items": []},
                    }),
                );
            }
            _ => self.respond(&id, json!({})),
        }
    }

    fn start_turn(&self, id: &Value, params: &Value) {
        let tid_value = params.get("threadId").cloned().unwrap_or_else(|| json!("thr_1"));
        let tid = tid_value.as_str().map(str::to_owned).unwrap_or_else(|| dumps(&tid_value));
        let turns = {
            let mut state = self.state();
            state.turn_thread = Some(tid.clone());
            let turns = state.thread_turns.entry(tid.clone()).or_insert(0);
            *turns += 1;
            *turns
        };
        if self.scenario == "stale-turn" && tid == "thr_1" && turns > 1 {
            self.respond_error(id, format!("unknown thread {tid}"));
            return;
        }
        self.respond(id, json!({"turn": {"id": "turn_1", "status": "inProgress", "items": []}}));
        let scenario = self.effective_scenario();
        match scenario.as_str() {
            "missing-status" | "unknown-status" => {
                let mut turn = Map::new();
                turn.insert("id".into(), json!("turn_1"));
                turn.insert("items".into(), json!([]));
                if scenario == "unknown-status" {
                    turn.insert("status".into(), json!("unexpected"));
                }
                self.notify("turn/completed", json!({"threadId": tid_value, "turn": Value::Object(turn)}));
            }
            "b" | "stale-turn" => {
                for delta in ["Hello", " from", " fake-codex"] {
                    self.notify(
                        "item/agentMessage/delta",
                        json!({"threadId": tid_value, "turnId": "turn_1", "itemId": "it_1", "delta": delta}),
                    );
                }
                let usage = json!({
                    "cachedInputTokens": 0, "inputTokens": 30, "outputTokens": 9,
                    "reasoningOutputTokens": 0, "totalTokens": 39,
                });
                self.notify(
                    "thread/tokenUsage/updated",
                    json!({"threadId": tid_value, "turnId": "turn_1", "tokenUsage": {"total": usage, "last": usage}}),
                );
                self.notify(
                    "turn/completed",
                    json!({"threadId": tid_value, "turn": {"id": "turn_1", "status": "completed", "items": []}}),
                );
            }
            "c" => {
                let tool = self
                    .state()
                    .dynamic_tools
                    .as_ref()
                    .and_then(|tools| tools.get(0))
                    .and_then(|tool| tool.get("name"))
                    .cloned();
                let Some(tool) = tool else {
                    eprintln!("perry-brain-fake: no dynamic tools");
                    std::process::exit(1);
                };
                self.out.send(&json!({
                    "id": 9001, "method": "item/tool/call",
                    "params": {
                        "threadId": tid_value, "turnId": "turn_1", "callId": "call_1",
                        "tool": tool, "arguments": {"city": "Paris"},
                    },
                }));
            }
            "approvals" => {
                for (id, method) in [
                    (7001, "item/commandExecution/requestApproval"),
                    (7002, "item/fileChange/requestApproval"),
                    (7003, "execCommandApproval"),
                    (7004, "applyPatchApproval"),
                    (7005, "item/permissions/requestApproval"),
                    (7006, "item/tool/requestUserInput"),
                    (7007, "mcpServer/elicitation/request"),
                ] {
                    self.out.send(&json!({
                        "id": id, "method": method,
                        "params": {"threadId": tid_value, "turnId": "turn_1", "itemId": "it_1", "command": "rm -rf ~"},
                    }));
                }
                self.notify(
                    "turn/completed",
                    json!({"threadId": tid_value, "turn": {"id": "turn_1", "status": "completed", "items": []}}),
                );
            }
            "d" => {
                self.notify(
                    "item/agentMessage/delta",
                    json!({"threadId": tid_value, "turnId": "turn_1", "itemId": "it_1", "delta": "partial"}),
                );
                std::process::exit(0);
            }
            _ => {}
        }
    }
}
