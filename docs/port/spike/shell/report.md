# Shell spike: Tauri 2 notch and overlays on Windows

Date: 2026-11-11. Machine: `win-pc`. All numbers come from runs in this session. Raw data is in `data/`. The spike source is in `src/`.

## Verdict

- **Notch and windows on Tauri:** the memory budget fits if the Windows budget is private memory, and fails if it is the summed working set. CPU fits only while nothing animates. The CSS eye blink alone costs about 0.5% of one core, which is the whole budget.
- **Overlay:** ship (b), the native DirectComposition overlay. Both variants measured the same today: 60 fps and 9 to 10% of one core. Variant (b) does not add a WebView2 renderer per monitor, and it has a clear path to a lower cost. That path is not measured yet.
- **Change before building:** define the Windows memory budget as private working set. Draw the resting eyes natively, or make the blink cheaper. Redraw the native overlay only when it changes. Handle Windows text scaling. Reconsider the top-center position, because there it covers the tab strip of maximized apps.

## Environment

| Item | Version |
|---|---|
| OS | Windows 11 Home, build 26300, x86_64 |
| CPU, GPU, RAM | i9-13900K (24 cores, 32 threads); NVIDIA RTX 4070 Ti and Intel UHD 770; 63.7 GB |
| Monitor | One monitor: 1920 x 1080, 96 DPI (100%), 60 Hz. Windows text size is 110% (`TextScaleFactor` 0x6e). |
| Tauri | `tauri` 2.12.5, `wry` 0.57.2, `tao` 0.37.2, `webview2-com` 0.39.1 (from `src/src-tauri/Cargo.lock`) |
| WebView2 Runtime | 157.0.4341.42 (EdgeUpdate client `pv`) |
| Rust | rustc 1.99.1, cargo 1.99.1, target `x86_64-pc-windows-msvc`, release build with LTO and `opt-level = "s"` |
| `windows` crate | 0.58 for the spike code; Tauri uses 0.62.2 |
| Node | 24.21.0 (control and probe scripts only) |

Conditions: a person used the PC during the whole session, with mouse and keyboard input every second. Total machine CPU was about 60%. A QEMU VM, several Kiro processes and Defender caused that load. The numbers below include that contention. They do not include the load itself, because only the spike's own process tree was sampled.

## What was built

