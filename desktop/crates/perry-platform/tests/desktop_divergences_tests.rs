//! Deliberate differences between P2's displays, workspace, capture,
//! accessibility, text insertion and clipboard and the Mac app.

/// The Swift `path:line`, then what differs on Windows and Linux.
pub const DIVERGENCES: [(&str, &str); 17] = [
    (
        "App/PerryCursorState+Guide.swift:18",
        "macOS gives every screen in points with a bottom-left origin. Windows and X11 give physical pixels, so DesktopLayout derives points: the primary at its origin over its scale, neighbours keeping their shared edge, rectangles converted through the monitor they overlap most. X11's scale is Xft.dpi/96 (else GDK_SCALE); Wayland's is the output's mode width over its logical width.",
    ),
    (
        "App/Notch/NotchGeometry.swift:30",
        "Wayland has no work-area protocol, so a Wayland display's visible_frame equals its frame. Windows uses the monitor work area, X11 _NET_WORKAREA clipped to each monitor.",
    ),
    (
        "App/EnvironmentProbe.swift:223",
        "NSWorkspace lists every regular app. Windows lists processes that own a listable top-level window (visible, not cloaked, not a tool window or shell class), so a tray-only app is not running_apps. UWP apps resolve through ApplicationFrameHost to their own process.",
    ),
    (
        "App/GuideSessionCoordinator.swift:587",
        "Windows brings an app forward with AttachThreadInput and SetForegroundWindow, which the foreground lock can refuse; X11 sends _NET_ACTIVE_WINDOW and waits up to 800 ms. Wayland lets no client activate another, so activate is NotAvailable there.",
    ),
    (
        "App/Talk/LocalTalkObserver.swift:239",
        "Windows captures with Windows.Graphics.Capture (borderless where the system allows) and X11 with XComposite. On Wayland, XWayland windows are matched by PID and title and captured with XComposite; native Wayland windows return NotAvailable because Wayland ScreenCast frames arrive over PipeWire (which needs the unapproved `pipewire` crate) and Wayland does not expose window geometry for safe cropping. Perry's own windows and protected apps are refused before any pixels are read.",
    ),
    (
        "App/MenuBarReader.swift:8",
        "Win32 menus enter the UI Automation tree only while open, so app_menu returns the bar's items and the children of an open menu only, matching MenuBarReader's one level for closed menus. Linux reads the AT-SPI menu bar of the active frame.",
    ),
    (
        "App/Tools/DocumentTools.swift:78",
        "UI Automation has no document-path attribute, so Windows focused_document_path is always None. Linux walks up from the focus to the first AT-SPI Document with a file:// URL.",
    ),
    (
        "App/AXAppChangeMonitor.swift:28",
        "AX observers report per-app changes. Windows reports launch, activation and quit from a foreground WinEvent hook plus a 2 s window diff; Linux from X11 PropertyNotify on the root, or a 1 s AT-SPI poll on Wayland.",
    ),
    (
        "App/CuaDriverClient.swift:259",
        "macOS types the text through cua-driver's type_text and requires a confirmed effect. Windows sets a UI Automation value only on an empty field and checks it took; otherwise it pastes through the clipboard, or types Unicode keystrokes when the clipboard cannot be saved. Linux inserts at the AT-SPI caret and checks the character count, else pastes with XTest on X11. Wayland allows only the EditableText path. On Windows, input to a higher-integrity (elevated) window is refused with ELEVATED_TARGET, never dropped silently.",
    ),
    (
        "App/CuaWindowState.swift:122",
        "macOS never returns an AXSecureTextField's value to the agent. Windows refuses a UI Automation IsPassword element and Linux the AT-SPI 'password text' role, for reads, value writes and insertion. When UI Automation cannot answer whether the field is a password field, Windows insertion fails closed.",
    ),
    (
        "App/Voice/DictationInsertion.swift:64",
        "The Mac app types into the app that was frontmost when dictation began. Insertion refuses with TARGET_MOVED when keyboard focus is now in another process, and with PROTECTED_APP for a protected app.",
    ),
    (
        "App/Voice/DictationInsertion.swift:144",
        "A paste saves every restorable clipboard format first and puts them back only while the clipboard still holds Perry's text, so a copy the person made meanwhile survives. On Windows the transient text is excluded from clipboard history and cloud sync. A snapshot's Debug output shows formats and a byte count, never contents.",
    ),
    (
        "App/Voice/DictationInsertion.swift:146",
        "On Wayland the clipboard is the X11 CLIPBOARD selection through Xwayland; no Wayland data-control protocol is used, so a compositor without Xwayland has no clipboard.",
    ),
    (
        "App/Shortcuts/KeyEventSource.swift:71",
        "The Mac's listen-only event tap becomes WH_KEYBOARD_LL and WH_MOUSE_LL on one thread on Windows, and XInput 2.2 raw events on the X11 root. Key codes are macOS codes by physical position; modifier bits carry the NSEvent device bits of each side. Windows drops the left Ctrl that AltGr sends, so AltGr is right Option alone, and masks the Alt or Win release that ends a chord of Ctrl, Alt and Win with no key (VK 0xE8) so the menu bar and Start stay shut, and also masks a lone Alt held past 0.25 s (a hold, not a tap); a lone Alt tap and Shift+Alt are left alone. While the shortcut recorder captures keys, Windows swallows keys other than modifiers and X11 grabs the keyboard. A Windows hook the system removed (input seen with no hook call for 2 s) ends every stream, as the Mac's tapDisabled does. Wayland gives no app global keys or pointer, so subscribing is NotAvailable.",
    ),
    (
        "App/HotkeyController.swift:107",
        "Carbon RegisterEventHotKey becomes RegisterHotKey with MOD_NOREPEAT on Windows, where the release is found by polling the key every 30 ms while held; XGrabKey on X11 under every Caps Lock and Num Lock state, with autorepeat filtered; and the GlobalShortcuts portal on Wayland, where registrations are bound together after 300 ms, register answers before the person chooses, the chord is only the preferred trigger, and the portal shows the registration ID as the description.",
    ),
    (
        "App/Talk/LocalTalkObserver.swift:122",
        "The Mac checks no protected app in its observer. Windows elements_at checks the top-level window under the point and the hit element's own process, and app_menu checks the window it reads, on the UI Automation thread just before reading; menus open elsewhere are read only when that window is in front. A window or element whose owner cannot be identified (its process image unreadable) is refused.",
    ),
    (
        "App/Voice/DictationInsertion.swift:181",
        "On Windows every UI Automation read or write checks the element it acts on, in the same job on the same thread: its process and its top-level window against the protected apps. A job whose caller stopped waiting (3 s) is dropped unrun, and an insertion whose value write timed out fails instead of falling back to a paste, so text is never typed twice or late. On Wayland window_at is None and elements_at NotAvailable, since windows have no desktop position there.",
    ),
];

#[test]
fn every_divergence_cites_a_swift_line_that_exists() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    assert!(repo.join("App").is_dir(), "the Swift tree must sit beside desktop/ (test-on-pc.sh ships it)");
    for (citation, text) in DIVERGENCES {
        let (file, line) = citation.rsplit_once(':').unwrap();
        let source = std::fs::read_to_string(repo.join(file)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        assert!(source.lines().count() >= line.parse().unwrap(), "{citation} does not exist");
        assert!(!text.is_empty());
    }
}
