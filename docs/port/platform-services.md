# Perry on Windows and Linux: platform services

Research date: 2026-11-10. Perry revision: `bf4e7ce` plus the uncommitted working tree.

## How to read this

- `path:line` points into this repository.
- "Checked" means I read the release, source or doc at the URL on 2026-11-10, or ran it on `win-pc`.
- "Unverified" means it comes from documentation I know but did not re-read or run this session. Treat it as a lead, not a fact.
- Linux means GNOME and KDE, each on X11 and Wayland. "wlroots" means Sway, Hyprland, niri and similar.
- Probe machine: `win-pc`, Windows 11 build 26300.9711, AMD64 (`cmd /c ver`, checked).

## Summary

| Service | Mac today | Windows | Linux X11 | Linux Wayland |
|---|---|---|---|---|
| Screen driver | agent-desktop 1.0.2 + cua-driver 0.38.0 | Both ship builds. Parity is close | Both ship builds. Parity is close | Reads work. Pointer input fails on GNOME and KDE |
| Window capture | ScreenCaptureKit | Windows.Graphics.Capture. Parity | XComposite. Parity | Portal only. No per-window capture without a dialog |
| Notch and overlay | NSPanel, click-through | Layered top-most windows. Parity | Override-redirect ARGB windows. Parity | layer-shell on KDE and wlroots. GNOME has none |
| Hold-to-talk chord | CGEventTap | WH_KEYBOARD_LL. Parity | XInput2 raw events. Parity | GlobalShortcuts portal. No bare-modifier hold |
| ⌥⌘ circle gesture | Global mouse monitor | WH_MOUSE_LL. Parity | XInput2. Parity | Not possible |
| STT and TTS | SpeechAnalyzer, AVSpeech, Kokoro on ANE | Whisper or Parakeet on ONNX, SAPI or Kokoro ONNX | Same as Windows, no system TTS of note | Same |
| Secrets | Keychain | Credential Manager | Secret Service, KWallet | Same |
| Updates | Sparkle 2.9.4 | Velopack | Velopack AppImage, plus deb and rpm | Same |
| Calendar | EventKit | No local equivalent. Use Google and Microsoft Graph | Evolution Data Server on GNOME only | Same |

---

## 1. Screen driver

### What Perry uses on macOS

Perry ships two drivers. Both are pinned to Apple Silicon builds.

- agent-desktop 1.0.2, `aarch64-apple-darwin` (`scripts/agent-desktop.lock:1-6`). Apache-2.0 (checked, `gh api repos/vercel-labs/agent-desktop`).
- cua-driver-rs 0.38.0, `darwin-arm64` (`scripts/cua-driver.lock:1-4`). MIT (checked, `gh api repos/trycua/cua`).

**agent-desktop CLI verbs Perry calls** (`App/AgentDesktopClient.swift`):

| Verb | Flags and fields | Line |
|---|---|---|
| `permissions` | reads `accessibility.state` | 101-102 |
| `snapshot` | `--window-id --include-bounds --max-depth 12 --timeout-ms 3000`, also `-i`, `--surface focused` | 196, 755, 952, 980 |
| `screenshot` | `--window-id` | 201 |
| `type` | ref, text payload after `--` | 276, 715 |
| `get` | `--property value` | 410 |
| `list-windows` | | 493 |
| `focus-window` | `--window-id` | 524 |
| `click`, `right-click`, `double-click` | ref, optional `--headed` | 679-690, 859 |
| `set-value`, `select` | ref, payload | 732, 734 |
| `scroll` | ref `--direction --amount` | 740 |
| `drag` | `--from-xy --to-xy --headed --duration` | 779-780 |
| `press` | `keys --window-id` | 803 |
| `mouse-click` | `--xy --button --count --headed` | 838 |
| `focus` | ref | 908, 994 |

Every call passes `--session` (`App/AgentDesktopClient.swift:32`). Perry reads the JSON envelope `ok`, `data`, `error.code`, `error.disposition.delivery`, `error.details.check`, `error.details.kind`, `error.details.post_state.value` (`App/AgentDesktopClient.swift:92-110`). Error codes Perry maps: `PERM_DENIED`, `STALE_REF`, `SNAPSHOT_NOT_FOUND`, `ELEMENT_NOT_FOUND`, `WINDOW_NOT_FOUND`, `APP_NOT_FOUND`, `AMBIGUOUS_TARGET`, `POLICY_DENIED`, `ACTION_NOT_SUPPORTED`, `PLATFORM_NOT_SUPPORTED`, `APP_UNRESPONSIVE`, `TIMEOUT`, `ACTION_FAILED` (`App/AgentDesktopClient.swift:123-137`). Snapshot node fields: `ref`, `role`, `name`, `value`, `description`, `states`, `frame`, `depth` (`App/AgentDesktopSnapshot.swift:8-15`). Window fields: `windowID`, `processID`, `title`, `x`, `y`, `width`, `height`, `isFocused`, `isVisible` (`App/AgentDesktopSnapshot.swift:209-217`).

**cua-driver MCP tools Perry allows** (`App/CuaCapabilityManifest.swift:6-11`): `check_permissions`, `start_session`, `end_session`, `list_windows`, `get_window_state`, `click`, `right_click`, `double_click`, `scroll`, `type_text`, `press_key`, `hotkey`, `drag`, `set_value`, `run_steps`.

