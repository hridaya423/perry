# Audit D: P2 (windows, displays, capture, accessibility, text), P4 (OS services), O1 (overlay)

Date: 2026-11-12. Scope: `desktop/crates/perry-platform/src/{displays,workspace,window_capture,accessibility,text_insertion,clipboard}`, the P4 modules (`notifier`, `login_item`, `url_opener`, `deep_links`, `pdf_text`, `bin/perry-pdf-text.rs`, `code_identity`, `session_monitor`, `focus_mode`, `machine_probe`, `owner_socket`, `updater`), `desktop/crates/perry-core/src/protected_apps.rs` as P2 uses it, and `desktop/crates/perry-overlay`.

I edited no source, test or shared document. I wrote only this report, one line in `progress.md`, my patches (in my scratchpad on the Mac) and mutation evidence under `build/evidence/mutations/audit-d/`. Every mutation run went through `desktop/scripts/test-on-pc.sh --mutate`. I made no build on the Mac and no workspace copy on the PC, and opened no window there. Reference renders were compared by opening the PNGs. One independent model of the Swift glow (a 40-line PIL script, no build) is in "Overlay".

## Counts

| Item | Count |
|---|---|
| `unsafe` blocks, functions and impls read in scope (`accessibility/windows.rs` 21, `session_monitor/windows.rs` 18, `displays/windows.rs` 12, `workspace/windows.rs` 12, `clipboard/windows.rs` 9, `login_item/windows.rs` 9, `owner_socket.rs` 9, `window_capture/windows.rs` 6, `text_insertion/windows.rs` 5, `machine_probe/windows.rs` 4, `code_identity/windows.rs` 2, `url_opener.rs` 1, `focus_mode.rs` 1) | 109 |
| `unsafe` uses flagged | 3 (findings 4, 13, 15) |
| Swift tests mapped to P2 or P4 in `desktop/parity/app-tests.tsv` | 0 (see "Test fidelity") |
| Swift tests mapped to O1 or PerryOverlay, compared with their Rust twin | 50 of 50, all present, none with fewer assertions |
| Weakened twins | 0 |
| Protected-app entries checked against public vendor sources | 15 apps, 38 identifiers |
| Overlay renders opened and compared | 21 (eyes 12, notch shape 2, character sheet 1, guide ring 2, plus the guide-ring crop and 3 reference images) |
| Mutation patches | 17 written, 11 run (Windows): 0 caught, 11 missed; 6 not run |
| Findings | High 3, Medium 9, Low 9 |

## Findings, most severe first

