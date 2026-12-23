//! Live tests of displays, workspace, capture, UI Automation, insertion and
//! clipboard on the logged-in Windows desktop, against Notepad and a small
//! WinForms password box. `live/desktop-windows.sh` runs them as a scheduled
//! task in the person's session. They open windows and send keys, so they run
//! only in a time window the owner opens. They type only into documents they
//! create and close every app unsaved.
#![cfg(windows)]

mod desktop_support;

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use desktop_support::protected_check;
use perry_platform::accessibility::{Accessibility, AppChange, FocusedElement, SystemAccessibility};
use perry_platform::clipboard::{Clipboard, SystemClipboard};
use perry_platform::displays::{Displays, SystemDisplays};
use perry_platform::geometry::Point;
use perry_platform::service::ServiceError;
use perry_platform::text_insertion::{
    InsertionMethod, PROTECTED_APP, SECURE_FIELD, SystemTextInsertion, TextInsertion,
};
use perry_platform::window_capture::{SystemWindowCapture, WindowCapture};
use perry_platform::workspace::{SystemWorkspace, Window, Workspace};

struct Notepad {
    launcher: Child,
    file: PathBuf,
    stem: String,
    _dir: tempfile::TempDir,
}

impl Notepad {
    fn open(seed: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let stem = format!("perry-live-{}", uuid::Uuid::new_v4().simple());
        let file = dir.path().join(format!("{stem}.txt"));
        std::fs::write(&file, seed).unwrap();
        let launcher =
            Command::new("notepad.exe").arg(&file).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        Self { launcher, file, stem, _dir: dir }
    }

    fn window(&self, workspace: &SystemWorkspace) -> Window {
        wait_for("Notepad's window", 20, || {
            workspace.windows().into_iter().find(|window| window.title.contains(&self.stem))
        })
    }

    fn contents(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap()
    }
}

