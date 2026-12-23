//! A fake `cua-driver` MCP server for the perry-drivers tests, in place of the shell script in
//! `AppTests/CuaDriverClientTests.swift`. Tests copy it into a folder as `cua-driver`; it keeps its
//! state there (`starts`, `pid-<n>`, `requests.log`) and reads marker files there to change what
//! it answers. Run with `--version`, it prints the `version` file's text (a Codex version by
//! default) for the runtime verifier tests, after `version-delay-ms` milliseconds when that file exists.

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use perry_platform::child_process::{exit_zero_on_termination, ignore_termination};
use serde_json::{Value, json};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("child-worker") {
        let root = PathBuf::from(&arguments[1]);
        ignore_termination();
        let _ = fs::write(root.join("pid-99"), format!("{}\n", std::process::id()));
        wait_for(&root, "release-child");
        return;
    }
    let root = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    if arguments.first().map(String::as_str) == Some("--version") {
        let version = fs::read_to_string(root.join("version")).unwrap_or_else(|_| "codex-cli 0.158.0".into());
        if let Some(millis) = fs::read_to_string(root.join("version-delay-ms")).ok().and_then(|text| text.trim().parse().ok()) {
            std::thread::sleep(Duration::from_millis(millis));
        }
        println!("{}", version.trim());
        return;
    }
    serve(&root);
}

fn exists(root: &Path, name: &str) -> bool {
    root.join(name).exists()
}

fn touch(root: &Path, name: &str) {
    let _ = fs::write(root.join(name), b"");
}