| # | Sev | What | Where (Swift / Rust) | Evidence | What a fix must prove |
|---|---|---|---|---|---|
| 1 | High | **Updater accepts an older signed package under a newer feed version.** The Ed25519 signature covers only the package's SHA-256. The version, package ID, channel and system come from the unsigned feed. A feed or host attacker lists `Version: 99.0.0` with `FileName` set to a genuine, older, signed `Perry-1.0.0-full.nupkg`. Velopack picks the highest feed version (`velopack-1.2.161/src/manager.rs:308-330`) and `SignedSource` verifies the old file's signature. The port never compares the package's own manifest version with the feed or the installed version, so the install rolls back to a vulnerable build. The same hole lets a beta-channel or other-system package signed by the same key be applied. | Swift `App/UpdateNoticeController.swift:74-81` (Sparkle checks the extracted bundle's version on install). Rust `perry-platform/src/updater.rs:84-86`, `:111-153`, `:235-247` | Code reading of `updater.rs` and Velopack 1.2.161 `manager.rs:293-330`, `:405-470`. No test offers a feed version that differs from the package's version (`tests/updater_tests.rs:160-170` only offers older feed versions). | A test where the feed says 99.0.0 and points at a signed 1.0.0 package, and the update is refused before apply. Either sign `(package id, version, channel, system, digest)`, or read the downloaded bundle's manifest after the signature check and require id equal to the installed id and version equal to the feed version and greater than the installed version. |
| 2 | High | **Windows UI Automation checks one element and acts on another.** `readable_foreground()` runs the protected check on the caller's thread (`accessibility/windows.rs:415-418`, `:432`). The job then calls `GetFocusedElement` again on the UIA thread, at whatever time it runs (`:159-173`, `:137-156`). `Worker::run` gives up after 3 s, but the job stays queued and still runs later (`:79-91`). A `SetValue` that timed out can land after `insert` has fallen back to paste, which types the text twice. It can also land in whatever has focus by then, including a protected app's non-password field. Reads have the same gap. | Swift `App/Voice/DictationInsertion.swift` (no protected check at all) / Rust `accessibility/windows.rs:79-91`, `:415-435`; `text_insertion/windows.rs:179-186` | Code reading. No Windows test runs outside the unrun live suite; see mutations d01, d03. | Check protection inside the job, against the focused element's own `CurrentProcessId` and its top-level window. Drop a job whose caller has timed out (carry a deadline into the job). Add a test with a fake UIA worker that delays past the timeout and asserts no late write. |
| 3 | High | **Windows `elements_at` and `app_menu` check the wrong window.** Both run the protected check on the first window of the process in z-order (`accessibility/windows.rs:481-485`, `:492-496`), then hit-test or read any window of that process. Credential Manager has no executable of its own. It is a Control Panel window of `explorer.exe`, matched only by title (`perry-core/src/protected_apps.rs:86-87`). With a File Explorer window in front of it, the check passes on "Documents" and the read returns Credential Manager's elements. Linux does this right: it checks the frame under the point (`accessibility/linux.rs:265-277`). | Swift `App/Talk/LocalTalkObserver.swift:122` / Rust `accessibility/windows.rs:480-501` | Code reading; mutation d07 shows no test covers this guard. | Run the check on the top-level window under the point (`WindowFromPoint`, then `GetAncestor(GA_ROOT)`, then `native_window`), and for the menu on the window that is read. Add a live test with two windows of one process, one titled "Credential Manager". |
| 4 | Med | **Windows fails open when identity cannot be read.** `process_image` returns `None` when `OpenProcess` or `QueryFullProcessImageNameW` fails (`workspace/windows.rs:56-67`), including paths longer than its 1,024-unit buffer. The executable becomes `""`, so only class and title are checked (`:156-163`). The cross-process focus guard then checks `app.id == ""` (`accessibility/windows.rs:424-427`). `Focus.is_password` falls back to `false` when the property read fails (`:127`). `checked_focus` passes, and paste or key presses go into the field (`text_insertion/windows.rs:151`, `:190-193`). The value read and write paths fall back to `true` (`:141`, `:163`), so the code already treats this case as unsafe there. | Rust `workspace/windows.rs:56-67`, `:156-163`; `accessibility/windows.rs:127`, `:424-427` | Code reading. | Treat an unreadable executable or password property as protected or secure, and test both with a fake. |
| 5 | Med | **The protected-app wiring exists only in a test file.** `ProtectedCheck` is "wired by the app", but the only wiring is `tests/desktop_support/mod.rs:11-22`. `perry-app` is empty. `SystemAccessibility::start`, `SystemTextInsertion::start` and `SystemWindowCapture::new` accept any closure, including `\|_\| false`. | Rust `workspace.rs:80-90`, `tests/desktop_support/mod.rs:11-22` | grep: no non-test caller builds a `ProtectedCheck`. | One product function (in perry-engine, which can depend on perry-core) that builds the check, used by the composition root, with a test that each `PROTECTED_APPS` id and title is denied through it. |
| 6 | Med | **Protected titles are English only.** Credential Manager (Windows) and GNOME's polkit and keyring prompts (Linux) are matched only by title (`protected_apps.rs:86-93`). On a German system they are titled "Anmeldeinformationsverwaltung" and "Legitimierung erforderlich", so nothing matches. The Mac has the same limit for its keywords, but there every listed app also has a bundle ID. | Swift `Packages/PerryCore/Sources/PerryCore/TrustGuard.swift:81-89` / Rust `perry-core/src/protected_apps.rs:86-93` | Code reading. | Match Credential Manager by a stable identity, such as the shell folder CLSID `{1206F5F1-0569-412C-8FEC-3204630DFB70}` through UIA's `AutomationId`, or its window class plus process. Refuse every GNOME Shell system-modal dialog rather than matching its title. |
| 7 | Med | **Entries the plan asked for are missing.** Plan section 6.3 lists `KeePass.exe`, `KeePassXC.exe` and `org.keepassxc.KeePassXC.desktop`. None is in `PROTECTED_APPS`. The Mac list has no KeePass either, so this is a gap against the plan, not against Swift. See "Protected apps" for each entry's check. | Rust `protected_apps.rs:34-84`; plan `docs/port/phase2-plan.md` 6.3 | Code reading. | Add the entries, with one test per system. |
| 8 | Med | **Every Windows P2 safety path is covered only by the unrun live suite.** No test outside `live_desktop_windows.rs` reaches the UIA, WGC or Win32 insertion code, and that suite has never run (`docs/port/status.md:114`). Results are in "Mutations". | Rust `accessibility/windows.rs`, `window_capture/windows.rs`, `text_insertion/windows.rs` | Mutation runs d01 to d11. | Run `live/desktop-windows.sh` in an owner-approved window, with these patches applied one at a time. Then move the decision logic (password, cross-process, recheck, UIPI) behind a seam a unit test can drive. |
| 9 | Med | **Wayland gives silently wrong geometry.** On Wayland, AT-SPI frame extents have no global origin: GTK and Qt report window-relative or zero positions. `wayland_windows` uses them as screen frames (`workspace/linux.rs:76-98`). So `window_at` returns the wrong window, and `elements_at` picks a frame and hit-tests with screen coordinates (`accessibility/linux.rs:265-271`), which gives the wrong element or none. A rotated output gets the wrong scale: the mode width is pre-transform, the logical width post-transform (`displays/linux.rs:31-35`). For a 2560x1440 panel turned portrait the scale is 2560/1440 = 1.78 instead of 1.0. | Rust `workspace/linux.rs:76-98`, `accessibility/linux.rs:259-277`, `displays/linux.rs:26-45` | Code reading; no Wayland test exists (`status.md:125`). | On Wayland, have `window_at` and `elements_at` return `NotAvailable` unless the point is relative to the active window. Divide the mode by the output transform. Run one live GNOME and one live KDE session. |
| 10 | Med | **Linux insertion checks focus before the modifier wait, not after.** `insert` runs `checked_focus` (`text_insertion/linux.rs:146`). `paste` then waits up to 1 s for modifiers (`:113-120`) and sends Ctrl+V without checking again. Windows waits first and checks after (`text_insertion/windows.rs:188-189`). | Rust `text_insertion/linux.rs:112-148` | Code reading. | Check after the wait. Add a test that moves focus during the wait. |
| 11 | Med | **Code identity trusts a display name, with no revocation check.** `signer` returns the leaf's `CERT_NAME_SIMPLE_DISPLAY_TYPE` (`code_identity/windows.rs:50-57`) with `WTD_REVOKE_NONE` (`:71`). Any CA-trusted code-signing certificate whose CN reads "Anthropic, PBC" passes `verify::claude`. The Mac pins Apple's team identifier, which only Apple issues. | Swift `App/RuntimeExecutableVerifier.swift:70-73` / Rust `code_identity/windows.rs:50-85` | Code reading. | Pin the signer certificate's issuer and subject public key, or the thumbprint per release, and check revocation. Test with a self-signed certificate that has the same CN. |
| 12 | Med | **Updater hardening.** (a) No production caller sets the public key, so where it lives is undecided (`updater.rs:48-64`). On the Mac it sits in the code-signed `Info.plist`. (b) Velopack's `ureq` agent has no timeout and follows up to 10 redirects with `https_only` off (`velopack download.rs:95-105`, `ureq-3.5.1 config.rs:1069-1075`). A slow host can hang `check` in `spawn_blocking` forever, and an https feed that redirects to http is fetched in clear. (c) One signature gate only: the new `Perry.exe` inside the package is never checked for Authenticode. Details in "Updater threat model". | Rust `updater.rs:48-64`, `:188-190` | Code reading of Velopack 1.2.161 and ureq 3.5.1. | A compile-time key constant in the signed binary, with a test that `VelopackUpdater::new` takes no key at run time. An agent with `https_only(true)` and a timeout through `HttpSource::new_with_options`. An Authenticode signer check of the extracted executable before apply. |
| 13 | Low | `integrity_of` reads `TOKEN_MANDATORY_LABEL` through a `Vec<u8>`, whose alignment is 1, then takes a reference (`text_insertion/windows.rs:39-44`). That is undefined behavior in principle; it works because the allocator aligns to 16. `owner_socket.rs:190` does it right with a `Vec<u64>`. | Rust `text_insertion/windows.rs:31-48` | Code reading. | Use a `u64` buffer, as `owner_socket.rs` does. |
| 14 | Low | **PDF stall: no cause in the code; the helper hides what happened.** See "PDF helper". Its stderr goes to `io::sink` (`pdf_text.rs:79-81`), and the error does not say whether any byte or line arrived. | Rust `pdf_text.rs:66-116` | Logs `pc-tests/20261112-125948/windows.log:4423`, `20261112-141921/windows.log:4429`. | Keep the last stderr line and the time to the first byte in the error. Rerun the live test while a Linux build loads D:. |
| 15 | Low | `OpenClipboard(None)` followed by `EmptyClipboard` (`clipboard/windows.rs:32`, `:130`, `:143`). Microsoft documents that `EmptyClipboard` then sets the owner to NULL and `SetClipboardData` fails. It works in many programs in practice, but the clipboard live test that would show it has never run. | Rust `clipboard/windows.rs:26-38` | Code reading; `status.md:114`. | The live clipboard and paste tests pass on Windows, or a hidden message-only owner window. |
| 16 | Low | `status.md:186` says PDF text has "no [Page N] markers". Both Swift (`App/Tools/DocumentTools.swift:82`) and Rust (`pdf_text.rs:20-28`) add them, and the live test asserts them (`tests/services_support/mod.rs:75`). | doc | grep. | Correct the line. |
| 17 | Low | The display list's `Text` item has no font design. Swift draws captions in SF Rounded (`CaptionLayer.swift:97`). Rust's `DisplayItem::Text` carries size and weight only (`perry-platform/src/overlay.rs:35`), so O2 and O3 cannot reproduce it. | Swift `CaptionLayer.swift:97` / Rust `caption_layer.rs:206` | Code reading. | Add a design field, or record the difference in `DIVERGENCES`. |
| 19 | Low | `SystemSessionMonitor` never calls `WTSUnRegisterSessionNotification` or `UnregisterPowerSettingNotification` before `DestroyWindow` (`session_monitor/windows.rs`, run loop end). Microsoft requires the first. The leak is small. | Rust `session_monitor/windows.rs` | Code reading. | Unregister both. |
| 20 | Low | `ring` 0.17 is used for Ed25519 (`perry-platform/Cargo.toml:25`, `updater.rs:85`). It is not on the approved list, and the owner has not approved it. | Cargo.toml | grep. | Owner approval, or `ed25519-dalek` once approved. |
| 21 | Low | Windows `DeepLinks::unregister` deletes `HKCU\Software\Classes\<scheme>` whoever registered it (`deep_links.rs:112`, `:124`). Only `valid_scheme` guards it, so `unregister("https")` would delete a user override. | Rust `deep_links.rs:79-85`, `:109-125` | Code reading. | Delete only when the key's command names Perry's executable. |
| 22 | Low | A suspended packaged app's frame has no `CoreWindow` child, so `native_window` identifies it as `ApplicationFrameHost.exe` (`workspace/windows.rs:124-133`, `:158-163`). A Store-packaged password manager (LastPass for Desktop is one) would read as unprotected while minimized. Mutation d09 removes the lookup entirely. | Rust `workspace/windows.rs:123-163` | Code reading. | Use `GetApplicationUserModelId` or the package family name of the frame's app; test with a Store app. |

