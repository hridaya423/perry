pub mod check;
pub mod gesture;
pub mod hotkey;
pub mod modifier_hold;
pub mod recorder;
pub mod role;
pub mod spatial_input;
pub mod spatial_selection;

/// Where the shortcuts and settings port deliberately differs from the Mac app.
pub const DIVERGENCES: [(&str, &str); 25] = [
    (
        "App/AppController.swift:271",
        "When the saved wake shortcut is held by another program at launch, the Shortcuts row also says it is taken by another app until a new one is registered, through cancelled recordings and refused choices, and the Windows and Linux status names another app as the cause. The Mac only set the session status.",
    ),
    (
        "App/HotkeyController.swift:147",
        "On Windows and Linux, sentences that are also spoken or shown outside the interface name PC keys (Ctrl, Alt, Shift, Win or Super): the needs-a-modifier error, the cancelled circle-select status (App/SpatialSelectionController.swift:74), the wake shortcut statuses and the dictation release hint (`Gesture::plain_keys`). The Mac names its glyphs.",
    ),
    (
        "App/Settings/VoiceKeyCapture.swift:55",
        "While waiting for one provider's key, the clipboard watch takes only text with that provider's key shape. Swift took any of the three providers' shapes and sent it to whichever matched.",
    ),
    (
        "App/Shortcuts/Gesture.swift:80",
        "The Mac defaults (hold fn to dictate) stay the stored-format defaults. Each system has one default constant (`gesture::{MAC,WINDOWS,X11,WAYLAND}_DEFAULTS`); `role::adapt_saved_gestures` stores the system's default for a role whose saved gesture the system cannot detect, in the Mac's format.",
    ),
    (
        "App/Shortcuts/ShortcutRole.swift:40",
        "Presets keep the Mac's list, less the gestures the system cannot detect (fn on a PC keyboard; every modifier gesture on Wayland), led by the system's default.",
    ),
    (
        "App/Shortcuts/ShortcutRole.swift:88",
        "On Wayland every recorder takes only chords with a key, the talk recorder included, because the GlobalShortcuts portal binds nothing else.",
    ),
    (
        "App/Shortcuts/ShortcutRecorder.swift:20",
        "Reserved shortcuts, known apps, the refused app-shortcut modifiers and the system's owner name come from a table per system (`recorder::{MAC,WINDOWS,LINUX}_RULES`). On Windows and Linux the app shortcuts are on Ctrl and Ctrl+Shift, and the system's own come from `SystemHotkeys`.",
    ),
    (
        "App/Shortcuts/ShortcutRecorder.swift:199",
        "Pick another starts listening again. On the Mac it only set the recording state while the key monitor stayed removed, so the next keys went nowhere.",
    ),
    (
        "App/Shortcuts/ShortcutRecorder.swift:270",
        "While a row records, keys come from `InputMonitor::capture_keys`, which takes them from every app, not only from the settings window; capture ends whenever recording ends, the row is cancelled or the page goes away.",
    ),
    (
        "App/Talk/ModifierHoldMonitor.swift:30",
        "A key-up whose modifiers no longer hold the talk set ends a running hold, so a release the hook reports as key-up rather than as a modifier change still ends it.",
    ),
    (
        "App/Talk/ModifierHoldMonitor.swift:85",
        "The disabled event tap becomes the end of the key stream: a running hold is cancelled and the stream is subscribed again (every 2 s while refused).",
    ),
    (
        "App/Talk/ModifierHoldMonitor.swift:162",
        "No performance mark names the key typed during a hold; typed keys are never logged.",
    ),
    (
        "App/Talk/ModifierHoldMonitor.swift:112",
        "The commit timer has no holding/committed guard: every path that ends a hold aborts the timer, and an aborted Tokio task never resumes, unlike a Swift Task whose cancelled sleep is swallowed by try?.",
    ),
    (
        "App/Talk/ModifierHoldMonitor.swift:51",
        "On Wayland the talk role is a portal chord: its press and release drive the same hold; a second press while held ends the hold, for portals that never report the release.",
    ),
    (
        "App/HotkeyController.swift:117",
        "Registration goes through `GlobalHotkeys`. Its errors carry Carbon codes: a shortcut another app holds is -9878 (eventHotKeyExistsErr), anything else -9879.",
    ),
    (
        "App/SpatialInputMonitor.swift:104",
        "Points and the selection use the platform's top-left screen coordinates, which are also accessibility coordinates, so there is no flip and no separate `axRect`.",
    ),
    (
        "App/SpatialInputMonitor.swift:123",
        "The window context is the frontmost app from `Workspace`: its app ID and display name.",
    ),
    (
        "App/SpatialSelectionController.swift:57",
        "Cancelling a selection stops its description: nothing is said for an area the person cancelled. A new selection cancels the previous one's description.",
    ),
    (
        "App/Settings/VoiceKeyCapture.swift:67",
        "The clipboard is emptied by writing empty text; the `Clipboard` trait has no clear.",
    ),
    (
        "App/Brain/LocalBrainView.swift:115",
        "Gigabyte figures take the locale's decimal separator from a table of decimal-comma languages; no grouping separator.",
    ),
    (
        "App/Settings/SettingsPage.swift:350",
        "The settings actions `AppController` carries on the Mac are `settings::SettingsActions`; the notch status refresh and relayout are one callback.",
    ),
    (
        "App/FailureNotice.swift:10",
        "The settings link's title is `SettingsPage::recovery_title`, for package E15's failure notice to use.",
    ),
    (
        "App/Shortcuts/KeyEventSource.swift:74",
        "On X11 and Windows the dictation chord is also grabbed (`hotkey::DICTATE_CHORD_ID`; `RegisterHotKey` on Windows), so the app in front never receives its key. Swift's tap only listens, which costs nothing with the Mac's Hold fn default, but the Linux default Alt+Super+Space typed a space into the field Perry then dictated into, and into password fields, and on Windows Alt+Win+Space opened the window's system menu, which took the focus the text was meant for.",
    ),
    (
        "App/VoiceController.swift:121",
        "Push-to-talk gets the dictation gesture again after `adapt_saved_gestures` adapts the saved one to this system. Swift had one system and no adaptation; the voice controller read the gesture before the adaptation ran, so Linux and Windows listened for the Mac's fn key.",
    ),
    (
        "App/Shortcuts/Gesture.swift:81",
        "The Open Perry default on Windows is Alt+Win+O (`gesture::WINDOWS_DEFAULTS`), and a missing stored wake gesture falls back to this system's default. Swift's `defaultWake` is Option+Command+P; on the test PC Alt+Win+P was taken by another app, so Perry opened Settings > Shortcuts with a warning right after onboarding (owner decision, 2026-12-05). The Mac and Linux keep Option/Alt+Command/Super+P, and KDE keeps Alt+Super+Space.",
    ),
];