impl Drop for Notepad {
    fn drop(&mut self) {
        let _ = Command::new("taskkill.exe")
            .args(["/F", "/FI", &format!("WINDOWTITLE eq {}*", self.stem)])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = self.launcher.kill();
        let _ = self.launcher.wait();
    }
}

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for<T>(what: &str, seconds: u64, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn focused_in(accessibility: &SystemAccessibility, process_id: u32) -> FocusedElement {
    wait_for("keyboard focus in the app", 20, || {
        accessibility.focused_element().ok().flatten().filter(|element| element.app.process_id == process_id)
    })
}

fn front(workspace: &SystemWorkspace, notepad: &Notepad) -> Window {
    let window = notepad.window(workspace);
    workspace.activate(&window.app).unwrap();
    window
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_displays_report_monitors_in_points() {
    let displays = SystemDisplays::start().unwrap();
    let list = displays.list();
    assert!(!list.is_empty());
    assert_eq!((list[0].frame.x, list[0].frame.y), (0.0, 0.0), "the primary monitor is at the origin");
    for display in &list {
        assert!(display.scale >= 1.0, "{display:?}");
        assert!(
            display.visible_frame.width <= display.frame.width && display.visible_frame.height <= display.frame.height
        );
        let center = Point::new(display.frame.mid_x(), display.frame.mid_y());
        assert_eq!(displays.screen_at(center).map(|found| found.id), Some(display.id.clone()));
    }
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_workspace_finds_notepad_and_brings_it_forward() {
    let workspace = SystemWorkspace::new();
    let notepad = Notepad::open("seed\r\n");
    let window = front(&workspace, &notepad);
    assert!(window.app.id.eq_ignore_ascii_case("notepad.exe"), "{:?}", window.app);
    assert!(!window.app.name.is_empty());
    assert_eq!(workspace.frontmost().map(|app| app.process_id), Some(window.app.process_id));
    assert_eq!(workspace.windows()[0].id, window.id, "frontmost window is first");
    let center = Point::new(window.frame.mid_x(), window.frame.mid_y());
    assert_eq!(workspace.window_at(center).map(|found| found.id), Some(window.id));
    assert!(workspace.running_apps().iter().any(|app| app.process_id == window.app.process_id));
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_ui_automation_reads_notepad() {
    let workspace = SystemWorkspace::new();
    let accessibility = SystemAccessibility::start(protected_check(&[])).unwrap();
    let notepad = Notepad::open("seed line");
    let window = front(&workspace, &notepad);
    let element = focused_in(&accessibility, window.app.process_id);
    assert!(matches!(element.role.as_str(), "document" | "edit"), "{}", element.role);
    assert!(element.is_editable);
    assert!(!element.is_secure);
    let frame = element.frame.expect("a frame");
    assert!(window.frame.contains(Point::new(frame.mid_x(), frame.mid_y())), "{frame:?} inside {:?}", window.frame);
    assert!(accessibility.focused_value().unwrap().unwrap_or_default().contains("seed line"));
    assert_eq!(accessibility.focused_document_path().unwrap(), None);
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_ui_automation_reads_the_elements_around_a_point() {
    let workspace = SystemWorkspace::new();
    let accessibility = SystemAccessibility::start(protected_check(&[])).unwrap();
    let notepad = Notepad::open("around a point");
    let window = front(&workspace, &notepad);
    let element = focused_in(&accessibility, window.app.process_id);
    let frame = element.frame.expect("a frame");
    let point = Point::new(frame.mid_x(), frame.mid_y());
    let nearby = accessibility.elements_at(&element.app, point).unwrap();
    assert!(nearby[0].frame.contains(point), "{nearby:?}");
    assert!(nearby.iter().any(|found| matches!(found.role.as_str(), "document" | "edit")), "{nearby:?}");
    assert!(nearby.len() <= 2 + 30 + 10, "{}", nearby.len());
    assert!(nearby.iter().all(|found| !found.is_secure));
    let protected = SystemAccessibility::start(protected_check(&["notepad.exe"])).unwrap();
    assert!(matches!(protected.elements_at(&element.app, point), Err(ServiceError::Denied(_))));
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_paste_insertion_types_and_puts_the_clipboard_back() {
    let workspace = SystemWorkspace::new();
    let accessibility = SystemAccessibility::start(protected_check(&[])).unwrap();
    let insertion = SystemTextInsertion::start(protected_check(&[])).unwrap();
    let clipboard = SystemClipboard::new();
    let notepad = Notepad::open("seed ");
    let window = front(&workspace, &notepad);
    let element = focused_in(&accessibility, window.app.process_id);
    let before = format!("perry-before-{}", uuid::Uuid::new_v4().simple());
    assert!(clipboard.set_text(&before));
    let method = insertion.insert("Perry live words", Some(&element.app)).unwrap();
    assert_eq!(method, InsertionMethod::Paste, "a non-empty document takes a paste");
    assert_eq!(clipboard.get_text().as_deref(), Some(before.as_str()));
    let value = wait_for("the pasted text", 5, || {
        accessibility.focused_value().ok().flatten().filter(|value| value.contains("Perry live words"))
    });
    assert!(value.contains("seed"));
    assert_eq!(notepad.contents(), "seed ", "nothing is saved");
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_protected_app_is_refused_everywhere() {
    let workspace = SystemWorkspace::new();
    let notepad = Notepad::open("private");
    let window = front(&workspace, &notepad);
    let protected = SystemAccessibility::start(protected_check(&["notepad.exe"])).unwrap();
    assert!(matches!(protected.focused_element(), Err(ServiceError::Denied(_))));
    assert!(matches!(protected.focused_value(), Err(ServiceError::Denied(_))));
    assert!(matches!(protected.app_menu(&window.app), Err(ServiceError::Denied(_))));
    let insertion = SystemTextInsertion::start(protected_check(&["notepad.exe"])).unwrap();
    assert_eq!(insertion.insert("leak", Some(&window.app)), Err(ServiceError::Denied(PROTECTED_APP.into())));
    let capture = SystemWindowCapture::new(protected_check(&["notepad.exe"]));
    assert!(matches!(futures::executor::block_on(capture.capture(window.id)), Err(ServiceError::Denied(_))));
    let readable = SystemAccessibility::start(protected_check(&[])).unwrap();
    assert_eq!(readable.focused_value().unwrap().as_deref(), Some("private"), "nothing was typed");
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_password_box_is_never_read_or_typed_into() {
    let accessibility = SystemAccessibility::start(protected_check(&[])).unwrap();
    let insertion = SystemTextInsertion::start(protected_check(&[])).unwrap();
    let script = "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; \
        $f.Text = 'Perry live password'; $t = New-Object Windows.Forms.TextBox; $t.UseSystemPasswordChar = $true; \
        $f.Controls.Add($t); $f.Add_Shown({ $f.Activate(); $t.Focus() }); [Windows.Forms.Application]::Run($f)";
    let child = Kill(Command::new("powershell.exe").args(["-NoProfile", "-Command", script]).spawn().unwrap());
    let element = focused_in(&accessibility, child.0.id());
    assert!(element.is_secure, "{element:?}");
    assert!(matches!(accessibility.focused_value(), Err(ServiceError::Denied(_))));
    assert!(matches!(accessibility.set_focused_value("hunter2"), Err(ServiceError::Denied(_))));
    assert_eq!(insertion.insert("hunter2", Some(&element.app)), Err(ServiceError::Denied(SECURE_FIELD.into())));
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_capture_returns_notepad_pixels() {
    let workspace = SystemWorkspace::new();
    let notepad = Notepad::open("capture me");
    let window = front(&workspace, &notepad);
    let displays = SystemDisplays::start().unwrap();
    let scale =
        displays.screen_at(Point::new(window.frame.mid_x(), window.frame.mid_y())).map_or(1.0, |display| display.scale);
    let capture = SystemWindowCapture::new(protected_check(&[]));
    assert!(capture.can_capture());
    let image = futures::executor::block_on(capture.capture(window.id)).unwrap();
    assert!(
        (f64::from(image.width) - window.frame.width * scale).abs() <= 2.0,
        "{} vs {:?} at {scale}",
        image.width,
        window.frame
    );
    let pixels = image.rgba.as_chunks::<4>().0;
    assert!(pixels.iter().any(|pixel| pixel != &pixels[0]));
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_clipboard_round_trips_counts_changes_and_restores() {
    let clipboard = SystemClipboard::new();
    let before = clipboard.change_count();
    assert!(clipboard.set_text("first café ✓"));
    assert!(clipboard.change_count() > before);
    assert_eq!(clipboard.get_text().as_deref(), Some("first café ✓"));
    let snapshot = clipboard.snapshot().unwrap();
    assert!(!format!("{snapshot:?}").contains("first"));
    clipboard.set_private_text("transient").unwrap();
    assert_eq!(clipboard.get_text().as_deref(), Some("transient"));
    clipboard.restore(&snapshot).unwrap();
    assert_eq!(clipboard.get_text().as_deref(), Some("first café ✓"));
}

#[test]
#[ignore = "live: needs the logged-in Windows desktop"]
fn live_windows_app_change_events_report_launch_and_activation() {
    let workspace = SystemWorkspace::new();
    let accessibility = SystemAccessibility::start(protected_check(&[])).unwrap();
    let mut events = accessibility.app_change_events();
    std::thread::sleep(Duration::from_millis(500));
    let notepad = Notepad::open("");
    let window = front(&workspace, &notepad);
    let mut launched = false;
    let mut activated = false;
    wait_for("launch and activation events", 20, || {
        while let Ok(event) = events.try_recv() {
            match event {
                AppChange::Launched(app) if app.process_id == window.app.process_id => launched = true,
                AppChange::Activated(app) if app.process_id == window.app.process_id => activated = true,
                _ => {}
            }
        }
        (launched && activated).then_some(())
    });
}