## Updater threat model

Mac: Sparkle 2 at revision `b6496a74` (`project.yml:16-18`), feed and key from `Info.plist` (`SUFeedURL`, `SUPublicEDKey`, base64), sealed by the app's Developer ID signature. Port: Velopack 1.2.161 with `SignedSource` (`updater.rs:101-154`), key passed in as 64 hex digits by an as-yet-unwritten caller.

| Attacker controls | Mac (Sparkle) | Port (Velopack + Ed25519) | Port weaker? |
|---|---|---|---|
| Network only (no TLS break) | Nothing: https feed, EdDSA over the archive. | Nothing, unless the feed host ever redirects to http: `ureq` follows it (`https_only` off), so feed content (version, notes) becomes writable. Packages still need the signature. | Slightly (redirect downgrade, no timeout). |
| Download host, not the feed | Can withhold or slow downloads. Swapped bytes fail EdDSA. | The same. Swapped bytes fail the signature (`updater.rs:135-142`). The `.sig` is fetched from the same host with no size limit (`:130-133`). No HTTP timeout, so a slow host stalls `download` forever. | Slightly (stall). |
| Feed (and so names and versions) | Can offer any signed archive. Sparkle refuses an extracted bundle whose version is lower than the host's (Sparkle's `SUDowngradeError`; not exercised in this audit), and with Developer ID it requires the same team. Release notes are attacker text. | **Can roll back** to any older signed package, or install a beta or other-system package signed by the same key (finding 1). `AllowVersionDowngrade: false` compares only the feed's own version strings (`velopack manager.rs:308-341`). Deltas are dropped (`updater.rs:114`); names must be plain (`:74-80`, `:124-126`). Release notes are attacker text, as on the Mac. | **Yes.** |
| Signing key leaks | EdDSA alone is not enough: Developer ID code signing and notarization still gate a new app. | The key is the only gate: the extracted `Perry.exe` and `Update.exe` (Velopack extracts `Squirrel.exe` from the package, `manager.rs:465-470`) are not checked for Authenticode. | **Yes.** |
| Same-user local process | Can replace the app anyway. | The same. There is a window between `verify_downloaded` (`updater.rs:311`) and `Update.exe apply` reading the file after Perry exits. Same-user only. | No. |