- Launch: `cua-driver mcp --direct --embedded --host-bundle-id <id>` over stdio (`App/CuaDriverClient.swift:372`).
- `get_window_state` arguments: `pid`, `window_id`, `session`, `include_screenshot`, `query`, `max_elements 1000`, `timeout_ms 3000`, `tree_format "elements"` (`App/CuaDriverClient.swift:695-704`).
- Action arguments: `delivery_mode` background or foreground, retried in foreground when the driver says "Background input refused" (`App/CuaDriverClient.swift:438-442`, `685`).
- `type_text` with `delay_ms 10` (`App/CuaDriverClient.swift:262-265`). `drag` with `from_x/y`, `to_x/y`, `duration_ms`, `steps` (`App/CuaDriverClient.swift:784-790`). `set_value` with `element_token` (`App/CuaDriverClient.swift:763-766`).
- The capability manifest lists apps by macOS bundle ID scanned from `.app` folders (`App/CuaCapabilityManifest.swift:13-48`). This is Mac-specific and must be rewritten per OS.
- Finder is forced to foreground input (`App/CuaDriverClient.swift:111`).

Perry also calls AX directly outside the drivers: `AXUIElementCopyAttributeValue` for the focused field (`App/AgentDesktopClient.swift:416-418`) and AX notifications for app change (`App/AXAppChangeMonitor.swift:18-22`, `101`).

### Release builds (checked 2026-11-10)