- **Notch** (`src/ui/notch.html`): a borderless, transparent, always-on-top WebView2 window, 876 x 568 CSS px, at the top center of the primary monitor. It draws a closed tab (120 x 30, top radius 6, bottom radius 14) with two eyes. Hover opens the peek panel (480 x 200). Ctrl+Shift+Space opens the workspace (780 x 520). Radii animate from 6/14 to 18/22. The motion uses the spec springs: open 0.36/0.78, close 0.30/0.95, resize 0.32/0.90. A 180 ms dwell opens the peek and a 350 ms timer tucks it. The content fades in over 0.16 s after a 0.04 s delay.
- **Overlay (a)** (`src/ui/overlay.html`): one full-screen transparent WebView2 window per monitor. It ignores the cursor. A pointer character travels with spring 0.16/0.72 to a target, and a glow ring pulses around the target rectangle. The ring is the target plus 6 px, with radius `clamp(min(w,h) x 0.05, 10, 30)`, five inward strokes from 5 to 1 px, a 1.4 px border at 0.78, and an opacity pulse from 0.68 to 0.92 over 0.82 s. Without a pinned target, it moves to a new target every 2 s.
- **Overlay (b)** (`src/src-tauri/src/native.rs`): the same drawing with no webview. It is a layered popup window per monitor with a DirectComposition target. Content comes from a flip-sequential, premultiplied-alpha swap chain drawn with Direct2D. Frames pace on the swap chain's frame-latency waitable object (maximum latency 1) and `Present(1, 0)`.
- **Hooks** (`src/src-tauri/src/hook.rs`): `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on one dedicated thread with a message loop. The keyboard hook reports the Ctrl+Alt chord and the Ctrl+Shift+Space hotkey. The mouse hook does the notch hit test. The hook counts key events and logs only chord and hotkey events. It never logs which keys the person typed.
- **Control port**: `127.0.0.1:47811`, one line per command (`src/scripts/ctl.js`). Commands: `notch peek|work|close|noblink`, `a on|off`, `b on|off`, `target x y w h`, `talk down|up`, `stats`, `monitors`, `state`, `quit`.

## Method

- **Launch.** SSH lands in session 0, which cannot show windows. Scheduled tasks created with `schtasks /create ... /sc once /it` ran the app and the test scripts in the person's session 1 (`src/scripts/app.vbs`, `user.vbs`). Both tasks are deleted.
- **CPU and memory** (`src/scripts/measure.ps1`): the script samples once per second for 60 s. It covers the whole tree: `perry-shell-spike.exe` and every descendant (`msedgewebview2` browser, GPU, renderer, utility and crashpad processes). The tree is found through `Win32_Process.ParentProcessId` and refreshed every 10 s. CPU is the change in summed `TotalProcessorTime` divided by wall time. It is reported as percent of one core, which matches the `ps %cpu` meaning in `scripts/lab/idle-probe.sh`. Divide by 32 for the whole machine.
- **Memory** has three columns. *Summed WS* is the sum of `WorkingSet64`. It counts shared DLL pages once per process, so it overstates the real footprint. *Private bytes* is the sum of `PrivateMemorySize64` (commit). *Private WS* is the sum of `WorkingSetPrivate` from `Win32_PerfRawData_PerfProc_Process`, which is the resident memory unique to the tree.
- **Frame pacing.** For (a), the page records `requestAnimationFrame` timestamp deltas. This is the main-thread cadence. It cannot see a frame that the Chromium compositor drops later. For (b), the render thread records the time between returns of the frame-latency wait. "Late" means a frame interval over 1.5 x 16.67 ms.
- **First paint.** The page calls `painted` after two `requestAnimationFrame` callbacks. The app logs the time since process creation (`GetProcessTimes`). No run was a true cold boot. The first launch also created the WebView2 profile.

## Results

### CPU and memory, 60 s each

| State | CPU avg (% of one core) | CPU peak | Summed WS (MB) | Private bytes (MB) | Private WS max / last (MB) | Processes |
|---|---|---|---|---|---|---|
| Notch at rest, eyes blinking, run 1 | 1.052 | 13.8 | 343.0 | 161.9 | not sampled | 7 |
| Notch at rest, eyes blinking, run 2 | 0.758 | 5.0 | 345.2 | 160.5 | 80.6 / 78.6 | 7 |
| Notch at rest, blinks off | **0.126** | 5.1 | 339.8 | 159.7 | 79.1 / 76.3 | 7 |
| Notch peek open and idle | 0.560 | 14.0 | 366.3 | 250.1 | not sampled | 7 |
| Overlay (a) animating, plus notch | 10.012 | 19.0 | 436.7 | 224.1 | not sampled | 8 |
| Overlay (b) animating, plus notch | 9.171 | 38.1 | 418.4 | 325.0 | not sampled | 7 |
| Notch at rest after both overlays closed | 0.666 | 5.7 | 378.4 | 194.1 | not sampled | 7 |

Budget: 0.5% average CPU and 180 MB. Per-process detail is in `data/measure-*.json`.

- With blinks off, the GPU process and the renderer used 0.00%. Every blink runs a CSS transition, and the frames for it cost about 0.4 to 0.6% of one core. That cost is the full budget.
- In the peek state, the browser process used 0.54%. The renderer and the GPU process used 0.00%. The likely source is the hover events that the person's mouse caused. This is not confirmed.
- Overlay (a) cost: the GPU process used 6.6% and the new renderer used 3.1%. The overlay added one renderer process, about 65 MB of working set.
- Overlay (b) cost: the app process used 6.9%, which is Direct2D and driver time for a full-screen redraw at 60 fps. App private bytes went from 8 MB to 66 MB (two 1920 x 1080 BGRA buffers plus the D3D and D2D devices). The GPU process private bytes move between 74 and 161 MB from run to run with no overlay change, so the private-bytes column is noisy.

### WebView2 tuning (notch at rest, eyes blinking)

| Configuration | CPU avg | Summed WS | Private bytes | Private WS max / last |
|---|---|---|---|---|
| Default | 0.758 | 345.2 | 160.5 | 80.6 / 78.6 |
| `ICoreWebView2_19::SetMemoryUsageTargetLevel(LOW)` | 0.711 | 312.5 | 163.6 | 74.3 / 42.8 |
| `--disable-gpu` | 0.526 | 316.3 | 101.8 | 64.4 / 61.4 |
| Both | 0.583 | 286.8 | 102.7 | 59.0 / 34.7 |
| `--disable-gpu`, overlay (a) animating | 9.32 | 420.2 | 143.9 | 89.3 / 89.3 |

The low memory target trims the private working set after it is set. `--disable-gpu` cuts private bytes by about 60 MB. The software-composited overlay (a) still held 60 fps with no late frames (5,640 frames). No configuration brings the summed working set under 180 MB.

### Frame pacing (60 Hz monitor)

| Variant | Frames | Seconds | fps | p50 ms | p95 ms | p99 ms | max ms | Late frames | Missed vblanks (estimate) |
|---|---|---|---|---|---|---|---|---|---|
| (a) WebView2 | 4,560 | 76.0 | 60.00 | 16.7 | 16.8 | 16.9 | 17.1 | 0 | 0 |
| (a) WebView2, `--disable-gpu` | 5,640 | 94.0 | 60.00 | 16.7 | 16.7 | 16.8 | 16.8 | 0 | 0 |
| (b) native DirectComposition | 4,403 | 73.5 | 59.90 | 16.67 | 16.85 | 16.94 | 71.7 | 3 | 8 |

The (a) numbers are main-thread `requestAnimationFrame` timing, so they cannot show compositor drops. The (b) numbers come from the present path, which makes them the stricter measure. One 71.7 ms hitch in (b) has no identified cause. The machine was under load.

### First paint of the notch

| Launch | ms from process creation |
|---|---|
| First launch ever (also creates the WebView2 profile) | 1,696 |
| Five timed relaunches (`data/run-cold.out`) | 442, 1,415, 887, 1,220, 429 (median 887) |
| Other relaunches in this session | 922, 405, 423, 359, 558, 451 |
| Outliers while machine load was high | 7,379 and 34,154 |

Rust `main` starts 13 to 50 ms after process creation (491 ms in one loaded run). WebView2 creation takes almost all of the rest.

### Hold-to-talk (Ctrl+Alt, modifier only)

The low-level keyboard hook saw the chord. Log lines from `spike.log`, last run:

```
6030.9 talk down t=6030.6ms injected=true hook_to_worker_ms=0.018
6344.2 talk cancel t=6343.9ms injected=true hook_to_worker_ms=0.015
6888.3 talk down t=6888.0ms injected=true hook_to_worker_ms=0.010
7309.0 talk up t=7308.8ms injected=true hook_to_worker_ms=0.030
```

- Shift pressed during the chord cancels it. The chord does not arm again until Ctrl and Alt are released. The first build armed it again while the keys stayed down. I fixed that and verified the fix in the run above.
- Ctrl+Shift+Space toggled the workspace twice (`hotkey ctrl+shift+space` in the log).
- All key input was injected (`LLKHF_INJECTED` set). No one pressed physical keys for the test.
- Not tested: AltGr, which Windows reports as LCtrl+RAlt. It can trigger the chord on international layouts. Also not tested: a menu activation in the foreground app when Alt is released after the chord.

### Click-through proof

| Condition | `WindowFromPoint` at the button center | Button reacted | Screenshot |
|---|---|---|---|
| Notch at rest; button under the notch window's transparent area | `WindowsForms10.BUTTON`, root "Click-through target" | Count 0 to 1, 494 ms after the click | `shots/clickthrough-notch.png` |
| Overlay (a) on, glow ring on the button | `WindowsForms10.BUTTON`, root "Click-through target" | Count 0 to 1, 567 ms | `shots/clickthrough-overlay-a.png` |
| Overlay (b) on, glow ring on the button | `WindowsForms10.BUTTON`, root "Click-through target" | Count 1 to 2, 402 ms | `shots/clickthrough-overlay-b.png` |

In one earlier run, the person's Chrome window was above the test form. `WindowFromPoint` under both overlays then returned Chrome's `Chrome_RenderWidgetHostHWND`, the window below the overlay. That is the same routing result for an app that the spike does not own.

### Look against the references

| Screenshot | Check | Result |
|---|---|---|
| `shots/notch-rest.png`, `shots/notch-rest-zoom.png` | Tab shape, transparency, edge | Top corners flare out and bottom corners are rounded. The edge is clean on a light background, with no dark or white fringe. The eyes are 7 x 12 capsules with the sage glow. |
| `shots/notch-peek.png` | Against `ui-reference/notch.peek.empty.png` | Same layout: character, serif heading, secondary line, three footer icons, crown gradient, lift shadow. The heading reads "Hold Ctrl Alt" in place of the Mac key symbols. |
| `shots/notch-workspace.png` | 780 x 520 panel | Open radii 22 at the bottom, rim, and shadow are correct. The rail and the main area are placeholders. |
| `shots/notch-listening.png` | Listening eyes | 8 x 14 sage eyes with the stronger glow. |
| `shots/overlay-a.png`, `shots/overlay-b.png`, and both `-zoom.png` | Against `ui-reference/overlay.guide-highlight.png` | Both variants draw the sage ring and the pointer character at the target with no halo. The two variants look almost the same. The ring is fainter than the Mac reference. The (a) pointer glow is softer than the (b) glow. |

All screenshots are crops of a neutral test window. Full-screen captures would show the person's own apps, so I did not keep any. In the overlay screenshots the notch is hidden: the test form there is topmost and newer, so it covers the notch.

### Driver probe (cua-driver, Notepad)

Script: `src/scripts/driver-probe.js`. Summary: `data/driver-probe-summary.json`.

| Item | Result |
|---|---|
| Driver | cua-driver 0.31.0 (`cua-driver.exe mcp`). It reports that 0.47.8 is available. |
| Spawn to `initialize` reply | 964.5 ms |
| `tools/list` | 3.6 ms, 59 tools |
| `launch_app notepad` | 6,646 ms (machine under load) |
| `get_window_state`, tree only, `max_elements` 200 | Cold 247.3 ms; warm 224.8, 221.2, 203.7, 210.2, 233.3 ms |
| Element tree | 42 elements. Each has `element_index`, `element_token` (for example `s00000001:4`), `role`, `label`, `actions` and `enabled`. 40 of 42 have a `frame` {x, y, w, h} in screen pixels. |

The ids and frames are usable. A cold snapshot is only about 20 to 40 ms slower than a warm one. Notepad restored the person's earlier tabs, so the probe output that names them stays on the PC. The probe killed only the Notepad process that it launched. Notepad was not running before.

## Click-through and taskbar: what was needed

- **Notch.** The page reports its shape rectangle and hover zone in CSS px (`set_shape`). The `WH_MOUSE_LL` hook compares each mouse move with those rectangles. When the cursor enters the shape, the app calls `set_ignore_cursor_events(false)`; when it leaves, `true`. tao implements this with `WS_EX_LAYERED | WS_EX_TRANSPARENT` (ex-style `0x80c0138` while ignoring, `0x8040118` while the cursor is inside). Clicks on empty pixels therefore reach the app below. Mouse-move events are the only thing that wakes the hook, so idle cost stays at zero. I did not use `WM_NCHITTEST` returning `HTTRANSPARENT`, because WebView2 hit-tests in its own child window. That reason is from documentation and is not tested.
- **Overlay (a).** `set_ignore_cursor_events(true)` once, and `focusable(false)`.
- **Overlay (b).** `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP`, then `SetLayeredWindowAttributes(alpha 255)`. `WM_NCHITTEST` returns `HTTRANSPARENT`.
- **Taskbar.** I used `skip_taskbar(true)` (`ITaskbarList::DeleteTab`). A full-screen capture taken while the notch ran showed no Perry button on the taskbar. That capture is not saved, because it showed the person's mail. The notch window keeps `WS_EX_APPWINDOW` and does not get `WS_EX_TOOLWINDOW`, so Alt+Tab may list it. I did not check Alt+Tab. `focusable(false)` adds `WS_EX_NOACTIVATE`, so the peek never takes focus. A workspace that accepts typing must drop that style.

## Problems hit

1. **macOS AppleDouble files.** `._default.json` in `capabilities/` broke `tauri-build` with "stream did not contain valid UTF-8". Fix: `COPYFILE_DISABLE=1` when making the tar archive.
2. **`windows` 0.58 API.** Direct2D wants `D2D_POINT_2F`, not `Vector2`. `ID2D1Factory1::CreateStrokeStyle` needs `D2D1_STROKE_STYLE_PROPERTIES1`. `CreatePathGeometry` returns `ID2D1PathGeometry1`.
3. **Screenshot API.** `Graphics.CopyFromScreen` rejects `SourceCopy | CaptureBlt` as an invalid enum value. I used `BitBlt` with `0x40CC0020` through P/Invoke.
4. **Windows text scaling changes WebView2 zoom.** With text size at 110%, the page reports `devicePixelRatio` 1.1 while Tauri's `scale_factor()` reports 1.0. My first hit rectangles were 10% too small, and the 780 x 520 workspace did not fit the window. Fix: the page sends `devicePixelRatio` and the app sizes the window and the hit rectangles from it (`fit_notch`). The port must use the page's ratio, not the monitor DPI.
5. **Machine load.** Total CPU was about 60%. Two launches took 7.4 s and 34.2 s to first paint, and synthetic input arrived late in bursts.
6. **A person was using the PC.** Their mouse moved the cursor between my move and my click, so unguarded synthetic clicks missed. Two of my clicks landed on their LinkedIn page in Chrome after Chrome rose above my test form. The click point was in a post image. One test form also stayed open after a run, because closing it by window title failed for a borderless form. The person clicked it seven times before I closed it. After that, every click required `WindowFromPoint` to return my button first, the form became topmost, and I closed forms by process id.
7. **Top center collides with app title bars.** On Windows, top center is the tab strip of a maximized browser. The log shows the person's cursor crossing the notch again and again, and the peek opening over their Chrome tabs. While the cursor is inside the closed tab, the tab takes clicks that the tab strip would get.
8. **Chord armed again after a cancel.** Fixed and verified (see Hold-to-talk).
9. **Not tested.** More than one monitor, mixed DPI, DPI changes at runtime, physical keys, Alt+Tab, `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`, overlay creation latency, and memory with one overlay webview per monitor on several monitors.

## What I would change

1. **Budget definition.** Measure Windows memory as the private working set of the whole tree (35 to 80 MB here), or as private bytes (100 to 165 MB). The summed working set (287 to 437 MB) counts shared Chromium DLL pages up to seven times. If the 180 MB budget must use the summed working set, a WebView2 shell cannot meet it.
2. **Resting eyes.** An idle notch must not run CSS transitions. Draw the resting eyes with the same native DirectComposition path as overlay (b), or make the blink much rarer. Measure again with blinks on; the target is under 0.5%.
3. **Native overlay cost.** Do not redraw a full-screen swap chain at 60 fps. Put the pointer and the ring in small DirectComposition visuals and animate their offsets, so the compositor moves them. Stop presenting when nothing moves. Then measure against the 9.2% here.
4. **WebView2 settings.** Call `SetMemoryUsageTargetLevel(LOW)` whenever the notch is closed. Test `--disable-gpu` for the notch window only. It cut private bytes by about 60 MB and kept the overlay at 60 fps, but it moves work onto the CPU.
5. **Text scaling.** Size every webview window and every hit rectangle from the page's `devicePixelRatio`.
6. **Placement.** Decide ui-spec section 10.3 with the tab-strip collision in mind: a smaller tab, a hover delay that ignores fast passes, or a different edge.
7. **Next tests.** Run on two monitors with mixed DPI, with physical keys, and on an idle machine.

## Cleanup on win-pc

- Deleted the scheduled tasks `PerrySpikeApp` and `PerrySpikeUser`. `schtasks /query` shows no task with that prefix.
- No `perry-shell-spike.exe`, Notepad, test-form or helper process is left.
- Deleted the WebView2 profile that the spike created: `C:\Users\mukes\AppData\Local\dev.perry.shellspike`.
- Kept `D:\perry-port-shell-spike` (1.2 GB: source, `target`, logs, the last clean crops) so that the spike can run again. Delete it when it is no longer needed.
