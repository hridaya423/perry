use crate::{log, START};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetCursorPos, GetMessageW, SetWindowsHookExW, TranslateMessage, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_MOUSEMOVE,
    WM_SYSKEYDOWN,
};

enum Ev {
    Key { vk: u32, down: bool, injected: bool, at_ms: f64 },
    Shape(bool),
    Zone(bool),
}

struct Rects {
    shape: [i32; 4],
    zone: [i32; 4],
}

static TX: OnceLock<Mutex<Sender<Ev>>> = OnceLock::new();
static RECTS: Mutex<Rects> = Mutex::new(Rects { shape: [0; 4], zone: [0; 4] });
static IN_SHAPE: AtomicBool = AtomicBool::new(false);
static IN_ZONE: AtomicBool = AtomicBool::new(false);
static KEY_EVENTS: AtomicU64 = AtomicU64::new(0);
static MOUSE_EVENTS: AtomicU64 = AtomicU64::new(0);
static TALKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn now_ms() -> f64 {
    START.get().map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0)
}

fn send(e: Ev) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap().send(e);
    }
}

fn inside(r: &[i32; 4], x: i32, y: i32) -> bool {
    x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]
}

fn test_point(x: i32, y: i32) {
    let (s, z) = {
        let r = RECTS.lock().unwrap();
        (inside(&r.shape, x, y), inside(&r.zone, x, y))
    };
    if IN_SHAPE.swap(s, Ordering::SeqCst) != s {
        send(Ev::Shape(s));
    }
    if IN_ZONE.swap(z, Ordering::SeqCst) != z {
        send(Ev::Zone(z));
    }
}

pub fn set_rects(shape: [i32; 4], zone: [i32; 4]) {
    *RECTS.lock().unwrap() = Rects { shape, zone };
    let mut p = POINT::default();
    if unsafe { GetCursorPos(&mut p) }.is_ok() {
        test_point(p.x, p.y);
    }
}

pub fn summary() -> serde_json::Value {
    serde_json::json!({
        "key_events": KEY_EVENTS.load(Ordering::SeqCst),
        "mouse_moves": MOUSE_EVENTS.load(Ordering::SeqCst),
        "talk": *TALKS.lock().unwrap(),
        "rects": { "shape": RECTS.lock().unwrap().shape, "zone": RECTS.lock().unwrap().zone },
    })
}

unsafe extern "system" fn kb_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let m = w.0 as u32;
        KEY_EVENTS.fetch_add(1, Ordering::Relaxed);
        send(Ev::Key {
            vk: k.vkCode,
            down: m == WM_KEYDOWN || m == WM_SYSKEYDOWN,
            injected: k.flags.0 & LLKHF_INJECTED.0 != 0,
            at_ms: now_ms(),
        });
    }
    CallNextHookEx(HHOOK::default(), code, w, l)
}

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && w.0 as u32 == WM_MOUSEMOVE {
        MOUSE_EVENTS.fetch_add(1, Ordering::Relaxed);
        let m = &*(l.0 as *const MSLLHOOKSTRUCT);
        test_point(m.pt.x, m.pt.y);
    }
    CallNextHookEx(HHOOK::default(), code, w, l)
}

fn is_ctrl(vk: u32) -> bool {
    matches!(vk, 0x11 | 0xA2 | 0xA3)
}
fn is_alt(vk: u32) -> bool {
    matches!(vk, 0x12 | 0xA4 | 0xA5)
}
fn is_shift(vk: u32) -> bool {
    matches!(vk, 0x10 | 0xA0 | 0xA1)
}

fn talk(app: &AppHandle, state: &str, injected: bool, at_ms: f64) {
    let lag = now_ms() - at_ms;
    let line = format!("{state} t={at_ms:.1}ms injected={injected} hook_to_worker_ms={lag:.3}");
    log(&format!("talk {line}"));
    TALKS.lock().unwrap().push(line);
    let _ = app.emit_to("notch", "talk", state.to_string());
}

pub fn start(app: AppHandle) {
    let (tx, rx) = channel::<Ev>();
    let _ = TX.set(Mutex::new(tx));
    std::thread::spawn(move || unsafe {
        let k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), HINSTANCE::default(), 0);
        let m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), HINSTANCE::default(), 0);
        log(&format!("hooks installed keyboard={} mouse={}", k.is_ok(), m.is_ok()));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    std::thread::spawn(move || {
        let mut held: HashSet<u32> = HashSet::new();
        let mut active = false;
        let mut blocked = false;
        for e in rx {
            match e {
                Ev::Shape(inside) => {
                    if let Some(w) = app.get_webview_window("notch") {
                        let _ = w.set_ignore_cursor_events(!inside);
                    }
                    log(&format!("notch hit {inside}"));
                }
                Ev::Zone(inside) => {
                    let _ = app.emit_to("notch", "hover", inside);
                }
                Ev::Key { vk, down, injected, at_ms } => {
                    let fresh = down && !held.contains(&vk);
                    if down {
                        held.insert(vk);
                    } else {
                        held.remove(&vk);
                    }
                    let ctrl = held.iter().any(|&v| is_ctrl(v));
                    let alt = held.iter().any(|&v| is_alt(v));
                    let other = held.iter().any(|&v| !is_ctrl(v) && !is_alt(v));
                    if fresh && vk == 0x20 && ctrl && held.iter().any(|&v| is_shift(v)) {
                        log("hotkey ctrl+shift+space");
                        let _ = app.emit_to("notch", "cmd", "toggle-work".to_string());
                    }
                    if blocked && !ctrl && !alt {
                        blocked = false;
                    }
                    if !active && !blocked && ctrl && alt && !other {
                        active = true;
                        talk(&app, "down", injected, at_ms);
                    } else if active && other {
                        active = false;
                        blocked = true;
                        talk(&app, "cancel", injected, at_ms);
                    } else if active && (!ctrl || !alt) {
                        active = false;
                        talk(&app, "up", injected, at_ms);
                    }
                }
            }
        }
    });
}