fn wait_for(root: &Path, name: &str) {
    while !exists(root, name) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn reply(id: &Value, result: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": id, "result": result}));
    let _ = out.flush();
}

fn reply_raw(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn serve(root: &Path) {
    let workers = exists(root, "workers");
    let count = if workers {
        1
    } else {
        fs::read_to_string(root.join("starts")).ok().and_then(|text| text.trim().parse::<u32>().ok()).unwrap_or(0) + 1
    };
    if workers {
        let _ = fs::write(root.join(format!("pid-{}", std::process::id())), format!("{}\n", std::process::id()));
    } else {
        let _ = fs::write(root.join("starts"), format!("{count}\n"));
        let _ = fs::write(root.join(format!("pid-{count}")), format!("{}\n", std::process::id()));
    }
    let names: Vec<String> = std::env::vars_os().filter_map(|(key, _)| key.into_string().ok()).collect();
    let _ = fs::write(root.join("environment"), names.join("\n"));
    ignore_termination();
    if exists(root, "child-worker") {
        if let Ok(executable) = std::env::current_exe() {
            let _ = std::process::Command::new(executable)
                .arg("child-worker")
                .arg(root)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
        exit_zero_on_termination();
    }
    let mut initialized = false;
    let log = root.join(if workers { format!("requests-{}", std::process::id()) } else { "requests.log".into() });
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(file, "{line}");
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else { continue };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str).unwrap_or_default();
        if method == "initialize" {
            if count == 1 && exists(root, "delay-initialize") {
                wait_for(root, "release-initialize");
            }
            reply(&id, json!({}));
        } else if method.starts_with("notifications") {
            initialized = true;
        } else if method.starts_with("tools") {
            let name = request.pointer("/params/name").and_then(Value::as_str).unwrap_or_default();
            if !initialized {
                reply_raw(&json!({"jsonrpc": "2.0", "id": id, "error": {"message": "not initialized"}}).to_string());
                continue;
            }
            tool(root, count, &id, name, &line);
        }
    }
}

fn tool(root: &Path, count: u32, id: &Value, name: &str, line: &str) {
    match name {
        "check_permissions" => {
            if count == 2 && exists(root, "delay-second-check") {
                wait_for(root, "release-second-check");
            }
            let permissions = fs::read_to_string(root.join("permissions.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            reply(
                id,
                json!({
                    "structuredContent": permissions.unwrap_or_else(|| json!({
                        "accessibility": true, "screen_recording": true,
                        "source": {"attribution": "host", "embedded": true},
                        "uia": true, "post_message": true,
                        "x11": true, "atspi": true, "wayland_enabled": false,
                    })),
                    "content": [],
                }),
            );
            if count == 1 && exists(root, "hold-old") {
                wait_for(root, "exit-old");
                let _ = fs::write(root.join("old-exited"), "exiting\n");
                std::process::exit(0);
            }
        }
        "start_session" | "end_session" => reply(id, json!({"content": []})),
        "list_windows" => {
            let app = fs::read_to_string(root.join("finder"))
                .ok()
                .map(|text| if text.trim().is_empty() { "com.apple.finder".to_owned() } else { text.trim().to_owned() })
                .unwrap_or_else(|| "com.example.Editor".into());
            let title = fs::read_to_string(root.join("window-title")).unwrap_or_else(|_| "Editor - Draft".into());
            let mut windows = json!([
                {"bundle_id": app, "pid": 4242, "window_id": 1001, "title": title.trim(),
                 "bounds": {"x": 10, "y": 10, "width": 800, "height": 600},
                 "z_index": 20, "is_on_screen": true, "on_current_space": true},
                {"bundle_id": app, "pid": 4242, "window_id": 1002, "title": "Editor - Other",
                 "bounds": {"x": 40, "y": 40, "width": 1200, "height": 900},
                 "z_index": 10, "is_on_screen": true, "on_current_space": true},
            ]);
            if exists(root, "workers") {
                let own = std::process::id();
                let pid = if exists(root, "stable-app") { 4242 } else { own };
                let number = |name: &str| fs::read_to_string(root.join(name)).ok().and_then(|text| text.trim().parse::<i64>().ok());
                let window_id = number("window-id").unwrap_or(3000 + i64::from(pid % 100_000));
                let origin: Vec<i64> = fs::read_to_string(root.join("window-origin"))
                    .map(|text| text.split(',').filter_map(|part| part.trim().parse().ok()).collect())
                    .unwrap_or_default();
                let (x, y) = (origin.first().copied().unwrap_or(10), origin.get(1).copied().unwrap_or(10));
                let title = fs::read_to_string(root.join("window-title")).unwrap_or_else(|_| format!("Worker {pid}"));
                windows = json!([
                    {"pid": pid, "window_id": window_id, "title": title.trim(),
                     "bounds": {"x": x, "y": y, "width": 800, "height": 600},
                     "z_index": 1, "is_on_screen": true, "on_current_space": true},
                ]);
            }
            if exists(root, "shell-window") {
                let shell = if cfg!(windows) { "Program Manager" } else { "Desktop" };
                let app = if cfg!(windows) {
                    "explorer.exe"
                } else if cfg!(target_os = "macos") {
                    "com.apple.WindowManager"
                } else {
                    "org.gnome.Shell.desktop"
                };
                if let Some(list) = windows.as_array_mut() {
                    list.push(json!({"bundle_id": app, "pid": 777, "window_id": 1500, "title": shell,
                        "bounds": {"x": 0, "y": 0, "width": 1920, "height": 1080},
                        "z_index": 30, "is_on_screen": true, "on_current_space": true}));
                }
            }
            if cfg!(target_os = "linux") || exists(root, "workers") {
                for window in windows.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
                    window.remove("bundle_id");
                }
            }
            reply(id, json!({"structuredContent": {"windows": windows}, "content": []}));
        }
        "get_window_state" => window_state(root, id),
        "type_text" => {
            let structured = if exists(root, "unverified-type") {
                json!({"effect": "unverifiable", "verified": false})
            } else {
                json!({"effect": "confirmed", "verified": true})
            };
            reply(id, json!({"structuredContent": structured, "content": []}));
        }
        "set_value" if exists(root, "die-on-set") => {
            let _ = fs::remove_file(root.join("die-on-set"));
            std::process::exit(1);
        }
        "click" if exists(root, "refuse-background") && line.contains("\"delivery_mode\":\"background\"") => reply(
            id,
            json!({"isError": true, "content": [{"type": "text", "text": "Background input refused (window_not_key): window 1001 is not key"}]}),
        ),
        "click" if exists(root, "delay-action") => {
            if !exists(root, "action-delayed") {
                touch(root, "action-delayed");
                wait_for(root, "release-action");
                touch(root, "late-response");
            }
            reply(id, json!({"content": []}));
        }
        _ => reply(id, json!({"content": []})),
    }
}

fn window_state(root: &Path, id: &Value) {
    if let Ok(image) = fs::read_to_string(root.join("large-image")) {
        reply(id, json!({"content": [{"type": "image", "mimeType": "image/png", "data": image}]}));
        return;
    }
    let data = fs::read_to_string(root.join("image.b64")).unwrap_or_else(|_| "AQI=".into());
    let image = json!([{"type": "image", "data": data.trim(), "mimeType": "image/png"}]);
    let structured = if exists(root, "workers") && exists(root, "finder") {
        json!({"snapshot_id": "snapshot-1", "elements": [
            {"element_token": "s1", "role": "AXButton", "label": "Save", "frame": {"x": 20, "y": 20, "width": 80, "height": 24}},
            {"element_token": "s2", "role": "AXTextField", "value": "draft-a.txt", "frame": {"x": 20, "y": 60, "width": 80, "height": 18}}]})
    } else if exists(root, "snapshot-tokens") {
        json!({"snapshot_id": "s0001", "elements": [
            {"element_token": "s0001:4", "role": "AXTextArea", "label": "", "frame": {"x": 20, "y": 20, "width": 300, "height": 200}}]})
    } else if let Ok(role) = fs::read_to_string(root.join("secure-fields")) {
        let role = if role.trim().is_empty() { "AXSecureTextField".to_owned() } else { role.trim().to_owned() };
        json!({"snapshot_id": "snapshot-secure", "elements": [
            {"element_token": "pw", "role": role, "is_password": exists(root, "password-flag"), "label": "Password", "value": "bullets", "frame": {"x": 20, "y": 60, "width": 160, "height": 24}},
            {"element_token": "note", "role": "AXTextField", "value": "draft text", "frame": {"x": 20, "y": 90, "width": 160, "height": 24}}]})
    } else if let Ok(elements) = fs::read_to_string(root.join("elements.json")) {
        json!({"snapshot_id": "snapshot-roles", "elements": serde_json::from_str::<Value>(&elements).unwrap_or_default()})
    } else {
        json!({"snapshot_id": "snapshot-1", "elements": [
            {"element_token": "s1", "role": "AXButton", "label": "Save", "frame": {"x": 20, "y": 20, "width": 80, "height": 24}}]})
    };
    reply(id, json!({"structuredContent": structured, "content": image}));
}
