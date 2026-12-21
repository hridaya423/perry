#![windows_subsystem = "windows"]

mod hook;
mod native;

use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::Foundation::{BOOL, FILETIME, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS, HDC, HMONITOR,
    MONITORINFOEXW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_EXSTYLE};

pub static APP: OnceLock<AppHandle> = OnceLock::new();
pub static START: OnceLock<Instant> = OnceLock::new();
static FRAMES: Mutex<Option<HashMap<String, Vec<f64>>>> = Mutex::new(None);
static PAINT_MS: Mutex<Option<f64>> = Mutex::new(None);
static NATIVE: Mutex<Vec<native::Handle>> = Mutex::new(Vec::new());

pub fn log(line: &str) {
    let dir = std::env::var("PERRY_SPIKE_LOG").unwrap_or_else(|_| "D:\\perry-port-shell-spike\\logs".into());
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{dir}\\spike.log")) {
        let ms = START.get().map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
        let _ = writeln!(f, "{ms:.1} {line}");
    }
}

pub fn record_frames(label: &str, deltas: &[f64]) {
    let mut g = FRAMES.lock().unwrap();
    g.get_or_insert_with(HashMap::new).entry(label.to_string()).or_default().extend_from_slice(deltas);
}

#[derive(Serialize, Clone, Debug)]
pub struct Mon {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dpi: u32,
    pub hz: u32,
    pub primary: bool,
}

pub fn monitors() -> Vec<Mon> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let out = &mut *(data.0 as *mut Vec<Mon>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(h, &mut mi as *mut _ as *mut _).as_bool() {
            let r = mi.monitorInfo.rcMonitor;
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
            let _ = EnumDisplaySettingsW(windows::core::PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm);
            let name = String::from_utf16_lossy(&mi.szDevice).trim_end_matches('\0').to_string();
            out.push(Mon {
                name,
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
                dpi: dx,
                hz: dm.dmDisplayFrequency,
                primary: mi.monitorInfo.dwFlags & 1 == 1,
            });
        }
        BOOL(1)
    }
    let mut v: Vec<Mon> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn since_process_start_ms() -> f64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        let now = windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime();
        let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 10_000.0;
        f(now) - f(c)
    }
}

#[tauri::command]
fn painted() {
    let ms = since_process_start_ms();
    *PAINT_MS.lock().unwrap() = Some(ms);
    log(&format!("first_paint_ms={ms:.1}"));
}

#[tauri::command]
fn whoami(window: tauri::WebviewWindow) -> serde_json::Value {
    let mons = monitors();
    let label = window.label().to_string();
    let idx: usize = label.rsplit('-').next().and_then(|s| s.parse().ok()).unwrap_or(0);
    serde_json::json!({ "label": label, "index": idx, "scale": window.scale_factor().unwrap_or(1.0), "hz": mons.get(idx).map(|m| m.hz).unwrap_or(60) })
}

#[tauri::command]
fn frame_batch(label: String, deltas: Vec<f64>) {
    record_frames(&label, &deltas);
}

#[tauri::command]
fn fit_notch(window: tauri::WebviewWindow, dpr: f64) {
    let mons = monitors();
    let pm = mons.iter().find(|m| m.primary).cloned().unwrap_or_else(|| mons[0].clone());
    let (w, h) = ((876.0 * dpr).round() as i32, (568.0 * dpr).round() as i32);
    let _ = window.set_position(PhysicalPosition::new(pm.x + (pm.w - w) / 2, pm.y));
    let _ = window.set_size(PhysicalSize::new(w as u32, h as u32));
    log(&format!("fit_notch dpr={dpr} scale_factor={:?} size={w}x{h}", window.scale_factor()));
}

