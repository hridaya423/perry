//! Live tests of displays, workspace, capture, accessibility, insertion and
//! clipboard on X11, against mousepad and zenity. `live/desktop-x11.sh` runs
//! them under Xvfb with openbox and the AT-SPI bus inside `dbus-run-session`,
//! so nothing reaches a real screen. They type only into documents they
//! create and close every app unsaved.
#![cfg(target_os = "linux")]

mod desktop_support;

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use desktop_support::protected_check;
use perry_platform::accessibility::{Accessibility, AppChange, SystemAccessibility};
use perry_platform::clipboard::{Clipboard, SystemClipboard};
use perry_platform::displays::{DisplayEvent, Displays, SystemDisplays};
use perry_platform::geometry::Point;
use perry_platform::service::ServiceError;
use perry_platform::text_insertion::{
    InsertionMethod, PROTECTED_APP, SECURE_FIELD, SystemTextInsertion, TARGET_MOVED, TextInsertion,
};
use perry_platform::window_capture::{OWN_WINDOW, SystemWindowCapture, WindowCapture};
use perry_platform::workspace::{AppRef, SystemWorkspace, Window, Workspace};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const MOUSEPAD_ID: &str = "org.xfce.mousepad.desktop";

struct App {
    child: Child,
    file: PathBuf,
    _dir: tempfile::TempDir,
}