**agent-desktop v1.2.0**, published 2026-11-05 (https://github.com/vercel-labs/agent-desktop/releases/tag/v1.2.0). Assets: `agent-desktop-v1.2.0-x86_64-pc-windows-msvc.tar.gz`, `-aarch64-pc-windows-msvc.tar.gz`, `-x86_64-unknown-linux-gnu.tar.gz`, `-aarch64-unknown-linux-gnu.tar.gz`, plus `agent-desktop-ffi-*` C libraries for all six targets. The pinned v1.0.2 also had all six.

Platform floors from the README at v1.2.0: Windows 10 1809+, x64 or ARM64, UI Automation. Linux Ubuntu 24.04+, X11 or Wayland, AT-SPI.

From `skills/agent-desktop-windows/SKILL.md` at v1.2.0 (checked):

- All the verbs Perry uses work. `type`, `right-click`, `double-click`, `focus`, `drag`, `mouse-click` need `--headed` on Windows. Perry already passes `--headed` for pointer verbs.
- Windows is semantic-first. Headless `type` is `POLICY_DENIED`; use `set-value` or `--headed`.
- Must run in the user's interactive session. Session 0, UAC secure desktop and a locked desktop fail.
- Elevated windows (UIPI) block input from a non-elevated driver.

From `skills/agent-desktop-linux/SKILL.md` and `references/display-servers-and-input.md` at v1.2.0 (checked):

| Perry verb | Linux X11 | GNOME Wayland |
|---|---|---|
| `snapshot`, `get`, `list-windows` | Works (AT-SPI) | Works |
| `click`/`set-value`/`select`/`type` by ref | Works, semantic | Works, semantic. Headed `type` uses Mutter RemoteDesktop |
| `scroll` (wheel) | X11 `--headed` only | `ACTION_NOT_SUPPORTED` |
| `double-click`, `drag`, `mouse-click` | X11 `--headed` (XTEST) | `ACTION_NOT_SUPPORTED`, cause `wayland_session` |
| `press` | XTEST | Mutter RemoteDesktop when the probe passes |
| `focus-window` | EWMH | Refused |
| `focus` | Works except GTK4 rejects `GrabFocus` | Same |
| `screenshot --window-id` | Works without permission | `PLATFORM_NOT_SUPPORTED`, permanently. Display only, after a portal dialog |

KDE Wayland is not described separately in agent-desktop's skill. GNOME is "the measured desktop". KDE is unverified.

**cua-driver-rs v0.46.1**, published 2026-11-10 (https://github.com/trycua/cua/releases/tag/cua-driver-rs-v0.46.1). Assets: `cua-driver-rs-0.46.1-windows-x86_64.zip`, `-windows-arm64.zip`, `-linux-x86_64.tar.gz`, `-linux-arm64.tar.gz`, each with a `-binary` variant and a sigstore bundle, plus `install.ps1` and `install.sh`. A `cua-hyprland-plugin` asset ships for Hyprland.

The driver releases fast: 0.38.0 (2026-10-20) to 0.46.1 (2026-11-10) is 30 releases in three weeks (`libs/cua-driver/rust/CHANGELOG.md` at that tag). Pinning stays necessary.

The empirical ledger `libs/cua-driver/docs/action-support.md` at v0.46.1 (checked):

- Windows/Win32: 122/122 rows, 99 delivered, 23 exact refusals.
- Background input on Windows is partial. Electron: background right-click, double-click and drag are `background_occluded`; type, keys and scroll are `background_unavailable`. Tauri does better. macOS delivers almost every background cell.
- Linux X11/Openbox: 116/116 rows, 75 delivered.
- Sway (wlroots): full catalogs pass.
- GNOME 46 Wayland: native GTK3 31/31 through a "WinRects" helper plus portal/libei.
- KDE Plasma 6: only session startup and AT-SPI discovery. The KWin helper is read-only and the driver refuses raw KWin input by design (`libs/cua-driver/kwin-target-helper/README.md`).

`run_steps` is defined in the shared core (`libs/cua-driver/rust/crates/cua-driver-core/src/batch_tools.rs:31`, no platform `cfg`), so it should exist on every OS in 0.46.1. Unverified at runtime.

### Probe on win-pc

Installed: cua-driver 0.31.0 at `C:\Users\mukes\.cua-driver\packages\releases\0.31.0-x86_64-pc-windows-msvc\`, with `cua-driver-uia.exe` and `cua-cursor-theme.exe` beside it (checked). The `bin` path is a junction, and Node's `spawn` fails through it with ENOENT; call the release path.

`cua-driver list-tools` on 0.31.0 returned 60 tools (checked). Every tool in Perry's allow list is present except `run_steps`. The Windows tools say how they deliver input:

- `press_key`: `PostMessage(WM_KEYDOWN/WM_KEYUP)` to the target's top-level window.
- `type_text`: `PostMessage(WM_CHAR)` per character.
- `get_window_state`: walks the HWND's UIA tree with `IUIAutomationCacheRequest`, returns `elements` with `element_index`, `role`, `label`, `value`, `enabled`, `selected`, `actions`, `frame {x,y,w,h}`, `parent_index`, `depth`, and `element_token`. Default cap 5,000 elements, depth 25. "Windows requires no special permissions."
- `launch_app` uses `SW_SHOWNOACTIVATE`.

The Notepad snapshot did not run. Over SSH the driver refused with `Cua Driver requires an interactive Windows user session: running in Windows Session 0` (checked). The console user is in Session 1 (`explorer.exe` session 1, all `sshd.exe` in session 0). Starting the daemon in Session 1 needs a scheduled task (`cua-driver autostart enable`, currently `not-registered`), which the read-only rule ruled out. The probe script is at `C:\Users\mukes\perry-port-research\mcpprobe.js`; run it from a desktop terminal on win-pc to get the Notepad tree.

This confirms a port constraint: the driver must run as a child of the logged-in user's process. Perry already does that on the Mac.

### Recommendation

Keep both drivers on Windows and Linux, as on the Mac. Same reasons: agent-desktop for semantic refs and verified reads, cua-driver for background pointer input that does not move the cursor.

- Bump both pins. agent-desktop to 1.2.0, cua-driver to the current release, with Windows and Linux lock entries.
- Replace the bundle-ID manifest with an executable-path or AppUserModelID list on Windows and a desktop-file ID list on Linux.
- On GNOME Wayland, accept that pointer gestures, wheel scroll and window capture are not available from either driver. Fall back to semantic AT-SPI actions, which cover click, set-value, select and type.
- On KDE Wayland, both drivers refuse raw input today. Semantic AT-SPI actions are the only path.

What is missing:

- Background typing and keys into Electron on Windows (`background_unavailable`).
- Any pointer action on GNOME or KDE Wayland outside AT-SPI.
- Elevated windows on Windows, unless Perry runs elevated, which it should not.
- Apps without accessibility: Linux apps without AT-SPI (many Qt apps need `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`, unverified), and Chromium/Electron on Linux needing `--force-renderer-accessibility` (agent-desktop's skill mentions "Chromium and Electron flags").

---

## 2. Screen capture

**Mac today.** Window capture uses `SCScreenshotManager.captureImage` with `SCContentFilter(desktopIndependentWindow:)` (`App/Talk/LocalTalkObserver.swift:241-252`). Driver snapshots also return screenshots (`App/CuaDriverClient.swift:699`, `App/AgentDesktopClient.swift:201`). PRD says the Cua host is the only capture boundary (PRD.md section 6).

**Windows.** Windows.Graphics.Capture (`GraphicsCaptureItem.CreateForWindow` via `IGraphicsCaptureItemInterop`) captures one HWND, occluded or not, GPU-backed. Since Windows 11 the yellow border can be turned off with `IsBorderRequired = false` after `GraphicsCaptureAccess.RequestAccessAsync(Borderless)`. Docs: https://learn.microsoft.com/en-us/windows/uwp/audio-video-camera/screen-capture (unverified this session). DXGI Desktop Duplication captures a whole output only. cua-driver already returns window screenshots on Windows (`get_window_state` description, checked). Parity.

**Linux X11.** XComposite `NameWindowPixmap` reads one window, covered or not, under a compositing WM. agent-desktop does this without permission (checked, `references/capture-and-clipboard.md`). Root-window capture fails under a compositor (`PLATFORM_NOT_SUPPORTED`, reason `compositing`). Parity for windows.

**Linux Wayland.** No client may read another client's pixels. Options:

- `org.freedesktop.portal.Screenshot`: whole desktop, one-time dialog, then remembered. agent-desktop uses it and crops to a monitor (checked).
- `org.freedesktop.portal.ScreenCast` with PipeWire: monitor or window source chosen in a dialog. `persist_mode 2` with a restore token skips the dialog later (unverified). xdg-desktop-portal 1.22.1, 2026-06-17 (checked).
- wlroots: `ext-image-copy-capture` or `wlr-screencopy`, no dialog (cua-driver's Sway lane uses screencopy, checked).
- GNOME: cua-driver's "WinRects" helper does "stage capture" (`action-support.md`, checked). It is a GNOME Shell extension path, so it needs install consent.

Gap: on GNOME and KDE Wayland Perry cannot silently grab the frontmost window. Fallback: one ScreenCast session per Perry session with a restore token, cropped to the target window's frame from AT-SPI. Window frames are not reliable on Wayland either, so crop accuracy is unverified.

---

## 3. The notch surface and overlays

**Mac today.**

- `PerryPanel` is a borderless, non-activating `NSPanel` at `.statusBar` level, clear background (`App/PerryPanel.swift:9-26`).
- The eyes panel ignores mouse events (`App/Notch/NotchPresence.swift:252`). Hover is detected with global mouse-moved monitors, not hit-testing (`App/Notch/NotchPresence.swift:61-76`).
- Notch geometry comes from `safeAreaInsets.top` and `auxiliaryTopLeftArea` (`App/Notch/NotchGeometry.swift:9-15`). Without a notch Perry uses a menu-bar zone (PRD.md section 4, Form factor).
- The overlay is one borderless, click-through window per screen at `cursorOverlay` level, one below the interactive ceiling (`Packages/PerryOverlay/Sources/PerryOverlay/OverlayHost.swift:25-44`, `Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:206`), on every Space and over full-screen apps (`PerryTypes.swift:212`). It is shown on all screens (`App/GuideSessionBridge.swift:15`).

**Windows.** No notch exists. The top-center strip is a design choice. Use a `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST` popup for the overlay, which passes clicks through. For the notch, use a layered window without `WS_EX_TRANSPARENT` and answer `WM_NCHITTEST` with `HTTRANSPARENT` outside the drawn shape. Per-monitor DPI v2 via the manifest. DirectComposition gives per-pixel alpha with GPU rendering. These are long-standing Win32 APIs (https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles, unverified this session). Limits: exclusive full-screen DirectX games draw over top-most windows; borderless full-screen games do not. Parity otherwise.

**Linux X11.** Override-redirect ARGB window (32-bit visual), `_NET_WM_STATE_ABOVE`, and an empty XShape input region for click-through. Needs a compositor for alpha; GNOME and KDE both composite. Parity.

**Linux Wayland.**

- KDE (KWin) and wlroots support `zwlr_layer_shell_v1`: overlay layer, anchored top, `keyboard_interactivity none`, exclusive zone 0. Click-through is an empty `wl_surface.set_input_region`. GTK4 binding: gtk4-layer-shell v1.3.0, 2025-10-29 (checked, https://github.com/wmww/gtk4-layer-shell). Qt: LayerShellQt (KDE, unverified version).
- GNOME (Mutter) does not implement layer-shell. Mutter main's protocol list has no `wlr-layer-shell` or `ext-layer-shell` entry (checked, `src/meson.build` lines 1011-1054 at https://gitlab.gnome.org/GNOME/mutter, Mutter 50.6 tagged 2026-10-13). A normal client cannot place itself at the top center, stay above other windows, or skip the taskbar. Input regions do work, so click-through works.
- GNOME fallbacks: (a) a GNOME Shell extension that draws the notch and overlay in the shell itself, in GJS, versioned against each GNOME release; (b) run the overlay as an Xwayland window, which gets "always on top" hints honoured inconsistently (unverified); (c) a smaller in-panel indicator.
- Pointer position on Wayland is only known while the pointer is over your own surface. Hover-to-expand works only if the notch surface takes input in that strip. The global mouse-moved monitor Perry uses (`App/Notch/NotchPresence.swift:61`) has no Wayland equivalent.

Multi-monitor and DPI: Windows per-monitor v2 and Wayland fractional scale (`wp_fractional_scale_v1`, in Mutter's list, checked) both work. X11 has one global scale for most toolkits, so mixed-DPI X11 setups render blurry or wrong-size on one monitor.

---

## 4. Global hotkeys, hold-to-talk and the circle gesture

**Mac today.**

- Hold-to-talk is a listen-only `CGEventTap` on `keyDown`, `keyUp`, `flagsChanged` (`App/Shortcuts/KeyEventSource.swift:71-95`). Default chord ⌃⌥ (`App/Talk/ModifierHoldMonitor.swift:51`). Type is a ⌃ double-tap (`App/Talk/ModifierHoldMonitor.swift:52`).
- A Carbon `RegisterEventHotKey` hotkey (`App/HotkeyController.swift:107`).
- The ⌥⌘ circle gesture uses `NSEvent.addGlobalMonitorForEvents` on mouse down, drag and up (`App/SpatialInputMonitor.swift:42-46`), gated on ⌥⌘ held (`App/SpatialInputMonitor.swift:98-99`).
- Demonstration recording watches all keys and mouse globally (`App/DemonstrationRecorder.swift:61-64`).

**Windows.** `SetWindowsHookEx(WH_KEYBOARD_LL)` gives key down and up for modifiers alone, so Ctrl+Alt hold works. `WH_MOUSE_LL` gives the drag for the circle gesture. `RegisterHotKey` for chords with a key. No permission prompt. Hooks have a timeout (`LowLevelHooksTimeout`, about 1 s on Windows 10/11, unverified) and must return fast. Hooks do not see input to elevated windows from a non-elevated process. Ctrl+Alt is AltGr on many European layouts, so the default chord collides with typing there; pick a different default on Windows. Parity.

**Linux X11.** XInput2 raw key and button events on the root window give global down and up without grabbing, like a listen-only tap. `XGrabKey` grabs a chord with a key. Parity.

**Linux Wayland.**

- `org.freedesktop.portal.GlobalShortcuts` v2 has `Activated` and `Deactivated` signals (checked, `data/org.freedesktop.portal.GlobalShortcuts.xml` in https://github.com/flatpak/xdg-desktop-portal). Deactivated gives key-up, so hold-to-talk on a chord such as Ctrl+Alt+Space works.
- GNOME implements it: `src/globalshortcuts.c` exists in xdg-desktop-portal-gnome 51.0, 2026-09-13 (checked). KDE has implemented it since Plasma 5.27 (unverified). wlroots support varies by portal backend (unverified).
- The user, not the app, binds the trigger. The app proposes a `preferred_trigger`; the desktop may ignore it.
- Modifier-only triggers (bare Ctrl+Alt) are not expressible in the shortcut syntax (unverified, based on the XDG shortcuts spec). The ⌃ double-tap is impossible.
- No portal gives global pointer events. The circle gesture cannot work over other apps. `InputCapture` (also in xdg-desktop-portal-gnome, checked) captures input only after the pointer crosses a barrier and takes it away from other apps; it is for input sharing, not observation.
- Fallback for the gesture: invoke a selection mode from the hotkey, then draw on Perry's own full-screen layer-shell surface (KDE, wlroots) or a full-screen window (GNOME). Not the same as ⌥⌘ drag over a live app.
- `evdev` reading `/dev/input` sees everything on any display server but needs the `input` group. That is a security downgrade and fails under Flatpak. Do not ship it as default.

---

## 5. Voice: speech to text, text to speech, microphone, realtime

**Mac today.**

- STT: `SpeechAnalyzer` + `SpeechTranscriber` with volatile results (`App/Voice/RecognitionSession.swift:150-196`), and `SFSpeechRecognizer` with `requiresOnDeviceRecognition` for dictation and wake word (`App/DictationController.swift:375`, `App/WakeWordListener.swift:132`). All on-device.
- TTS: `AVSpeechSynthesizer` (`App/VoiceController.swift:29`), Kokoro 82M on the Neural Engine through FluidAudio in the `perry-voice` helper (`Helpers/perry-voice/main.swift:1-28`, `App/Voice/KokoroVoice.swift:114-183`), or cloud voices (`App/Voice/NeuralSpeech.swift:293-299`).
- Mic: `AVAudioEngine` (`App/Voice/MicCapture.swift:6-12`), Core Audio level meter (`App/Voice/MicrophoneLevelMeter.swift:2`).
- Realtime: WebSocket to OpenAI `wss://api.openai.com/v1/realtime`, xAI `wss://api.x.ai/v1/realtime`, or a custom endpoint (`App/Realtime/RealtimeProvider.swift:33-51`, `App/Realtime/OpenAICompatibleRealtimeVoiceTransport.swift:29-39`). Portable as is.

**Windows and Linux.**

- Realtime voice: same WebSocket protocol. Parity.
- Mic: WASAPI on Windows; PipeWire (or PulseAudio compatibility) on Linux. `cpal` (Rust) or `miniaudio` cover both (unverified versions). Parity.
- On-device STT: no OS engine matches SpeechAnalyzer in quality on both. Windows has `Windows.Media.SpeechRecognition` (older, cloud-tied for dictation quality, unverified). Linux has none. Ship a model instead: whisper.cpp or NVIDIA Parakeet through ONNX Runtime or sherpa-onnx for streaming partials (unverified versions). Whisper is not natively streaming; Parakeet TDT and sherpa-onnx's streaming Zipformer give partial results. Model download is 100 MB to 600 MB.
- Wake word: replace on-device `SFSpeechRecognizer` with a small keyword model (openWakeWord or sherpa-onnx keyword spotting, unverified).
- On-device TTS: Windows has SAPI and OneCore voices through `Windows.Media.SpeechSynthesis` (unverified). Linux has speech-dispatcher with espeak-ng, which sounds far worse than AVSpeech. Kokoro has an ONNX build that runs on CPU on both (unverified); it replaces the ANE path with CPU or DirectML. Piper is a lighter fallback.
- Gap: Mac runs STT and Kokoro on the Neural Engine at near-zero CPU. On a laptop without an NPU, CPU inference during speech raises CPU well above the 0.5% idle budget while talking. Idle stays at zero if models unload.

---

## 6. Secrets

**Mac today.** `SecItemAdd`, `SecItemUpdate`, `SecItemCopyMatching`, `SecItemDelete` (`Packages/PerryCore/Sources/PerryCore/KeychainStore.swift:23-60`).

**Windows.** Credential Manager (`CredWriteW`/`CredReadW`), which stores DPAPI-protected blobs per user. Blob limit is 2,560 bytes for generic credentials (`CRED_MAX_CREDENTIAL_BLOB_SIZE`, unverified this session); OAuth refresh tokens may need splitting or a DPAPI file. Parity.

**Linux.** Secret Service D-Bus API, served by gnome-keyring on GNOME and by KWallet's Secret Service bridge on KDE (KWallet 5.97+, unverified). libsecret is the client. The Rust `keyring` crate covers Windows, Secret Service and macOS (unverified version). On a minimal desktop with no Secret Service daemon, there is no store; fall back to a file encrypted with a key the user types, and say so.

---

## 7. Login item, notifications, tray, single instance, deep links, OAuth

**Mac today.**

- Launch at login: `SMAppService.mainApp` (`App/LoginItem.swift:4-11`).
- Notifications: `UNUserNotificationCenter` (`App/SystemNotifier.swift:15-16`).
- Status menu: an `NSMenu` (`App/StatusMenuController.swift:4-29`). No `NSStatusItem` was found by grep; the menu hangs off Perry's own surfaces.
- Single instance: no explicit check found by grep. macOS LaunchServices gives it for free.
- Deep link scheme `dev.perry.perry` (`App/Info.plist:21-29`).
- OAuth: `ASWebAuthenticationSession` with the custom scheme (`App/OAuthSignIn.swift:108`). Device flow and loopback are also supported (`App/OAuthCoordinator.swift:71-91`).
- MCP tools reach the app over a Unix socket `perry-mcp.sock` (`App/Tools/PerryMCPSocket.swift:34-55`).

| Need | Windows | Linux |
|---|---|---|
| Login | `HKCU\...\Run` value, or MSIX `StartupTask` | XDG autostart `.desktop` in `~/.config/autostart`; Flatpak `org.freedesktop.portal.Background` `RequestBackground` with autostart |
| Notifications | Toast notifications via `ToastNotificationManager` or the Windows App SDK `AppNotificationManager`; needs an AppUserModelID and a Start-menu shortcut when unpackaged | `org.freedesktop.Notifications` D-Bus; actions supported on GNOME and KDE |
| Tray | `Shell_NotifyIcon` | StatusNotifierItem. KDE supports it. GNOME needs the AppIndicator extension (on by default in Ubuntu, absent in stock Fedora) |
| Single instance | Named mutex plus a named pipe to forward arguments | D-Bus well-known name (`org.freedesktop.Application`) or a lock file plus Unix socket |
| Deep links | `HKCU\Software\Classes\<scheme>` | `x-scheme-handler/<scheme>` in a `.desktop` file |
| OAuth | Loopback redirect in the system browser (RFC 8252). `WebAuthenticationBroker` is UWP-era and not recommended for desktop | Loopback redirect, or the scheme handler |
| MCP socket | Named pipe, or `AF_UNIX`, which Windows 10 1803+ supports | Unix socket |

Platform facts in this table are unverified this session; they are stable, long-documented APIs. Gap: on stock GNOME there is no tray. Perry's notch is its own presence, so the tray matters less, and GNOME's Background portal shows running background apps in Quick Settings (GNOME 44+, unverified).

---

## 8. Auto update and code signing

**Mac today.** Sparkle 2.9.4 (`scripts/sparkle.lock:1-3`), `SPUStandardUpdaterController` (`App/UpdateNoticeController.swift:74-76`), EdDSA public key and feed URL in `Info.plist` (`App/Info.plist:62-67`), appcast built by `generate_appcast` (`scripts/package-release.sh:141-142`), staged rollout in `scripts/manage-update-rollout.py`.

| Option | Platforms | Checked version | Notes |
|---|---|---|---|
| Velopack | Windows, Linux (AppImage), macOS | 1.2.161, 2026-09-29 (https://github.com/velopack/velopack) | Delta updates and channels; one tool for both targets. Signature scheme and license unverified |
| WinSparkle | Windows | v0.9.4, 2026-07-21 (https://github.com/vslavik/winsparkle) | Reads Sparkle appcasts with EdDSA; closest to today's pipeline; Windows only |
| Tauri updater | Windows, Linux AppImage, macOS | Tauri 2.12.5, 2026-10-21 | Minisign signatures, tied to Tauri |
| MSIX + App Installer | Windows | n/a | Needs a trusted signing certificate; sandbox-lite; awkward for low-level hooks (unverified) |
| Flatpak (Flathub) | Linux | n/a | Updates by the store. The sandbox blocks AT-SPI only partly but blocks `/dev/input`, X11 by default and arbitrary process launch; a screen driver under Flatpak needs broad holes (`--socket=x11`, `--talk-name=org.a11y.Bus`) and will face Flathub review |
| deb/rpm repos | Linux | n/a | Native, but one repo per family |

Recommendation: Velopack for Windows (Setup.exe, per-user install, no admin) and Linux (AppImage). Also publish a `.deb` and `.rpm` without auto-update for distro users. Skip Flatpak for 1.0; the driver and hook model fights the sandbox.

Windows code signing: SmartScreen warns on unsigned and new-certificate binaries. Since 2023 code-signing keys must live on hardware (HSM or token). Azure Trusted Signing (now "Artifact Signing") is the cheapest cloud HSM route for individuals in supported countries (unverified for this account). EV certificates no longer bypass SmartScreen reputation instantly (unverified). Bundled drivers must be signed too; cua-driver release zips carry sigstore bundles (checked), not Authenticode, and agent-desktop's Windows skill says "unsigned binary warnings are expected" (checked). Perry should re-sign both with its own certificate.

Linux has no OS signing gate. Sign AppImages with GPG and publish checksums.

---

## 9. Bundled runtimes

| Runtime | Mac pin | Windows assets | Linux assets |
|---|---|---|---|
| Codex | 0.158.0 `aarch64-apple-darwin` (`scripts/codex-runtime.lock:1-2`) | `codex-x86_64-pc-windows-msvc.exe.zip`, `codex-aarch64-pc-windows-msvc.exe.zip`, plus `codex-windows-sandbox-setup-*` and `codex-command-runner-*` (checked, https://github.com/openai/codex/releases/tag/rust-v0.158.0, published 2026-09-28) | `codex-x86_64-unknown-linux-musl.tar.gz`, `codex-aarch64-unknown-linux-musl.tar.gz` (checked) |
| llama-server | b11927 `macos-arm64` (`scripts/llama-server.lock:1-2`) | `llama-b11927-bin-win-cpu-x64.zip`, `-win-cpu-arm64.zip`, `-win-vulkan-x64.zip`, `-win-vulkan-arm64.zip`, `-win-cuda-12.4-x64.zip`, `-win-cuda-13.4-x64.zip` and more (checked, https://github.com/ggml-org/llama.cpp/releases/tag/b11927, 2026-10-27) | `llama-b11927-bin-ubuntu-x64.tar.gz`, `-ubuntu-arm64.tar.gz`, `-ubuntu-vulkan-x64.tar.gz`, `-ubuntu-vulkan-arm64.tar.gz`, CUDA, ROCm (checked) |
| cua-driver | 0.38.0 | `windows-x86_64.zip`, `windows-arm64.zip` (0.46.1, checked) | `linux-x86_64.tar.gz`, `linux-arm64.tar.gz` (checked) |
| agent-desktop | 1.0.2 | `x86_64-` and `aarch64-pc-windows-msvc.tar.gz` | `x86_64-` and `aarch64-unknown-linux-gnu.tar.gz` |

Codex's Linux builds are musl static, so glibc version does not matter. Codex execution confinement on Mac (PRD.md section 7) relies on Seatbelt; on Windows Codex ships its own sandbox service, on Linux it uses Landlock and seccomp (unverified this session). Re-test the "confined to the selected workspace" claim per OS.

llama-server is launched with `--host 127.0.0.1 --port --api-key-file` (`App/Brain/LocalEngine.swift:77`). Same flags on all OSes. GPU backend choice (Vulkan, CUDA) needs a per-machine probe replacing `App/Brain/MachineProfile.swift`.

Claude Code discovery looks in `/opt/homebrew/bin/claude`, `/usr/local/bin/claude`, `~/.local/bin/claude` (`Packages/PerryRuntimes/Sources/PerryRuntimes/CLIRuntime.swift:135-137`). Windows needs `%USERPROFILE%\.local\bin\claude.exe` (native installer) and npm's `%APPDATA%\npm\claude.cmd` (unverified paths). Linux keeps `~/.local/bin/claude`.

On-device model: `FoundationModels` (`Packages/PerryBrain/Sources/PerryBrain/Providers/AppleFoundationModelProvider.swift:4-24`) has no equivalent. Windows has Phi Silica through Windows AI APIs on Copilot+ PCs only (unverified). Fallback on both: bundled llama-server with a small model, behind the existing hardware gate.

---

## 10. Other OS frameworks

| Mac today | Use | Windows | Linux | Gap |
|---|---|---|---|---|
| EventKit (`App/SystemCalendar.swift:1`, `34-45`) | Read calendar | No local store API for desktop apps worth using; Outlook data via Microsoft Graph OAuth | Evolution Data Server over D-Bus on GNOME; KDE uses Akonadi | No system calendar on Windows. Use Google (already an integration) and Microsoft Graph |
| PDFKit (`App/Tools/DocumentTools.swift:3`, `79`) | PDF text | `Windows.Data.Pdf` renders but does not extract text (unverified). Use pdfium or a Rust crate | Poppler | Bundle pdfium on both (BSD-3) |
| NaturalLanguage (`App/SpeechLanguageDetector.swift:9`) | Language ID | none built in | none | Bundle a small detector (`whatlang` or CLD3, unverified). Whisper also reports language |
| ImageIO, CoreImage (`App/AgentDesktopSnapshot.swift:256-257`, `App/Talk/InkAccentSampler.swift:13-14`) | Decode, resize | WIC | none built in | Use a portable image library in the engine. Easy |
| Chrome DevTools attach (`App/Browser/ChromeDevTools.swift:43-60`) | Browser control | Same CDP; profile paths under `%LOCALAPPDATA%` | Same; `~/.config/google-chrome` etc. | Only the profile table and bundle IDs change. cua-driver also has `browser_*` CDP tools on Windows (checked) |
| AppleScript Finder rename (`App/AgentDesktopClient.swift:440-460`) | Rename a file in Finder | Do the rename on disk with the file system, then let Explorer refresh. UIA rename of an Explorer item is possible but fragile | File system rename; Nautilus and Dolphin pick it up through inotify | Lose the "watch it happen in the file manager" demo. Onboarding's guided Finder rename (PRD.md section 4, Onboarding) needs a new demo task per OS |
| `NSRunningApplication` by bundle ID (`App/EnvironmentProbe.swift:163`, `App/Tools/UITools.swift:380`) | Find app process | Toolhelp32 / `QueryFullProcessImageName` | `/proc`, desktop-file ID from AT-SPI or `GIO_LAUNCHED_DESKTOP_FILE` | Bundle IDs become executable paths or desktop IDs throughout, including the trust guard's blocked list |
| Permissions UI (`App/Permissions/`) | TCC prompts | Nothing to grant | X11 nothing; Wayland portal dialogs | Onboarding shrinks on Windows; on Wayland it must explain portal dialogs |

The trust guard's blocked-window list (`TrustGuard.defaultBlockedBundleIDs`, used at `App/CuaCapabilityManifest.swift:10`) is keyed by macOS bundle ID. It must be rebuilt per OS. This is a safety feature, so it is a release blocker, not a polish item.

---

## 11. UI shell

### Requirements from the Mac app

- Notch: borderless, transparent, top-most, click-through outside its shape, expands on hover with spring motion.
- Overlay: full-screen per monitor, click-through, draws pointer, ink strokes, highlights.
- Home window, settings, onboarding.
- Budget: 0.5% average idle CPU, 180 MB RSS (`scripts/lab/idle-probe.sh`, AGENTS.md "Lab").
- Talks to a headless engine over stdio or a local socket. Perry already speaks MCP over a Unix socket (`App/Tools/PerryMCPSocket.swift:34-55`) and JSON-RPC over stdio to cua-driver (`App/CuaDriverClient.swift:408-464`).

### Options

| | Tauri 2 + web UI | Native per OS (WinUI 3 + GTK4) | Qt 6 both | Electron | Swift + cross-platform toolkit |
|---|---|---|---|---|---|
| Version checked | 2.12.5, 2026-10-21; 3.0 alpha.6 exists | Windows App SDK 2.6.5, 2026-11-03; gtk4-layer-shell 1.3.0 | not checked (unverified) | 45.3.0, 2026-11-10 | Swift 6.4.2, 2026-10-30; swift-cross-ui v0.10.0, 2026-09-30 |
| Transparent click-through overlay | Yes on Windows and X11 (`set_ignore_cursor_events`). On Wayland the webview window cannot be layer-shell without native code | Yes. Full control | Yes. `Qt::WindowTransparentForInput` | Yes (`setIgnoreMouseEvents` with `forward`) | Depends on toolkit; none mature |
| Layer-shell | Needs a custom GTK window around WebKitGTK; possible since Tauri uses GTK on Linux, via gtk-layer-shell | GTK4 + gtk4-layer-shell | LayerShellQt | Not supported | No |
| Global hooks | In Rust, any API | Any | Any (native code) | Native module | Any (C interop) |
| Idle CPU and RAM | WebView2 is Chromium: about 80 to 150 MB for one transparent webview (unverified). WebKitGTK lighter. Idle near zero when nothing animates | Lowest | Low (QML scene graph) | 150 to 300 MB; misses 180 MB | Low |
| Startup | Fast; WebView2 is shared with the OS | Fastest | Fast | Slowest | Fast |
| Packaging and updates | Built-in bundler and updater; or Velopack | Two toolchains, two update stories | One; Velopack | Mature (electron-builder) | Weak on Windows |
| Engine link | Rust side spawns the Swift engine and pipes JSON-RPC | Each shell spawns it | Same | Same | In-process |
| Fidelity to Mac design | One renderer on all OSes. `website/src` already draws Perry's notch, eyes and ink in WebGL2 | Two separate re-implementations | One re-implementation in QML | Same as Tauri | New toolkit, unknown |
| Rendering differences | WebView2 vs WebKitGTK differ in WebGL and backdrop-filter performance (unverified) | | | One Chromium everywhere | |

### Reuse of `website/src`

The website already renders Perry's notch and character in the browser.

- `website/src/workspace.js:1` says it "Mirrors NotchWorkspaceView and NotchShape in perry/App".
- `website/src/mascot.js` mirrors `PerryCharacterView` (website/AGENTS.md, "Architecture").
- `website/src/ink/engine.js` is a WebGL2 ink renderer with a Canvas2D fallback; `ink/eyes.js` has gaze, saccades, blinks and moods.
- `website/src/guide.js:28-41` draws the notch panel and the guide pointer.

Reusable: the notch shape, eyes, mascot and ink engine, about 1,200 lines. Not reusable: the page is scroll-driven (Lenis, ScrollTrigger, `website/src/main.js`), the workspace answers from a fixed FAQ (`website/src/workspace.js:6-23`), and it has no settings, onboarding or home views. Treat it as a proven visual reference and a starting component library, not a ready app.

### Recommendation

Tauri 2 with a web UI for every surface, and a native Rust layer per OS for the overlay window, layer-shell, input hooks and capture. The Swift engine runs headless as a child process and speaks JSON-RPC over stdio, the same pattern Perry uses for cua-driver.

Reasons:
- One renderer for the notch, overlay, home, settings and onboarding on both OSes, and the website already proves the look in WebGL2.
- Rust owns window flags, `WH_KEYBOARD_LL`, XInput2, layer-shell and portals directly, with no plugin gap.
- The cua-driver and agent-desktop SDKs are Rust; the shell can call them in process or as children.
- Velopack or the Tauri updater covers Windows and AppImage.

Strongest argument against: WebView2 alone may break the 180 MB RSS budget, and a full-screen transparent webview per monitor for the overlay costs GPU memory and compositing time on every frame. If a probe shows that, draw the overlay natively (Direct2D/DirectComposition on Windows, Cairo or Skia on a layer-shell or X11 surface on Linux) and keep the webview only for the notch and windows. That split keeps one design language but two renderers for the overlay. Measure this first: one transparent always-on-top WebView2 window and one per monitor, idle and animating, on win-pc.

Swift engine on Windows and Linux: Swift 6.4.2 ships for both (checked tag). Foundation is available. Combine, SwiftUI, AppKit and every Apple framework above are not. The engine split must keep those in the Mac shell only. That split does not exist yet: `App/` mixes UI and policy (for example `App/SessionController.swift`), and only `Packages/` is a candidate for the headless engine. Whether `Packages/PerryCore`, `PerryBrain`, `PerryRuntimes` and `PerryGuide` build on Linux today is unverified; PerryCore imports Security for the Keychain (`Packages/PerryCore/Sources/PerryCore/KeychainStore.swift:23`), so it will not build unchanged.

---

## Features that cannot reach Mac parity

| Feature | Where | Reason | Best fallback |
|---|---|---|---|
| Notch pinned top-center over all apps | GNOME Wayland | Mutter has no layer-shell; clients cannot position or stack themselves | GNOME Shell extension that draws the notch, or an Xwayland window |
| Click-through overlay drawn over other apps | GNOME Wayland | Same | Shell extension; else overlay only inside Perry's own window |
| Hover-to-expand from anywhere | All Wayland | No global pointer position | Make the notch strip an input surface on layer-shell; on GNOME, the extension |
| ⌃⌥ bare-modifier hold-to-talk | All Wayland | GlobalShortcuts binds key chords, user-assigned; no modifier-only triggers | Hold a chord with a key (e.g. Ctrl+Alt+Space) through the portal; Deactivated gives key-up |
| ⌃ double-tap to type | All Wayland | Same | Portal shortcut |
| ⌥⌘ circle gesture over a live app | All Wayland | No global pointer events | Hotkey enters a selection mode on a full-screen Perry surface |
| Silent window capture | GNOME and KDE Wayland | Portal requires a dialog; no per-window screenshot | ScreenCast session with restore token, cropped to the AT-SPI frame |
| Pointer clicks, drags, wheel without moving the cursor | GNOME and KDE Wayland | Compositor owns input; agent-desktop refuses, cua-driver refuses on KWin | AT-SPI semantic actions; GNOME via cua-driver's WinRects plus libei, with consent |
| Background typing and keys into Electron apps | Windows | cua-driver reports `background_unavailable` | Foreground delivery with a visible "Perry is typing" state |
| Input to elevated windows | Windows | UIPI | Tell the user; never auto-elevate |
| Silent tray icon | Stock GNOME | No StatusNotifierItem host | The notch is the presence; Background portal listing |
| On-device STT and TTS on the Neural Engine | Windows, Linux | No SpeechAnalyzer or ANE | Parakeet or Whisper and Kokoro on ONNX Runtime; DirectML on Windows; cloud realtime voice |
| On-device LLM (FoundationModels) | Windows, Linux | Apple-only | Bundled llama-server with a small model behind the hardware gate |
| System calendar | Windows | No local calendar store API | Google and Microsoft Graph integrations |
| Finder rename demo via Apple Events | Windows, Linux | No scripting bridge to Explorer or Nautilus | File system rename; new onboarding demo task |
| Mixed-DPI rendering | Linux X11 | One global scale | Recommend Wayland; per-monitor scale on X11 is unreliable |

## Open items to verify next

1. Run `C:\Users\mukes\perry-port-research\mcpprobe.js` from a desktop terminal on win-pc to capture the Notepad tree with cua-driver 0.31.0, then repeat with 0.46.1 and confirm `run_steps`.
2. Run agent-desktop 1.2.0 on win-pc against Notepad: `snapshot`, `type --headed`, `set-value`.
3. Measure RSS and idle CPU of one transparent top-most WebView2 window (Tauri 2.12.5) on win-pc.
4. Build `Packages/PerryCore` with Swift 6.4.2 for Linux in WSL2 Ubuntu to size the engine split.
5. Test GlobalShortcuts hold (Activated then Deactivated) on GNOME 49+ and Plasma 6.