#[tauri::command]
fn set_shape(window: tauri::WebviewWindow, shape: [f64; 4], zone: [f64; 4], dpr: f64) {
    let s = dpr;
    let p = window.inner_position().unwrap_or(PhysicalPosition::new(0, 0));
    let conv = |r: [f64; 4]| {
        [p.x + (r[0] * s).round() as i32, p.y + (r[1] * s).round() as i32, (r[2] * s).round() as i32, (r[3] * s).round() as i32]
    };
    hook::set_rects(conv(shape), conv(zone));
}

#[tauri::command]
fn log_js(line: String) {
    log(&format!("js {line}"));
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i]
}

fn frame_stats() -> serde_json::Value {
    let mons = monitors();
    let g = FRAMES.lock().unwrap();
    let mut out = serde_json::Map::new();
    if let Some(map) = g.as_ref() {
        for (label, d) in map {
            let idx: usize = label.rsplit('-').next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let hz = mons.get(idx).map(|m| m.hz).unwrap_or(60).max(1) as f64;
            let period = 1000.0 / hz;
            let mut s = d.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let total: f64 = d.iter().sum();
            let late = d.iter().filter(|&&x| x > period * 1.5).count();
            let missed: f64 = d.iter().map(|&x| ((x / period).round() - 1.0).max(0.0)).sum();
            out.insert(
                label.clone(),
                serde_json::json!({
                    "frames": d.len(), "seconds": total / 1000.0, "fps": d.len() as f64 / (total / 1000.0),
                    "hz": hz, "p50_ms": percentile(&s, 0.5), "p95_ms": percentile(&s, 0.95),
                    "p99_ms": percentile(&s, 0.99), "max_ms": s.last().copied().unwrap_or(0.0),
                    "late_frames_gt_1_5x": late, "missed_vblanks_est": missed
                }),
            );
        }
    }
    serde_json::Value::Object(out)
}

fn ex_style(app: &AppHandle, label: &str) -> String {
    app.get_webview_window(label)
        .and_then(|w| w.hwnd().ok())
        .map(|h| unsafe { format!("{:#x}", GetWindowLongPtrW(HWND(h.0 as _), GWL_EXSTYLE)) })
        .unwrap_or_default()
}

fn browser_args() -> Option<String> {
    std::env::var("PERRY_WV2_ARGS").ok()
}

fn low_memory(w: &tauri::WebviewWindow) {
    if std::env::var("PERRY_WV2_LOW").is_err() {
        return;
    }
    let _ = w.with_webview(|pw| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW};
        use windows_core::Interface;
        let r = pw
            .controller()
            .CoreWebView2()
            .and_then(|c| c.cast::<ICoreWebView2_19>())
            .and_then(|c| c.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW));
        log(&format!("memory target low {r:?}"));
    });
}

fn overlay_a(app: &AppHandle, on: bool) -> String {
    let mons = monitors();
    if !on {
        for i in 0..8 {
            if let Some(w) = app.get_webview_window(&format!("ova-{i}")) {
                let _ = w.destroy();
            }
        }
        return "a off".into();
    }
    for (i, m) in mons.iter().enumerate() {
        let label = format!("ova-{i}");
        if app.get_webview_window(&label).is_some() {
            continue;
        }
        let mut b = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("overlay.html".into()));
        if let Some(a) = browser_args() {
            b = b.additional_browser_args(&a);
        }
        let w = b
            .title("Perry overlay")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .shadow(false)
            .resizable(false)
            .focused(false)
            .focusable(false)
            .visible(false)
            .build();
        match w {
            Ok(w) => {
                let _ = w.set_position(PhysicalPosition::new(m.x, m.y));
                let _ = w.set_size(PhysicalSize::new(m.w as u32, m.h as u32));
                let _ = w.set_ignore_cursor_events(true);
                let _ = w.show();
            }
            Err(e) => log(&format!("overlay a build error {e}")),
        }
    }
    format!("a on {} monitors exstyle={}", mons.len(), ex_style(app, "ova-0"))
}

fn overlay_b(on: bool) -> String {
    let mut g = NATIVE.lock().unwrap();
    for h in g.drain(..) {
        h.stop();
    }
    if on {
        let mons = monitors();
        for (i, m) in mons.iter().enumerate() {
            g.push(native::start(m.clone(), i));
        }
        return format!("b on {} monitors", mons.len());
    }
    "b off".into()
}