Other checks: downgrade by feed version is refused (`updater_tests.rs:160-170`, mutation `update-downgrades` caught). Deltas are refused (`update-deltas` caught). Feed names with `/`, `\`, `..`, a scheme or a drive are refused (`plain_file_name`, `update-odd-names` caught). The feed must be https with a host and no credentials (`updater.rs:48-64`). `run_startup_hooks` turns off Velopack's auto-apply (`:70-72`), so a package dropped into `packages/` is not applied at start. Where the public key lives: nowhere yet; only tests construct `UpdateFeed` (`tests/live_services_windows.rs:172`). Signature crate: `ring` 0.17 (`ring::signature::ED25519`, `updater.rs:85`), not owner-approved (finding 20).

## PDF helper (the 30 s Windows stall)

Both failures came from the first `reader.text` of the run, on a three-page document, right after `cargo` rebuilt `perry-pdf-text.exe` (`Compiling perry-platform` just before, `20261112-141921/windows.log`). The test failed at 31.9 s against its 30 s limit, so neither exit nor end of output came within 30 s.

What the code rules out:
- A full pipe nobody drains. Stdout is read on its own thread from launch (`pdf_text.rs:82-86`), stderr is drained to a sink (`:79-81`), stdin is `null` (`child_process.rs:398`).
- A wait before read. The loop polls `try_wait` and the reader together (`:89-103`). An output that closed without an exit gives a different message ("stopped printing but did not exit").
- Handle inheritance. `std::process::Command` holds its spawn lock while the child's inheritable pipe ends exist (Rust std on Windows), and the live test runs with `--test-threads=1`. No other code in that process creates inheritable handles.
- The job object. The child starts suspended, joins a fresh job and is resumed with `NtResumeProcess`, whose failure is checked (`child_process.rs:401-417`, `:357-364`).

What remains is the wall clock from `CreateProcess` to pdfium's first output. It includes the image load of a freshly linked, unsigned debug exe and of `pdfium.dll` from `D:\perry-desktop\pdfium`, and Defender's first scan of a new file hash. Both stalls happened while Linux was running on the same PC, and the WSL image lives on the same spinning, nearly full D: disk (`desktop/AGENTS.md`, "Disk"). The code supports no deadlock, so I report no code cause. The status note's timings (0.4 to 1.6 s) were not taken with D: under a WSL build. What a fix must prove is in finding 14. In the product, the 20 s limit includes process start, so a first read after an update could fail the same way.

## Overlay comparison

Reference `docs/port/ui-reference/overlay.guide-highlight.png` (960x540, a video frame scaled to about 0.63 px per point) against `build/evidence/overlay/guide-ring@2x.png`.

**The guide glow's steps are in the Swift view, not in the raster.** `PerryControlGlowView` (`Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:183-223`) draws five separate rounded-rect strokes, 5, 4, 3, 2 and 1 pt wide, at insets 0, 5, 10, 15 and 20 pt, with opacities 0.55 to 0.08 and a blur of only 0.45 to 0.9 pt. The rings are 5 pt apart and the blur is under 1 pt, so the Swift code itself draws stepped rings 25 pt deep into the frame. `ink_layer.rs:25-53` reproduces it exactly: same insets, widths, corner rule `radius - inset * 0.35` less the inset and half width, same blur (as a Gaussian sigma) and same opacity. The tiny-skia raster's three-box blur matches a Gaussian at sigma 1.8 px (`raster.rs:43-54`, sizes 3, 3, 5).

Why the pictures differ:
1. The evidence scene (`examples/overlay_evidence.rs:324-343`) fills the target with a saturated navy tile (`0x2B3A8C`) and frames the glow at tile plus 6 pt. So 19 of the glow's 25 pt fall on navy, where every ring stands out. On the Mac, the target is System Settings' "Dark" option, whose light grey selection background takes most of the rings.
2. The reference is a compressed video frame at a third of the render's pixel density, which smooths 5 pt steps of about 3 px.
3. The reference shows a ring there too: across the thumbnail at y 345, pixel x 730 is `(184,180,236)` between `(77,71,150)` and `(146,141,197)`, a light stripe on the dark thumbnail.

I checked this with an independent model of the Swift view drawn with PIL from `InkLayer.swift:183-223` alone, over a light and a dark target, at 2x and at the reference's scale (my scratchpad `img/sim-sheet.png`). Over the dark target it shows the same stepped rectangles as the Rust render. Over the light target at reference scale it reads as one soft band, like the reference. The band pixels agree too: the reference's outer band runs `(170,210,190)` to `(209,219,227)`, the Rust render's `(179,212,196)` to `(210,224,214)`.

So the "known defect" is not a port defect, and a fix in the display list or raster would make the port differ from the Mac. A correct fix is one of:
- **Keep parity** (recommended). Change the evidence scene to draw the target as the Mac has it (a light selection background with the thumbnail inset), and compare at the reference's scale.
- **The owner wants one smooth band on every system.** Then change the Swift view too: replace the five strokes with one stroke of 25 pt, a linear alpha ramp (or one shadow of about sigma 8 pt clipped to the frame), and record it as a product change. Either way, `the_glow_pulses_four_times_then_holds` and an ink render test should pin the chosen look.

Other differences, each checked by eye:

| Item | Mac reference or Swift | Port render | Verdict |
|---|---|---|---|
| Step label chip | The reference shows a black chip, "Dark", below the tile. `ui-spec.md:558` attributes it to `InkLayer.swift:97-105`, the circle-select label (black at 0.72). The guide glow's label is `PerryCaptionBubble` (`InkLayer.swift:21-23`): white, black text, radius 7, shadow 0.22 r8 y2. | White bubble below the tile with a soft shadow, as the Swift code says (`caption_layer.rs:193-208`). | The port follows the code. The reference's black chip matches neither Perry view; it is most likely macOS's own tooltip. `ui-spec.md:558` is wrong. |
| Caption font | SF Rounded semibold 11 (`CaptionLayer.swift:97`) | No design in `Text` | Finding 17. |
| Notch shape, open (`notch-shape-open@2x.png` vs `notch.task-running.png`) | Concave top flares, rounded bottom corners, black to near-black gradient, faint shadow | Same shapes and gradient. The shadow looks heavier on the grey test backdrop. Values match Swift (0.45 r18 y8 and 0.35 r2 y1, `NotchShape.swift:51-52`; `notch_shape.rs:55-56`). | Matches. Swift stacks the second shadow on the first; the port draws both from the shape. No visible difference. |
| Notch gradient | SwiftUI gradient | 1 pt bands (`notch_shape.rs:59-69`), about 200 fills per notch frame | No visible banding at 2x. It costs display-list size, which O2 and O3 should know. |
| Eyes, notch (6 moods) | `NotchEyes.swift:196`, `:226`, `:237` colors and glow | White pills; listening mint with glow; needs-you amber; asleep grey dashes; hover swells with a shadow | Matches the Swift values. No Mac image of the eyes exists in `ui-reference/` to compare pixels. |
| Eyes, pill, resting | (pill shows only when not resting) | Empty image | Expected, not a defect. |
| Character moods (8) | No Mac image per mood in `ui-reference/`; the parked companion in `overlay.guide-highlight.png` | Mint drop, black outline, white rim, mood badges | The parked companion matches the reference's shape and outline. The moods cannot be checked against a Mac image. |
| Ink marks, ghost cursor, selection | No Mac reference image | Renders look sound | Not comparable; `ui-spec` section 11.4 says these captures are still missing. |

## Wayland, as the code stands

"Silent" means the call returns a plausible answer that is wrong. KDE is Plasma 6 with KWin; wlroots means Sway, Hyprland and labwc.

| Area | GNOME (Mutter) | KDE (KWin) | wlroots | Code |
|---|---|---|---|---|
| Displays list | Works (`wl_output` with `xdg_output`) | Works | Works | `displays/linux.rs:26-45` |
| Display scale on a rotated output | **Silently wrong** (pre-transform mode over post-transform width) | **Silently wrong** | **Silently wrong** | `:31-35` |
| `visible_frame` | Equals `frame`; panels ignored (recorded) | Same | Same | `:41` |
| Display change events | Works (sctk) | Works | Works | `:130` |
| Frontmost app | Works through AT-SPI `ACTIVE` | Works | Works for GTK and Qt apps; apps without AT-SPI are invisible | `workspace/linux.rs:139-141` |
| Window list and z-order | Only active or not; frames **silently wrong** (no global origin) | Same | Same | `:76-98` |
| `window_at` | **Silently wrong** | **Silently wrong** | **Silently wrong** | `:156-158` |
| `activate` | Refused (`NotAvailable`) | Refused | Refused | `:163-165` |
| Focused element, value, set value | Works over AT-SPI. GTK 4 `EditableText` coverage is unverified. | Works | Works where the toolkit exposes AT-SPI | `accessibility/linux.rs:175-209` |
| `elements_at` | **Silently wrong** (frame chosen by extents; screen-coordinate hit test) | Same | Same | `:259-277` |
| App menu | Works where apps export AT-SPI menus | Works | Works | `:224-257` |
| App change events | AT-SPI poll | Same | Same | `watch_atspi` |
| Protected-app check | AT-SPI application name only; X11 ids are not merged for Xwayland apps | Same | Same | `accessibility/linux.rs:78-90` |
| Window capture | Refused (`NotAvailable`); the portal handshake exists, but PipeWire frames need the unapproved `pipewire` crate | Same | Same; `xdg-desktop-portal-wlr` offers monitor capture only | `window_capture/linux.rs:92-99` |
| Future capture over ScreenCast | A monitor stream includes protected windows, so refusal before capture is impossible. Only cropping after capture is possible, as the Mac does. | Same | Same | `portal.rs:22-25` (`MONITOR_SOURCE`) |
| Text insertion | AT-SPI `EditableText` only; otherwise refused | Same | Same | `text_insertion/linux.rs:138-149` |
| Clipboard | X11 `CLIPBOARD` through Xwayland (Mutter bridges it to Wayland apps) | Through Xwayland; bridging unverified | Fails without Xwayland (`DISPLAY` unset) | `clipboard/linux.rs:205-215` |
| Notifications with buttons | Works | Works | Needs a daemon with actions (mako has no clickable buttons by default) | `notifier/linux.rs` |
| Focus mode (quiet) | `show-banners` | `Inhibited` property | dunst and mako expose no `Inhibited`, so it reads **silently "not quiet"** | `focus_mode.rs:60-85` |
| Settings pages | `gnome-control-center` | `systemsettings` | `NotAvailable` | `url_opener.rs:69-80` |
| Calendar | EDS | `NotAvailable` (no Akonadi) | `NotAvailable` | `calendar/eds.rs:122` |
| Session monitor | logind | logind | logind | `session_monitor/linux.rs` |

Outside this scope, for context: hotkeys use the GlobalShortcuts portal, which `xdg-desktop-portal-wlr` does not implement (Hyprland's portal does). The overlay has no layer-shell on GNOME (O3, plan decision 4).

## Protected apps

`perry-core/src/protected_apps.rs:34-93`. Checked against public sources. Matching keeps every identifier a window has (`workspace/x11.rs:306-333`), so one correct identifier is enough.

| App | Windows | Check | Linux | Check |
|---|---|---|---|---|
| Keychain / Seahorse | none | Right; Credential Manager is title-only (finding 6) | `org.gnome.seahorse.Application(.desktop)`, `org.gnome.Seahorse`, `seahorse` | Confirmed (GNOME, Debian). The old `seahorse.desktop` ID is missing, but WM_CLASS `seahorse` covers it. |
| 1Password 8 | `1Password.exe` | Confirmed | `1password.desktop`, `1password`, `com.onepassword.OnePassword` | The deb and rpm desktop file and WM_CLASS are confirmed. There is an official snap, `1password` ([Snapcraft](https://snapcraft.io/1password)); its desktop ID `1password_1password.desktop` is not listed, but WM_CLASS and `comm` `1password` cover it. The Flatpak ID is community-made. |
| LastPass | `lastpass*` | **Unconfirmed.** LastPass for Desktop ships through the Microsoft Store (package `LastPass.LastPass_…_sbg7naapqq8fj`) and the Universal Windows Installer, whose processes include `nplastpass.exe` and `LastPassBroker.exe` ([LastPass community](https://community.lastpass.com/discussion/2145/meet-your-new-lastpass-for-windows-desktop-app), [Advanced Uninstaller](https://www.advanceduninstaller.com/LastPass-0cb7229dcbadbd7975fabf3cc6ac66dc-application.htm)). No source names the desktop app's window process. As a Store app it may also hit finding 22. | none | Right; no Linux app. |
| Bitwarden | `Bitwarden.exe` | Confirmed | `bitwarden(.desktop)`, `com.bitwarden.desktop(.desktop)`, `bitwarden_bitwarden(.desktop)` | Confirmed (deb, Flathub, snap) |
| Dashlane | none | Right; the Windows app was retired in 2022 | none | Right |
| Keeper | `keeperpasswordmanager.exe`, `keeper*` | `keeperpasswordmanager.exe` is consistent with Keeper's MSI folder `keeperpasswordmanager` ([Keeper docs](https://docs.keeper.io/enterprise-guide/deploying-keeper-to-end-users/desktop-application)) and Chocolatey's launch target ([Chocolatey](https://community.chocolatey.org/packages/keeper)). The current MSIX build (`winget KeeperSecurity.KeeperDesktop`) is **unconfirmed**; `keeper*` would cover it. | `keeper*` | The snap `keepersecurity` exists. Its WM_CLASS and desktop ID are **unconfirmed**; `keeper*` covers a desktop ID `keepersecurity_…` and an Electron WM_CLASS `Keeper Password Manager`. |
| Windows credential prompt | `CredentialUIBroker.exe` | Confirmed | | |
| UAC | `consent.exe` | Confirmed; secure desktop, unreadable anyway | | |
| Windows Security | `SecHealthUI.exe` | Confirmed | | |
| KWalletManager | | | `org.kde.kwalletmanager(.desktop)`, `org.kde.kwalletmanager5(.desktop)`, `kwalletmanager5`, `kwalletmanager5-kwalletd.desktop`, `kwalletd5`, `kwalletd6` | KF6 and KF5 IDs match the Arch and Debian file lists cited in `guide-platform.md` |
| gcr prompter | | | `gcr-prompter(.desktop)` | Right for gcr 3. On GNOME Shell the keyring prompt is drawn by the shell itself, so only the title matches (finding 6). |
| polkit KDE agent | | | `org.kde.polkit-kde-authentication-agent-1(.desktop)`, `polkit-kde-authentication-agent-1(.desktop)` | Confirmed |
| KeePass, KeePassXC | missing | Finding 7 | missing | Finding 7 |

Refusal order, path by path:
- Capture is refused before any pixel is read: Windows `window_capture/windows.rs:159-175`, X11 `window_capture/linux.rs:24-26`.
- Insertion checks password, protected app and target before any write, on Windows (`text_insertion/windows.rs:137-158`) and Linux (`text_insertion/linux.rs:79-95`).
- Password fields are refused on reads and writes on both systems (`accessibility/windows.rs:141`, `:163`; `accessibility/linux.rs:192-205`).
- The exceptions: findings 2 and 3 (Windows checks one window or element and uses another), finding 4 (fail-open on unreadable facts) and finding 10 (Linux checks before the wait). The Mac has no secure-field or protected check in dictation at all, so the port is stricter where it works.

## Test fidelity

- `desktop/parity/app-tests.tsv` maps no AppTests row to P2 or P4. The Swift counterparts are OS wrappers without tests, or their tests belong to other packages: `UpdateNoticeControllerTests` to E15 (not started), `SystemCalendarTests` to E13, `RuntimeExecutableVerifierTests` to E2, `MachineProfileTests` to E12. `UpdateNoticeControllerTests.testUpdaterConfigurationRequiresHTTPSAndAnEdDSAPublicKey` has an equivalent in `updater.rs:327-336`. It uses hex where Swift uses base64, so the key format differs from Sparkle's, and nothing records that.
- O1: 50 Swift tests (40 PerryOverlay, 10 NotchEyes, NotchLayout and NotchShape). A script matched each to its Rust twin by name and compared assertion counts; none is missing and none has fewer. I read `InkRenderTests` side by side. The Rust times look longer (1.8 s against 1.5 s), but Rust's `run_until` takes an absolute time, and Swift waits 0.3 s at show plus 1.5 s, so they match.

## Mutations

17 patches, one guard each, none of them among P2's 23, P4's 16 Linux and 21 Windows, or O1's 24. The patches are in my scratchpad and copied to `build/evidence/mutations/audit-d/patches/`.

Run 1 (Windows only, `PERRY_PC_SYSTEMS=windows`, targets `lib desktop_protection_tests desktop_rules_tests desktop_divergences_tests os_services_divergences_tests`): `build/evidence/pc-tests/20261112-155846-perry-platform-mutate/`, table copied to `build/evidence/mutations/audit-d/run1-windows-p2.md`. Every named target passed on the unmutated code first. All 11 breaks were missed: no test outside the unrun `live_desktop_windows.rs` reaches these paths (finding 8). `live_` tests are `#[ignore]`d, so `--mutate` cannot run them.