impl App {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn contents(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn launch(program: &str, arguments: &[&str], seed: &str) -> App {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("perry-live-{}.txt", uuid::Uuid::new_v4().simple()));
    std::fs::write(&file, seed).unwrap();
    let mut command = Command::new(program);
    for argument in arguments {
        command.arg(argument.replace("{file}", file.to_str().unwrap()));
    }
    let child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    App { child, file, _dir: dir }
}

fn mousepad(seed: &str) -> App {
    launch("mousepad", &["{file}"], seed)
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

fn window_of(workspace: &SystemWorkspace, pid: u32) -> Window {
    wait_for("the app's window", 20, || workspace.windows().into_iter().find(|window| window.app.process_id == pid))
}

fn focused_in(accessibility: &SystemAccessibility, pid: u32) -> perry_platform::accessibility::FocusedElement {
    wait_for("keyboard focus in the app", 20, || {
        accessibility.focused_element().ok().flatten().filter(|element| element.app.process_id == pid)
    })
}

fn accessibility() -> SystemAccessibility {
    SystemAccessibility::connect(protected_check(&[])).expect("AT-SPI bus")
}

#[test]
#[ignore = "live: needs an X11 display with a window manager"]
fn live_x11_displays_report_the_screen_in_points_at_the_xft_scale() {
    let displays = SystemDisplays::start().unwrap();
    let mut events = displays.events();
    let list = displays.list();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!((list[0].frame.width, list[0].frame.height, list[0].scale), (1920.0, 1080.0, 1.0));
    assert!(list[0].visible_frame.height <= list[0].frame.height);
    let (connection, screen) = RustConnection::connect(None).unwrap();
    let root = connection.setup().roots[screen].root;
    connection
        .change_property8(PropMode::REPLACE, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, b"Xft.dpi:\t192\n")
        .unwrap();
    connection.flush().unwrap();
    let event = wait_for("a display change", 5, || events.try_recv().ok());
    assert_eq!(event, DisplayEvent::Changed);
    let scaled = displays.list();
    let inside = displays.screen_at(Point::new(959.0, 539.0)).map(|display| display.id);
    let outside = displays.screen_at(Point::new(960.0, 10.0));
    connection.delete_property(root, AtomEnum::RESOURCE_MANAGER.into()).unwrap();
    connection.flush().unwrap();
    assert_eq!((scaled[0].frame.width, scaled[0].frame.height, scaled[0].scale), (960.0, 540.0, 2.0));
    assert_eq!(inside, Some(scaled[0].id.clone()));
    assert_eq!(outside, None);
}

#[test]
#[ignore = "live: needs an X11 display with a window manager"]
fn live_x11_workspace_finds_mousepad_and_brings_it_forward() {
    let workspace = SystemWorkspace::connect().unwrap();
    let editor = mousepad("seed\n");
    let viewer = launch("zenity", &["--text-info", "--filename={file}", "--title=Perry live viewer"], "viewer\n");
    let editor_window = window_of(&workspace, editor.pid());
    let viewer_window = window_of(&workspace, viewer.pid());
    assert_eq!(editor_window.app.id, MOUSEPAD_ID);
    assert_eq!(editor_window.app.name, "Mousepad");
    assert!(editor_window.title.contains("perry-live-"), "{}", editor_window.title);
    assert!(editor_window.frame.width > 100.0 && editor_window.frame.height > 100.0);
    assert!(workspace.running_apps().iter().any(|app| app.process_id == editor.pid()));

    workspace.activate(&editor_window.app).unwrap();
    assert_eq!(workspace.frontmost().map(|app| app.process_id), Some(editor.pid()));
    let front = workspace.windows();
    assert_eq!(front[0].app.process_id, editor.pid(), "frontmost window is first");
    let center = Point::new(editor_window.frame.mid_x(), editor_window.frame.mid_y());
    assert_eq!(workspace.window_at(center).map(|window| window.app.process_id), Some(editor.pid()));

    workspace.activate(&viewer_window.app).unwrap();
    assert_eq!(workspace.frontmost().map(|app| app.process_id), Some(viewer.pid()));
    assert_eq!(workspace.current_process_id(), std::process::id());
    let gone = AppRef { id: "nothing".into(), name: "Nothing".into(), process_id: 1 };
    assert!(workspace.activate(&gone).is_err());
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_accessibility_reads_the_focused_document() {
    let accessibility = accessibility();
    let editor = mousepad("seed line\n");
    let workspace = SystemWorkspace::connect().unwrap();
    let window = window_of(&workspace, editor.pid());
    let element = focused_in(&accessibility, editor.pid());
    assert_eq!(element.app.id, MOUSEPAD_ID);
    assert!(element.is_editable, "{element:?}");
    assert!(!element.is_secure);
    assert!(matches!(element.role.as_str(), "text" | "document text" | "paragraph"), "{}", element.role);
    let frame = element.frame.expect("a frame");
    assert!(window.frame.contains(Point::new(frame.mid_x(), frame.mid_y())), "{frame:?} inside {:?}", window.frame);
    assert_eq!(accessibility.focused_value().unwrap().as_deref(), Some("seed line\n"));
    let menu = accessibility.app_menu(&element.app).unwrap();
    let titles: Vec<&str> = menu.iter().map(|item| item.title.as_str()).collect();
    assert!(titles.contains(&"File") && titles.contains(&"Edit"), "{titles:?}");
    assert!(menu.iter().all(|item| item.children.is_empty()), "no menu is open");
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_accessibility_reads_the_elements_around_a_point() {
    let accessibility = accessibility();
    let editor = mousepad("around a point\n");
    let element = focused_in(&accessibility, editor.pid());
    let frame = element.frame.expect("a frame");
    let point = Point::new(frame.mid_x(), frame.mid_y());
    let nearby = accessibility.elements_at(&element.app, point).unwrap();
    assert!(!nearby.is_empty());
    assert!(nearby[0].frame.contains(point), "{nearby:?}");
    assert!(nearby.iter().any(|found| matches!(found.role.as_str(), "text" | "document text" | "paragraph")), "{nearby:?}");
    assert!(nearby.len() <= 2 + 30 + 10, "{}", nearby.len());
    assert!(nearby.iter().all(|found| !found.is_secure));
    let elsewhere = AppRef { process_id: element.app.process_id + 100_000, ..element.app.clone() };
    assert!(matches!(accessibility.elements_at(&elsewhere, point), Err(ServiceError::NotAvailable(_))));
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_text_insertion_types_at_the_caret_and_moves_it() {
    let insertion = SystemTextInsertion::connect(protected_check(&[])).unwrap();
    let accessibility = accessibility();
    let editor = mousepad("");
    let element = focused_in(&accessibility, editor.pid());
    assert_eq!(insertion.insert("Perry one", Some(&element.app)).unwrap(), InsertionMethod::Accessibility);
    assert_eq!(insertion.insert(", Perry two", Some(&element.app)).unwrap(), InsertionMethod::Accessibility);
    assert_eq!(accessibility.focused_value().unwrap().as_deref(), Some("Perry one, Perry two"));
    assert_eq!(editor.contents(), "", "nothing is saved");
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_text_insertion_refuses_a_target_that_is_not_in_front() {
    let insertion = SystemTextInsertion::connect(protected_check(&[])).unwrap();
    let accessibility = accessibility();
    let editor = mousepad("unchanged");
    let element = focused_in(&accessibility, editor.pid());
    let elsewhere = AppRef { process_id: element.app.process_id + 100_000, ..element.app.clone() };
    assert_eq!(insertion.insert("stray", Some(&elsewhere)), Err(ServiceError::Failed(TARGET_MOVED.into())));
    assert_eq!(accessibility.focused_value().unwrap().as_deref(), Some("unchanged"));
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_password_field_is_never_read_or_typed_into() {
    let insertion = SystemTextInsertion::connect(protected_check(&[])).unwrap();
    let accessibility = accessibility();
    let dialog = launch("zenity", &["--password", "--title=Perry live password"], "");
    let element = focused_in(&accessibility, dialog.pid());
    assert!(element.is_secure, "{element:?}");
    assert!(matches!(accessibility.focused_value(), Err(ServiceError::Denied(_))));
    assert!(matches!(accessibility.set_focused_value("hunter2"), Err(ServiceError::Denied(_))));
    assert_eq!(insertion.insert("hunter2", Some(&element.app)), Err(ServiceError::Denied(SECURE_FIELD.into())));
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_protected_app_is_refused_everywhere() {
    let readable = accessibility();
    let editor = mousepad("private\n");
    let element = focused_in(&readable, editor.pid());
    let workspace = SystemWorkspace::connect().unwrap();
    let window = window_of(&workspace, editor.pid());

    let protected = SystemAccessibility::connect(protected_check(&[MOUSEPAD_ID])).unwrap();
    assert!(matches!(protected.focused_element(), Err(ServiceError::Denied(_))));
    assert!(matches!(protected.focused_value(), Err(ServiceError::Denied(_))));
    assert!(matches!(protected.focused_document_path(), Err(ServiceError::Denied(_))));
    assert!(matches!(protected.app_menu(&element.app), Err(ServiceError::Denied(_))));
    let middle = Point::new(window.frame.mid_x(), window.frame.mid_y());
    assert!(matches!(protected.elements_at(&element.app, middle), Err(ServiceError::Denied(_))));
    let insertion = SystemTextInsertion::connect(protected_check(&[MOUSEPAD_ID])).unwrap();
    assert_eq!(insertion.insert("leak", Some(&element.app)), Err(ServiceError::Denied(PROTECTED_APP.into())));
    let capture = SystemWindowCapture::new(protected_check(&[MOUSEPAD_ID]));
    assert!(matches!(futures::executor::block_on(capture.capture(window.id)), Err(ServiceError::Denied(_))));
    assert_eq!(readable.focused_value().unwrap().as_deref(), Some("private\n"), "nothing was typed");
}

#[test]
#[ignore = "live: needs an X11 display with a window manager"]
fn live_x11_capture_returns_the_window_pixels() {
    let workspace = SystemWorkspace::connect().unwrap();
    let editor = mousepad("capture me\n");
    let window = window_of(&workspace, editor.pid());
    std::thread::sleep(Duration::from_millis(500));
    let capture = SystemWindowCapture::new(protected_check(&[]));
    assert!(capture.can_capture());
    let image = futures::executor::block_on(capture.capture(window.id)).unwrap();
    assert_eq!((f64::from(image.width), f64::from(image.height)), (window.frame.width, window.frame.height));
    assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
    let pixels = image.rgba.as_chunks::<4>().0;
    let first = &pixels[0];
    assert!(pixels.iter().any(|pixel| pixel != first), "the image is not one flat colour");
    assert!(pixels.iter().all(|pixel| pixel[3] == 255));
    assert!(matches!(futures::executor::block_on(capture.capture(0x7fff_ffff)), Err(ServiceError::Failed(_))));
}

/// A managed window this test draws itself, claiming `process_id` and `WM_CLASS`.
fn fake_window(connection: &RustConnection, root: u32, process_id: u32, class: &[u8]) -> u32 {
    let window = connection.generate_id().unwrap();
    connection
        .create_window(
            0,
            window,
            root,
            50,
            50,
            300,
            200,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().background_pixel(0x00ff_8800),
        )
        .unwrap();
    connection.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, class).unwrap();
    connection
        .change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Perry live fake")
        .unwrap();
    let pid_atom = connection.intern_atom(false, b"_NET_WM_PID").unwrap().reply().unwrap().atom;
    connection.change_property32(PropMode::REPLACE, window, pid_atom, AtomEnum::CARDINAL, &[process_id]).unwrap();
    connection.map_window(window).unwrap();
    connection.flush().unwrap();
    window
}

#[test]
#[ignore = "live: needs an X11 display with a window manager"]
fn live_x11_capture_refuses_protected_apps_and_perrys_own_windows() {
    let (connection, screen) = RustConnection::connect(None).unwrap();
    let root = connection.setup().roots[screen].root;
    let workspace = SystemWorkspace::connect().unwrap();
    let capture = SystemWindowCapture::new(protected_check(&[]));
    let keyring = fake_window(&connection, root, 1, b"seahorse\0Seahorse\0");
    wait_for("the keyring window", 10, || {
        workspace.windows().into_iter().find(|window| window.id == u64::from(keyring))
    });
    assert_eq!(
        futures::executor::block_on(capture.capture(u64::from(keyring))),
        Err(ServiceError::Denied("this window belongs to a protected app".into()))
    );
    let own = fake_window(&connection, root, std::process::id(), b"perry\0Perry\0");
    wait_for("Perry's window", 10, || workspace.windows().into_iter().find(|window| window.id == u64::from(own)));
    assert_eq!(
        futures::executor::block_on(capture.capture(u64::from(own))),
        Err(ServiceError::Denied(OWN_WINDOW.into()))
    );
    let plain = fake_window(&connection, root, 1, b"plain\0Plain\0");
    wait_for("the plain window", 10, || workspace.windows().into_iter().find(|window| window.id == u64::from(plain)));
    let image = futures::executor::block_on(capture.capture(u64::from(plain))).unwrap();
    assert!(
        image.rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[..3] == [0xff, 0x88, 0x00]),
        "the fake window's colour is in the capture"
    );
}

#[test]
#[ignore = "live: needs an X11 display"]
fn live_x11_clipboard_round_trips_counts_changes_and_restores() {
    let clipboard = SystemClipboard::connect().unwrap();
    let other = SystemClipboard::connect().unwrap();
    assert!(clipboard.set_text("first café ✓"));
    assert_eq!(other.get_text().as_deref(), Some("first café ✓"));
    let before = clipboard.change_count();
    assert!(other.set_text("second"));
    wait_for("the owner change", 5, || (clipboard.change_count() > before).then_some(()));
    assert_eq!(clipboard.get_text().as_deref(), Some("second"));
    let snapshot = clipboard.snapshot().unwrap();
    assert!(snapshot.items.iter().any(|(target, bytes)| target == "UTF8_STRING" && bytes == b"second"));
    assert!(!format!("{snapshot:?}").contains("second"), "the snapshot never shows its contents");
    assert!(clipboard.set_text("transient"));
    clipboard.restore(&snapshot).unwrap();
    assert_eq!(other.get_text().as_deref(), Some("second"));
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_paste_insertion_puts_the_clipboard_back() {
    let insertion = SystemTextInsertion::connect(protected_check(&[])).unwrap();
    let accessibility = accessibility();
    let clipboard = SystemClipboard::connect().unwrap();
    let viewer = launch("zenity", &["--text-info", "--filename={file}", "--title=Perry live viewer"], "read only\n");
    let element = wait_for("focus in the viewer", 20, || {
        accessibility
            .focused_element()
            .ok()
            .flatten()
            .filter(|element| element.app.process_id == viewer.pid() && element.role == "text")
    });
    assert!(!element.is_editable);
    let before = format!("perry-before-{}", uuid::Uuid::new_v4().simple());
    assert!(clipboard.set_text(&before));
    assert_eq!(insertion.insert("dictated words", Some(&element.app)).unwrap(), InsertionMethod::Paste);
    assert_eq!(clipboard.get_text().as_deref(), Some(before.as_str()));
    assert_eq!(viewer.contents(), "read only\n");
}

#[test]
#[ignore = "live: needs an X11 display, a window manager and the AT-SPI bus"]
fn live_x11_app_change_events_report_launch_and_activation() {
    let accessibility = accessibility();
    let mut events = accessibility.app_change_events();
    std::thread::sleep(Duration::from_millis(500));
    let editor = mousepad("");
    let mut launched = false;
    let mut activated = false;
    wait_for("launch and activation events", 20, || {
        while let Ok(event) = events.try_recv() {
            match event {
                AppChange::Launched(app) if app.process_id == editor.pid() => launched = true,
                AppChange::Activated(app) if app.process_id == editor.pid() => activated = true,
                _ => {}
            }
        }
        (launched && activated).then_some(())
    });
    let pid = editor.pid();
    drop(editor);
    wait_for("the exit event", 20, || {
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppChange::Terminated(ref app) if app.process_id == pid))
            .then_some(())
    });
}