fn handle(app: &AppHandle, cmd: &str) -> String {
    let parts: Vec<&str> = cmd.split_whitespace().collect();
    match parts.as_slice() {
        ["notch", what] => {
            let _ = app.emit_to("notch", "cmd", what.to_string());
            format!("notch {what}")
        }
        ["a", v] => overlay_a(app, *v == "on"),
        ["b", v] => overlay_b(*v == "on"),
        ["talk", state] => {
            let _ = app.emit_to("notch", "talk", state.to_string());
            format!("talk {state}")
        }
        ["target", x, y, w, h] => {
            let r = [x, y, w, h].map(|v| v.parse::<f32>().unwrap_or(0.0));
            *native::PINNED.lock().unwrap() = Some(r);
            let _ = app.emit("target", r);
            format!("target {r:?}")
        }
        ["stats"] => frame_stats().to_string(),
        ["stats", "reset"] => {
            *FRAMES.lock().unwrap() = None;
            "reset".into()
        }
        ["monitors"] => serde_json::to_string(&monitors()).unwrap(),
        ["state"] => serde_json::json!({
            "first_paint_ms": *PAINT_MS.lock().unwrap(),
            "notch_exstyle": ex_style(app, "notch"),
            "hook": hook::summary(),
        })
        .to_string(),
        ["quit"] => {
            overlay_b(false);
            let a = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                a.exit(0);
            });
            "bye".into()
        }
        _ => format!("unknown: {cmd}"),
    }
}

fn control_server(app: AppHandle) {
    std::thread::spawn(move || {
        let l = match TcpListener::bind("127.0.0.1:47811") {
            Ok(l) => l,
            Err(e) => {
                log(&format!("control bind failed {e}"));
                return;
            }
        };
        for s in l.incoming().flatten() {
            let mut line = String::new();
            let mut r = BufReader::new(&s);
            if r.read_line(&mut line).is_ok() {
                let out = handle(&app, line.trim());
                log(&format!("ctl {} -> {}", line.trim(), out.chars().take(200).collect::<String>()));
                let mut w = &s;
                let _ = writeln!(w, "{out}");
            }
        }
    });
}

fn main() {
    START.get_or_init(Instant::now);
    log(&format!("start since_process_ms={:.1}", since_process_start_ms()));
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![painted, fit_notch, whoami, frame_batch, set_shape, log_js])
        .setup(|app| {
            let handle = app.handle().clone();
            let _ = APP.set(handle.clone());
            let mons = monitors();
            let pm = mons.iter().find(|m| m.primary).cloned().unwrap_or_else(|| mons[0].clone());
            let scale = pm.dpi as f64 / 96.0;
            let (w, h) = (876.0, 568.0);
            let x = pm.x as f64 + (pm.w as f64 - w * scale) / 2.0;
            let mut b = WebviewWindowBuilder::new(app, "notch", WebviewUrl::App("notch.html".into()));
            if let Some(a) = browser_args() {
                b = b.additional_browser_args(&a);
            }
            let win = b
                .title("Perry")
                .decorations(false)
                .transparent(true)
                .always_on_top(true)
                .skip_taskbar(true)
                .shadow(false)
                .resizable(false)
                .focused(false)
                .focusable(false)
                .visible(false)
                .build()?;
            win.set_position(PhysicalPosition::new(x.round() as i32, pm.y))?;
            win.set_size(PhysicalSize::new((w * scale).round() as u32, (h * scale).round() as u32))?;
            win.set_ignore_cursor_events(true)?;
            win.show()?;
            low_memory(&win);
            log(&format!("notch window built since_process_ms={:.1} monitors={:?}", since_process_start_ms(), mons));
            hook::start(handle.clone());
            control_server(handle);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("build")
        .run(|_, e| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = e {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