Runs 2 (d12 to d14, both systems) and 3 (o01 to o03, Windows) were queued behind other runs when the owner asked for the PC queue to be freed. I stopped both before they built anything: on the PC, only processes whose command lines carry my run IDs (`20261112-165758-perry-platform-mutate-73739`, `20261112-165816-perry-overlay-mutate-74135`), by PID; nothing else. Run 3 had just taken the Windows lock as I stopped it. Its holder pid is dead, so the next run breaks that lock at once (`pc-run.sh` `lock_is_stale`). These six are "not run".

| ID | Broken check | Where | Result |
|---|---|---|---|
| d01 | Windows `focus()` cross-process protected check removed | `accessibility/windows.rs:424-427` | MISSED (Windows) |
| d02 | Windows value read of a password field allowed | `accessibility/windows.rs:141-143` | MISSED (Windows) |
| d03 | Windows `SetValue` into a password field allowed | `accessibility/windows.rs:163-165` | MISSED (Windows) |
| d04 | Windows capture skips the protected check | `window_capture/windows.rs:164` | MISSED (Windows) |
| d05 | Windows insertion into a password field allowed | `text_insertion/windows.rs:151-153` | MISSED (Windows) |
| d06 | Windows insertion skips the recheck before paste | `text_insertion/windows.rs:189` | MISSED (Windows) |
| d07 | Windows `elements_at` skips the protected check | `accessibility/windows.rs:496` | MISSED (Windows) |
| d08 | Clipboard-history exclusion formats not written | `clipboard/windows.rs:146-148` | MISSED (Windows) |
| d09 | Packaged app behind `ApplicationFrameHost.exe` not resolved | `workspace/windows.rs:158-163` | MISSED (Windows) |
| d10 | UIPI (higher-integrity target) check skipped at the call site | `text_insertion/windows.rs:154` | MISSED (Windows) |
| d11 | Session monitor ignores the initial locked state | `session_monitor/windows.rs` (`SessionState::new`) | MISSED (Windows) |
| d12 | Apply accepts a verification made for another package name | `updater.rs:237-240` | not run |
| d13 | A stale verification survives a new download | `updater.rs:276` | not run |
| d14 | PDF helper's process group is not killed after exit | `pdf_text.rs:104-105` | not run |
| o01 | Guide glow pulses under Reduce Motion | `ink_layer.rs:17-22` | not run |
| o02 | Ink marks animate under Reduce Motion | `ink_layer.rs:57-60` | not run |
| o03 | Caption opacity floor of 0.55 removed | `caption_layer.rs:200` | not run |

Totals: 17 written, 11 run, 0 caught, 11 missed, 6 not run.

## What I could not check

- Live Windows desktop paths (UIA, WGC, insertion, clipboard). They need the PC's logged-in desktop, which is off limits.
- Any Wayland session: none exists on the PC.
- Sparkle's own downgrade check at revision `b6496a74`. The checkout is not on this Mac, and building is not allowed.
- Velopack `Update.exe apply`'s handling of a package whose manifest version differs from the feed. That code is outside the `velopack` crate.
- Mutations d12 to d14 and o01 to o03: not run (PC queue freed on the owner's direction).
- The LastPass and Keeper process names, and Keeper's Linux WM_CLASS, on installed copies.
