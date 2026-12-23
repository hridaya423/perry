# Perry UI specification for the Windows and Linux port

Status: research document, written 2026-11-10 from the source at the working tree of `main` (bf4e7ce plus uncommitted edits) and from real captures.
Audience: agents who rebuild Perry's UI in another toolkit and cannot run the Mac app.
Bar: the port must look and move like the Mac app, or better.

Count: 25 surface sections in section 5, covering 51 surface states. 11 current-build reference images and 1 clip, plus 50 prior-build captures (section 11).

Every value cites `path:line`. Paths are relative to the repo root.
Where this spec and the code disagree, the code wins. Fix this file.

Contents

1. Ground rules and coordinate conventions
2. Design tokens
3. Shared components
4. Window model, layering and click-through
5. Surfaces (25 sections, 51 surface states, IDs in brackets)
6. Motion catalogue
7. Sound cues
8. Keyboard, pointer and focus
9. Accessibility and reduced motion
10. Notch-specific behavior and the no-notch decision
11. Reference captures
12. The website's web rendering of the notch
13. Open questions for the owner

---

## 1. Ground rules and coordinate conventions

- Units are macOS points (pt). On a 2x display 1 pt = 2 px. On Windows use DIPs at 100% scaling, on Linux logical pixels.
- The notch UI is always dark. Every notch panel forces `darkAqua` (`App/PerryPanel.swift:25`) and the root view forces `.preferredColorScheme(.dark)` (`App/CompactConversationView.swift:79-80`). Use the **dark** column of every token for notch surfaces. The light column is kept for parity only (`DESIGN.md`, "Visual language").
- System font is SF Pro. "Serif" means the system serif (New York). "Rounded" means SF Pro Rounded. See section 2.2 for port substitutes.
- SF Symbols are named by their system name (for example `chevron.left`). Section 2.8 lists every symbol with a suggested replacement.
- Springs are SwiftUI `spring(response:dampingFraction:)`. Section 6.1 gives the conversion to stiffness and damping.

---

## 2. Design tokens

### 2.1 Colors (`App/PerryTheme.swift:7-25`)

Each color resolves per appearance: dark when the appearance best-matches `darkAqua` (`App/PerryTheme.swift:31-38`). All are sRGB, alpha 1.

| Token | Light | Dark (notch) | Source |
|---|---|---|---|
| canvas | #F5F3EE | #1B1B1A | `App/PerryTheme.swift:7` |
| surface | #FFFEFA | #252524 | `App/PerryTheme.swift:8` |
| chip | #EDEAE3 | #30302E | `App/PerryTheme.swift:9` |
| text | #202420 | #F5F2EA | `App/PerryTheme.swift:10` |
| textSecondary | #666D66 | #A6A59F | `App/PerryTheme.swift:11` |
| textTertiary | #6E736E | #8B8A85 | `App/PerryTheme.swift:12` |
| icon | #4A504A | #D2D0C9 | `App/PerryTheme.swift:13` |
| subtleSeparator | #DCDDD5 | #343432 | `App/PerryTheme.swift:15` |
| primaryAction | #202420 | #F5F2EA | `App/PerryTheme.swift:16` |
| onPrimaryAction | #FFFEFA | #0C0D0E | `App/PerryTheme.swift:17` |
| crown | #000000 | #000000 | `App/PerryTheme.swift:18` |
| veil(a) | white at alpha a | white at alpha a | `App/PerryTheme.swift:19` |
| eye | #F4F1E8 | #F4F1E8 | `App/PerryTheme.swift:20` |
| accent (sage, guide ink) | #3C7765 | #9CCBB6 | `App/PerryTheme.swift:21`, `Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:5` |
| onAccent | #FFFEFA | #0C0D0E | `App/PerryTheme.swift:22` |
| success | = accent | = accent | `App/PerryTheme.swift:23` |
| caution | #A05A00 | #FF9F0A | `App/PerryTheme.swift:24` |
| danger | #D70015 | #FF6B63 | `App/PerryTheme.swift:25` |

Veil alphas used across the app: 0.05 hover, 0.06 secondary fill, 0.08 row hover, 0.09 user bubble, 0.1 selected or pressed, 0.12 pressed choice, 0.14 switch and slider track, 0.16 notch rim. Each use is cited where it appears.

Tile tints (`App/IconViews.swift:21-26`), sRGB components 0 to 1:

| Tint | RGB | Hex |
|---|---|---|
| blue | 0.55, 0.71, 1.0 | #8CB5FF |
| peach | 1.0, 0.76, 0.48 | #FFC27A |
| lilac | 0.79, 0.65, 1.0 | #C9A6FF |
| pink | 1.0, 0.62, 0.72 | #FF9EB8 |
| teal | 0.44, 0.84, 0.88 | #70D6E0 |

Overlay colors (`Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:5-18`):

| Token | Value |
|---|---|
| accent | #9CCBB6 |
| ink | white 0.16 (#292929) |
| selection (circle-to-ask trail) | 0.86, 0.28, 0.24 (#DB473D) |
| amber | 0.96, 0.62, 0.04 (#F59E0A) |
| labelForeground | white |
| labelBackground | black at 0.72 |
| captionSurface | white |
| captionText | black |
| shadow | black at 0.22 |

Character colors (`Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift:329-331`): sage = overlay accent #9CCBB6, carbon 0.047, 0.051, 0.055 (#0C0D0E), amber 0.98, 0.70, 0.20 (#FAB333).

System colors used directly: status pill recording dot `systemRed`, labels `labelColor` and `secondaryLabelColor` (`App/NotchStatusController.swift:144-163`).

### 2.2 Typography (`App/PerryTheme.swift:43-58`)

| Token | Size pt | Weight | Design | Source |
|---|---|---|---|---|
| display | 26 | semibold | serif | `App/PerryTheme.swift:43` |
| heading | 20 | semibold | serif | `App/PerryTheme.swift:44` |
| wordmark | 18 | semibold | rounded | `App/PerryTheme.swift:45` |
| input | 15 | regular | default | `App/PerryTheme.swift:46` |
| title | 15 | semibold | default | `App/PerryTheme.swift:47` |
| rowTitle | 14 | semibold | default | `App/PerryTheme.swift:48` |
| body | 13 | regular | default | `App/PerryTheme.swift:49` |
| chip | 13 | medium | default | `App/PerryTheme.swift:50` |
| secondary | 12 | regular | default | `App/PerryTheme.swift:51` |
| keycap | 12 | medium | rounded | `App/PerryTheme.swift:52` |
| code | 12 | regular | monospaced | `App/PerryTheme.swift:53` |
| meta | 11 | medium | default, tabular digits | `App/PerryTheme.swift:54` |
| section | 11 | semibold | default | `App/PerryTheme.swift:55` |
| close | 12 | semibold | default | `App/PerryTheme.swift:56` |
| monoSmall | 11 | regular | monospaced | `App/PerryTheme.swift:57` |
| value | callout (12 on macOS), tabular digits | regular | default | `App/PerryTheme.swift:58` |

Ad hoc sizes outside the scale: `.title3.weight(.semibold)` (15 pt on macOS) for dialog and question titles (`App/NotchDialog.swift:89`, `App/TaskQuestionView.swift:23`, `App/GuideControlsView.swift:147`); `.callout` semibold for guide map numbers (`App/GuideControlsView.swift:128`); ink button 15 or 13 medium (`App/InkButtonStyle.swift:31`); overlay captions 11 semibold rounded (`Packages/PerryOverlay/Sources/PerryOverlay/CaptionLayer.swift:97`) and 11 semibold (`CaptionLayer.swift:163`); status pill 11 medium (`App/NotchStatusController.swift:142`).

Port font substitutes (a decision, not from code): default Segoe UI Variable on Windows and Inter on Linux; serif Georgia or Source Serif; rounded Nunito or the default sans if rounded is unavailable; mono Cascadia Mono or JetBrains Mono. Keep sizes and weights exactly. The website already uses Young Serif as the serif stand-in (`website/DESIGN.md`, "Type").

### 2.3 Icon sizing (`App/PerryTheme.swift:62-66`)

utility 13 medium, rail 13 regular, status 13 semibold, slot 28, hit 28. Every icon button is a 28 x 28 hit target.

### 2.4 Spacing (`App/PerryTheme.swift:70-75`)

tight 2, control 6, inline 8, header 10, section 12, panelInset 16. Notch layout insets are in section 4.3.

### 2.5 Radii (`App/PerryTheme.swift:79-81`)

control 8, card 14, panel 22. All rounded rectangles use the continuous (squircle) corner style unless noted. The composer uses `.circular` (`App/Home/WorkspaceComponents.swift:87`). Tile radius = size x 0.29 (`App/IconViews.swift:39`, `:54`). Brand tile radius = size x 0.225 (`App/IconViews.swift:253`).

### 2.6 Fixed sizes (`App/PerryTheme.swift:85-92`)

panelWidth 480, panelHeight 380 (initial panel frame only), onboardingContentWidth 560, statusDot 7, speechRateValueWidth 40, realtimeRateValueWidth 48, captionOpacityValueWidth 44, filePreviewMinimumHeight 140.

### 2.7 Shadows, materials, blur

Perry uses no blur materials or vibrancy. All surfaces are opaque fills.

| Where | Shadow or effect | Source |
|---|---|---|
| Expanded notch | black 0.35 r2 y1, plus black 0.45 r18 y8; both 0 when not lifted | `App/Notch/NotchShape.swift:51-52` |
| Notch rim | 1 pt stroke, vertical gradient veil(0) top to veil(0.16) bottom | `App/Notch/NotchShape.swift:49-50` |
| Notch crown | black from top, holding solid to `crown / (crown + 80)`, fading to clear at `crown + 80` | `App/Notch/NotchShape.swift:43-46` |
| Resting eyes plate on hover | black 0.3 r6 | `App/Notch/NotchEyes.swift:196` |
| Eyes glow | accent at 0.3 (resting, working), 0.55 (listening), 0 (asleep) r6 | `App/Notch/NotchEyes.swift:237` |
| Keycap | black 0.5 r0 y1 (hard bottom edge) | `App/Home/WorkspaceComponents.swift:18` |
| Character body | white rim stroke 0.14 under a black 0.3 shadow r0.045 y0.025 (unit space) | `Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift:359-360` |
| Overlay caption bubble | overlay shadow (black 0.22) r8 y2 | `Packages/PerryOverlay/Sources/PerryOverlay/CaptionLayer.swift:107`, `:172` |
| Guide control glow | 5 concentric strokes, widths 5 to 1, plus 1.4 pt border at 0.78, blur 0.45 to 0.9 | `Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:191-207` |
| Ink scribble | color glow 0.68 r7 (0.30 r2 reduced) | `Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:242-244` |
| Selection trail | fill 0.10, stroke 0.92 at 2.4 pt, glow 0.55 r8 | `Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift:92-95` |
| Ghost cursor | accent glow 0.90 r10 | `Packages/PerryOverlay/Sources/PerryOverlay/GhostCursor.swift:26` |
| Switch knob | black 0.25 r1 y0.5 | `App/InkButtonStyle.swift:177` |
| Slider knob | black 0.3 r1.5 y0.5 | `App/InkButtonStyle.swift:205` |
| Permission helper card | system window shadow (`hasShadow: true`) | `App/Permissions/PermissionHelperPanel.swift:8` |

### 2.8 Symbols used

`xmark`, `chevron.left`, `chevron.up`, `chevron.right`, `arrow.up`, `arrow.down`, `arrow.up.right`, `arrow.up.left.and.arrow.down.right`, `ellipsis`, `gearshape`, `gearshape.fill`, `square.grid.2x2(.fill)`, `magnifyingglass`, `square.and.pencil`, `plus`, `mic`, `mic.fill`, `bolt`, `bolt.fill`, `repeat`, `folder.fill`, `lightbulb.fill`, `clock.fill`, `macwindow`, `bubble.left`, `hand.point.up.left`, `tray`, `tray.and.arrow.down`, `pause`, `play`, `play.fill`, `stop`, `stop.fill`, `hand.raised`, `cursorarrow.motionlines`, `checkmark`, `exclamationmark.triangle`, `waveform`, `return`, `pause.circle`, `trash`, `arrow.uturn.backward`, `arrow.clockwise`, `person.crop.circle.fill`, `command`, `sparkles`, `lock.fill`, `rectangle.topthird.inset.filled`, `cursorarrow.rays`, `puzzlepiece.extension`. Use Lucide or Phosphor equivalents at the same point size and weight. The website draws its own SVG equivalents for the rail (`website/index.html:286-303`), which are a ready source.

---

## 3. Shared components

### 3.1 InkButtonStyle (`App/InkButtonStyle.swift:3-79`)

Capsule button. Tiers: primary, secondary, destructive.

| Property | Value |
|---|---|
| Font | 15 medium if control size large, else 13 medium (`:31`) |
| Padding | large 24 x 11; small 14 x 6; regular 16 x 8 (`:33-34`) |
| Primary | fill primaryAction, text onPrimaryAction (`:64`, `:73`) |
| Secondary | fill veil(0.06), 1 pt subtleSeparator border, text text (`:38-40`, `:65`, `:74`) |
| Destructive | fill danger, text onPrimaryAction (`:66`, `:75`); a secondary button with destructive role gets danger text (`:35`) |
| Hover | veil(0.06) overlay when enabled and not pressed (`:43`) |
| Focus | 2 pt accent capsule ring, 2 pt outside the button (`:47-53`) |
| Pressed | opacity 0.85, scale 0.97 (scale off with reduced motion) (`:54-55`) |
| Disabled | primary: fill veil(0.08), text textTertiary; others: opacity 0.45 (`:54`, `:62`, `:71`) |
| Animation | snap (snappy 0.16 s) on press and hover (`:57-58`) |

### 3.2 Other controls

- **PressableStyle** (`App/InkButtonStyle.swift:238-258`): min 28 x 28 hit, pressed opacity 0.6 and scale 0.97.
- **RailRowStyle** (`App/Home/NotchWorkspaceView.swift:649-675`): background veil 0.1 pressed, 0.05 hover, 0 rest; 2 pt accent focus ring; hover animates with snap. Corner radius default 8.
- **WindowControlButton** (`App/Home/NotchWorkspaceView.swift:629-647`): SF symbol, utility font, 28 x 28, icon color, RailRowStyle radius 8, tooltip = label.
- **ChipStyle** (`App/Home/WorkspaceComponents.swift:112-128`): chip font 13 medium, textSecondary, padding 9 x 5, capsule fill veil 0.05 (0.1 pressed), 1 pt subtleSeparator border, hover veil 0.06, focus ring. Icon small scale, 5 pt gap (`:137-139`).
- **InkChoiceStyle** (`App/InkButtonStyle.swift:104-146`): full-width row, body font, padding 14 x 10, min height 40, radius 8, fill veil 0.12 pressed, 0.09 hover, 0.05 rest; border accent 2 pt focused, accent 0.5 1 pt if default, else subtleSeparator 1 pt. The default row shows a `return` glyph at 0.55 opacity (`App/IconViews.swift:149-156`).
- **InkSwitchStyle** (`App/InkButtonStyle.swift:148-182`): label left, track right. Track capsule 32 x 18, fill accent on, veil 0.14 off; white knob inset 2; glide spring on toggle; disabled opacity 0.45. Whole row toggles on click.
- **InkSlider** (`App/InkButtonStyle.swift:184-236`): track 4 pt capsule veil 0.14, fill accent; white knob 16; focus ring accent 2 pt at -3 inset; height 20. Keys: left or down minus a step, right or up plus a step, Home and End to the ends.
- **Keycap** (`App/Home/WorkspaceComponents.swift:4-25`): keycap font, text color, padding 6 horizontal, min 22 x 20, radius 8, fill surface, 1 pt subtleSeparator border, hard 1 pt black 0.5 bottom shadow.
- **WorkspaceComposer** (`App/Home/WorkspaceComponents.swift:27-110`): multiline text field, input font 15, 1 to 6 lines, placeholder in textTertiary. Padding leading 16, trailing 8, vertical 8 (`:84-86`); fill surface, radius 22 circular; border 1 pt subtleSeparator, accent 0.35 when focused, accent 0.8 at 2 pt when a file drag hovers (`:87-91`); border animates with panelStateChange. Trailing button: with text, a 28 pt primaryAction circle with `arrow.up` in onPrimaryAction (`:55-67`); empty, a `mic` icon button (`:68-79`). Return submits (`:47`). Dropping files appends their `~` paths, quoting paths with spaces (`:99-109`).
- **SymbolTile** (`App/IconViews.swift:29-42`): size 22 default, symbol at size x 0.48 semibold in tint, background tint 0.18, radius size x 0.29.
- **PerryFaceTile** (`App/IconViews.swift:44-57`): character at size x 0.63 in tint, background tint 0.16, radius size x 0.29.
- **LeadDisc** (`App/IconViews.swift:5-18`): 28 circle, tint 0.18 background, status font.
- **LeadSpinner** (`App/IconViews.swift:117-131`): 14 pt arc trimmed 0 to 0.72, accent 1.8 pt round cap, linear 0.9 s full turn forever, on a 28 pt accent 0.18 disc.
- **StatusMark / StatusLabel** (`App/IconViews.swift:59-115`): ok `checkmark` success, attention `exclamationmark.triangle` caution, failed `xmark` danger.
- **RadioMark** (`App/IconViews.swift:133-147`): 15 pt ring 1.5 pt (accent selected, icon otherwise), 7 pt accent dot when selected.
- **BrandMark** (`App/IconViews.swift:201-263`): installed app icon, else bundled brand asset in one of four tile treatments, else a monogram on chip fill.
- **WorkspaceEmptyState** (`App/Home/WorkspaceComponents.swift:145-176`): character 34 pt at 0.9 opacity (sleeping by default), heading 20 serif title, body message in textSecondary centered max 300 wide, optional small primary button 8 pt below. Vertical spacing 10.
- **TypingDots** (`App/Notch/NotchPeekView.swift:238-255`): three 5 pt accent dots, spacing 4, opacity `0.35 + 0.65 * max(0, sin((t * 2.4 - i * 0.35) * pi))`. Frozen at t = 0.3 with reduced motion.

### 3.3 The Perry character (`Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift`)

A sage ink drop whose tip is a pointer tip. Draw it in a unit square scaled by `size`, then rendered in a frame of `size x 2` clipped to `size` (`:340-341`).

Geometry (`:455-475`): tip (-0.30, -0.40); circle center (0.101, 0.124); radius 0.30. The path starts at (0.022, 0.03), quad curve to (-0.022, 0.03) via (0, -0.012), then three cubic curves round the circle, rotated so the axis points from tip to center. Face center (0.096, 0.104) (`:459`).

Paint order (`:356-370`): white rim stroke 0.14 under a black 0.3 shadow; fill tint (sage by default); carbon outline 0.055, round joins. Eyes at face.x plus or minus 0.085, y minus 0.03, offset by gaze (0.035 x, 0.03 y). Mouth at face.y + 0.18. Strokes are scaled 1.15, eyes squashed vertically by `eyeOpen`.

Faces (`:76-95`), stroke length and width in unit space:

| Face | Eyes | Mouth |
|---|---|---|
| open | vertical 0.085 x 0.072 | none |
| wide | vertical 0.12 x 0.085 | none |
| focused | vertical 0.035 x 0.072 | none |
| speaking | vertical 0.07 x 0.072 | horizontal 0.04 x 0.065 |
| worried | vertical 0.035 x 0.115 | vertical 0.012 x 0.055 |
| happy | arc 0.085, bend 0.04, width 0.055 | arc 0.1, bend -0.04, width 0.045 |
| asleep | arc 0.1, bend -0.04, width 0.065 | none |

Moods drive face, gaze, lean, stretch, hop and a status chip (`:199-255`):

| Mood | Face | Motion | Status chip |
|---|---|---|---|
| resting | open | gaze (-0.5, -0.4) | none |
| sleeping (after 45 s still, `:140`, `:179`) | asleep | stretch 0.9 + 0.04 sin(2 pi t / 3.2) | two "z" glyphs drifting up, period 2.6 s |
| listening | wide | stretch 1.07 + 0.1 x mic level | carbon plate 0.5 x 0.36 with three sage bars that follow the mic |
| thinking | open | gaze sweeps; lean -0.12 + 0.05 sin(2 pi t / 1.6) | three thought dots pulsing, period 1.1 s |
| speaking | speaking | mouth width and hop follow chatter `0.2 + 0.8 abs(sin(10.5 t)) x max(level, 0.45)` | none |
| working | focused | hop 0.1 abs(sin(2.4 pi t)), lean 0.08, stretch 0.94 | carbon plate, sage arc spinning, period 0.85 s |
| celebrating (0.9 s, `:141`) | happy | crouch to 18%, then a hop | carbon plate, sage tick drawn in |
| needsYou | worried | shiver at the start of each 1.4 s beat, stretch 1.06 | amber plate with a carbon "!" pulsing 7% |

The status chip sits at (+0.44, -0.33) scaled 1.4 (`:389-390`). Plates have a white 0.07 rim and a black 0.28 shadow (`:446-452`).

Mood transitions blend over 0.28 s with ease-out cubic (`:142`, `:277-294`). The body dips 9% at mid-blend (`:191-193`). Outgoing chips shrink to 0.6 over the first 40%; incoming chips grow with a back-out curve (`:286-298`).

Blink (`:301-309`): one blink per 3.9 s cycle at a pseudo-random offset, 0.14 s long, eyes never below 0.3 open.

Travel (`:257-275`): when moving faster than 40 pt/s the gaze turns toward travel. Above 60 pt/s the body stretches up to 1.14 along the direction of travel. Lean follows horizontal velocity, max 0.18 rad. The status chip trails by up to 0.09. Velocity is smoothed with `blend = min(dt * 14, 1)` (`:501-512`).

Frame rate (`:571-577`): 60 fps when active or moving, 15 fps when resting still, 8 fps with reduced motion. Paused entirely when the notch content is hidden (`App/CompactConversationView.swift:83`).

Mood mapping from app state (`:13-28`): voice listening, processing and responding win; otherwise idle and guiding are resting, acting is working, success is celebrating, awaiting approval and blocked are needsYou.

---

## 4. Window model, layering and click-through

### 4.1 Windows

| Window | Class and level | Key | Mouse | Source |
|---|---|---|---|---|
| Notch panel (all expanded notch UI) | borderless, non-activating panel, level `.statusBar`, floating, not movable, does not hide on deactivate | can become key | first click accepted (`FirstClickHostingView`) | `App/SessionPanelPresenter.swift:113-126`, `App/PerryPanel.swift:7-27`, `App/CompactConversationView.swift:7-9` |
| Resting eyes, one per screen | `PerryPanel`, `.statusBar` | no | ignores mouse | `App/Notch/NotchPresence.swift:244-257` |
| Status pill | `PerryPanel`, `.statusBar` | no | click opens conversation | `App/NotchStatusController.swift:139-198` |
| Cursor overlay, one per screen | level one below `draggingWindow` | no | ignores mouse | `Packages/PerryOverlay/Sources/PerryOverlay/OverlayHost.swift:38-39`, `PerryTypes.swift:204-206` |
| Permission helper card | `.floating`, full-size content view, shadow | yes | interactive, drag source | `App/Permissions/PermissionHelperPanel.swift:5-8` |

Every Perry window joins all Spaces, shows over full-screen apps, stays put during Exposé and is skipped by window cycling (`Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:212`). Every Perry window is **excluded from screen capture** unless `PERRY_ALLOW_SCREEN_CAPTURE` is set (`PerryTypes.swift:209-211`). Port this: Windows `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`; on Linux there is no general equivalent, so note it as a gap.

### 4.2 Notch panel frame

The panel window is fixed per screen and larger than any visible notch. Its size is the cap plus shadow padding: width cap + 96, height cap + 48 (`App/Notch/NotchLayout.swift:78-85`, `:35`). Cap = min(800, screen width - 64) by min(screen height x 0.62, 540) (`:54-56`). The window is centered on the notch and clamped to the screen (`App/Notch/NotchGeometry.swift:44-49`). The visible notch is drawn top-centered inside it (`NotchLayout.swift:87-89`). Everything outside the drawn shape is transparent. On macOS the transparent area still swallows clicks inside the window frame; in the port, make transparent pixels click-through so the panel never blocks the app under it.

### 4.3 Notch layout modes (`App/Notch/NotchLayout.swift:44-76`)

| Mode | When | Width | Height |
|---|---|---|---|
| peek | hover peek shown, no interaction entry outranks it | 480 | clamp(cameraInset + 12 + content + 16, 120, 440); 320 before measuring |
| focused | an interaction entry is showing | 440 | clamp(cameraInset + 30 + content + 16, 120, 340); 340 before measuring |
| onboarding | onboarding is active | 560 | max(cameraInset + content + 16, 120); 520 before measuring |
| workspace | otherwise | 780 | 520 |

All sizes are then capped by the screen cap (`:75`). Constants: topInset 12, bottomInset 16, contentInset 18, peekInset 24, interactionBar 30 (`:36-41`).

`cameraInset` = max(24, top safe-area inset) (`App/Notch/NotchGeometry.swift:9`). On a MacBook with a notch this is the notch height (about 32 to 38 pt). Content always starts below it (`App/CompactConversationView.swift:44`).

### 4.4 Click-through and hit regions

- **Hover zone** (`App/Notch/NotchGeometry.swift:18-32`): with a notch, the camera housing plus 26 pt "ears" plus 6 pt padding each side, extending 6 pt below the housing. Without a notch, 120 pt wide, menu-bar tall (min 24), centered at the top.
- **Click rect** (`NotchGeometry.swift:34-40`): the housing plus 26 pt ears, housing height. Without a notch, equals the zone.
- Clicks are detected by a global mouse-down monitor (`App/Notch/NotchPresence.swift:68-75`, `:152-159`), not by a window, so the menu bar and the app under it still receive the click on macOS. The port needs a global hook or a small transparent hit window.
- The cursor overlay and resting eyes never take mouse events.
- The companion hides while the pointer is over the notch panel, except when parked on a guide target (`Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift:175-185`).

---

## 5. Surfaces

Surface IDs are used for reference image names (section 11).

### 5.1 Notch, resting eyes [notch.resting]

Files: `App/Notch/NotchEyes.swift`, `App/Notch/NotchPresence.swift:227-257`.

Layout. A black plate in `NotchShape.closed` (top radius 6, bottom radius 14, `App/Notch/NotchShape.swift:4`) hugging the hardware notch. A 38 pt "wing" extends right of the notch and holds two eyes (`NotchEyes.swift:174`, `:197-202`). Body width = notch width + 4 + 38 (+ 38 more when active, so the plate grows symmetric) (`:182-189`). The panel is padded 10 pt (`:175`). Panel width = notch width + 4 + 76 + 12 + 20 (`NotchPresence.swift:249`).

Eyes (`NotchEyes.swift:215-239`): two capsules 8 pt apart.

| Mood | Size w x h | Fill | Glow |
|---|---|---|---|
| resting, working | 7 x 12 | eye #F4F1E8 | accent 0.3 r6 |
| listening | 8 x 14 | accent | accent 0.55 r6 |
| needsYou | 7 x 14 | caution | accent 0.3 r6 |
| asleep | 7 x 2.5 | eye at 0.6 | none |

States and triggers.
- Shown on every screen when the preference "Show Perry's eyes in the notch" is on (`NotchPresence.swift:237-242`, `App/PerryPreferences.swift:54`).
- Mood follows app mood: listening; thinking, speaking and working map to working; needsYou; sleeping maps to asleep; resting and celebrating map to resting (`NotchEyes.swift:8-16`).
- Asleep after 45 s resting (`NotchEyes.swift:133-138`, `PerryCharacter.swift:140`), ease-in-out 0.4 s.
- Hover: plate grows 6 x 4 pt, eyes scale 1.12 and look (-2, +1); spring 0.30/0.72 in, 0.26/0.95 out (`NotchEyes.swift:91-98`, `:204-205`, `:235`).
- Blink every 3.2 to 7.5 s, 15% double; glance every 8 to 20 s (2.5 to 4 s when working). No blinks or glances when needsYou or asleep, when screens sleep, when locked, in Low Power mode, or with reduced motion (`NotchEyes.swift:27-43`, `:118-139`).
- Fades out over 0.08 s when the notch opens; returns at full alpha when it closes (`NotchPresence.swift:265-293`).
- Hidden from VoiceOver (`NotchEyes.swift:212`).

### 5.2 Notch, hover peek [notch.peek]

Files: `App/Notch/NotchPeekView.swift`, `App/Home/HomeHoverIntent.swift`, `App/CompactConversationView.swift:101-112`.

Trigger. Pointer dwells 180 ms in the hover zone (`HomeHoverIntent.swift:18`). Leaving starts a 350 ms tuck timer; re-entering cancels it (`:19`, `:41-53`). Escape latches the intent closed. Requires the "Quick peek on hover" preference (`NotchPresence.swift:260`). The peek opens without activating Perry or taking focus (`App/SessionPanelPresenter.swift:143-145`). Any click or key inside it converts it to a full open (`NotchPresence.swift:168-172`).

Layout. Width 480; padding 24 horizontal (`NotchPeekView.swift:95`), 2 bottom. Up to two rows, then a footer.

Row selection (`NotchPeekView.swift:23-66`): urgent rows first (a waiting interaction, "Finish setup", running background tasks, working or recent threads from the last 24 h), max 2; if none, helpers then suggestions, max 2.

Row (`NotchPeekView.swift:159-220`): 38 pt lead tile, 12 pt gap, title rowTitle 14 semibold one line, status secondary 12 textSecondary one line; padding 8 vertical, 6 horizontal; hover background veil 0.08 radius 14. Trailing: TypingDots when working, a "Review" capsule (chip font, 26 tall, 12 padding, primaryAction fill) when it needs you. Lead tiles: needsYou caution face wide; working sage face focused; idle task or setup sage face happy; helper hashed tile tint face open; suggestion brand mark or peach lightbulb.

Row copy: "Listening", "Needs your OK", "Guide needs you", "Routine needs you" with status "Open to review", "Needs your OK" or "Open to continue" (`:32-39`); "Finish setup" / "Pick up where you left off" (`:21`); "Working in the background" (`:43`); "Working…", "No answer yet", "Conversation" (`:52-55`).

Empty state, PeekWelcome (`:222-236`): character 30 pt, then heading 20 serif "Hold ⌃⌥ and ask me anything" (the talk gesture's spoken form), then secondary "Double-tap ⌃ to type". See capture `notch.peek.empty.png`.

Footer (`:112-124`): left, when rows exist, "Hold ⌃⌥ to talk" in secondary textTertiary; right, three WindowControlButtons: `square.grid.2x2` "Apps", `gearshape` "Settings", `arrow.up.left.and.arrow.down.right` "Open Perry".

Peek conversation (`:128-151`): clicking a thread row shows a back chevron ("Back", Escape), the thread title rowTitle, an expand button ("Open in Perry"), and the conversation 260 tall with the composer focused.

### 5.3 Notch, expanded workspace [ws.*]

The notch opened by click, `⌃⌘Space`, the "Open Perry" gesture (`⌥⌘P` by default) or the menu. 780 x 520 (section 4.3). Files: `App/Home/NotchWorkspaceView.swift`, `App/CompactConversationView.swift`.

Root (`App/CompactConversationView.swift:42-83`): a top spacer of cameraInset; content padded 18 horizontal (`NotchShape.open.topRadius`) and 16 bottom unless the page fills to the bottom; masked to the notch shape; background = notch surface (section 6.3).

Layout tree.

```
HStack(spacing 0)
├─ Rail, width 184 (NotchWorkspaceView.swift:29)
│  ├─ Header button: character 20 + "perry" wordmark 18 rounded; padding 14 h, 16 top, 12 bottom (:107-125). Help "Home (⌘[)".
│  ├─ Search row, padding 12 h (:127-158)
│  │  ├─ Field: magnifyingglass + "Search…", padding 9 x 6, surface fill, radius 8
│  │  └─ New conversation button `square.and.pencil`, 28, ⌘N
│  ├─ Links, padding 8 h, 12 top, spacing 1 (:160-170)
│  │  Tasks (bolt.fill, sage, ⌘1, running count) · Routines (repeat, blue, ⌘2) · Files (folder.fill, teal, ⌘3)
│  │  · Suggestions (lightbulb.fill, peach, ⌘4, count) · History (clock.fill, lilac, ⌘5)
│  │  Row: SymbolTile 22 + body 13, spacing 10, padding 8 x 6; count in section 11 semibold textSecondary,
│  │  numeric content transition; selected pill veil 0.1 radius 8 with matched-geometry slide (:425-461)
│  ├─ Threads scroll, spacing 14, padding 4 h 10 v, bottom fade mask 20 (:172-199)
│  │  ├─ "Recent" meta 11, then thread rows: body 13 one line, padding 8 x 5, selected pill (:201-236)
│  │  │  Empty search: "No matches for “<query>”"
│  │  └─ "Helpers" meta 11 + plus button "New helper" (:238-279)
│  │     Empty: "New helper" row. Rows: character 22 + name chip 13 + job secondary 12 (:281-307)
│  ├─ 1 pt separator
│  └─ Footer: "Apps" with pink square.grid.2x2.fill tile, gearshape Settings icon;
│     padding 14 h, 10 top, 16 bottom (:309-338)
├─ 1 pt vertical separator, subtleSeparator (:30-32)
└─ Main
   ├─ Storage error strip (when present): attention label, xmark "Dismiss"; padding 10, surface, radius 8 (:395-409)
   └─ Resting page or focused page, cross-fade plus 6 pt rise, glide spring (:37-47, :507-509)
```

In Settings the rail is replaced by the settings sidebar (section 5.15).

**Resting page [ws.home]** (`:340-393`):
- Top right: "More" (`ellipsis` pull-down menu, section 5.20) and `xmark` "Close"; padding 14 h, 12 top.
- Center block, max width 500, padding 32 h, spacing 22: character 40 pt in the current mood plus 16 trailing; greeting in display 26 serif; under it "Hold [⌃⌥] to talk" with a keycap (`:614-627`).
- Greeting (`:463-473`): "Morning, <first name>." 05:00 to 11:59, "Afternoon, …" 12:00 to 16:59, "Evening, …" otherwise; "Morning." if the name is empty.
- Composer: placeholder "Ask Perry anything", focused on appear; mic starts click-to-talk.
- Mode chip below (`:677-707`): a ChipStyle pull-down showing the mode ("Ask", "Guide", "Do", "Do in background" with symbols bubble.left, hand.point.up.left, bolt, tray.and.arrow.down, `App/Home/HomeModel.swift:24-41`), then "Share a window…" and, when sharing, "Stop sharing". Label reads "<Mode> · <window>" when a window is shared. Help "Choose whether I answer, guide you, or act".
- Composer notice, when blocked: "I’m still working on something. Stop it first, or wait." (`App/Home/HomeController.swift:258`).
- Bottom: "Messages not saved (n)" recovery button when needed (`App/Home/HomeView.swift:403`).

**Focused page header** (`:475-505`): title 15 semibold one line, 52 tall, padding 20 leading 14 trailing, then the More and Close controls, then a 1 pt separator. Hidden ⌘[ goes Home. Titles (`:537-552`): thread title or "New conversation", "History", "Tasks", "Routines", "Files", "Suggestions", settings page title, "What’s new", helper name or "New helper".

**Target chooser overlay [ws.target-chooser]** (`:53-79`, `App/CompactConversationView.swift:186-258`): covers the main area on canvas, padding 24. "Back" (Escape). Title "Choose an app or window" rowTitle. List of windows (title, then app name or "Application"), 260 tall. Empty: "Open the app you want to work with, then refresh this list." Buttons "Refresh" and "No window". Max width 420.

### 5.4 Conversation [ws.conversation]

File: `App/Home/HomeConversationView.swift`. Captures: `ws.conversation.png`, `ws.conversation.working.png`.

- Column max width 680 centered, padding 20; turns spaced 28 (`:18-69`).
- Question: body 13, padding 16 x 10, veil 0.09 bubble radius 14, right aligned (`:25-31`).
- Answer: plain text paragraphs with Markdown inline formatting, 12 pt between blocks (`:369-412`). Fenced code renders as a code block: code 12 mono, padding 12 v, 14 leading, 72 trailing (room for a copy button), veil 0.06, radius 8 (`:485-493`).
- Streaming: the answer text updates as partial text arrives (`App/Home/HomeController.swift:381-390`). There is no per-character animation and no cursor. Port the same: append text in place.
- While working: "Working on it" (or "Stopping…") in secondary, with a "Stop" `stop.fill` button (`:102-108`).
- "Latest" `arrow.down` secondary button when scrolled up (`:84-92`).
- "Up next" (or "Up next · paused") queue, max 160 tall, rows veil 0.06 radius 8 with "Send now" and "Remove" (`:146-216`).
- Interrupted turn: "I stopped before finishing. Check the app for changes before you continue. I’ll not repeat the task on my own." with "Mark as reviewed" (`:60-63`).
- Saved messages: "Saved messages", "I haven’t sent these. Restore one when you’re ready.", "Restore", "Discard" (`:227-239`).
- Brain not set: "Connect ChatGPT", "Sign in with your ChatGPT account. You can switch brains any time." (`:273-275`).
- Memory toast: "Remembered: <summary>" with "Undo" (`:526-528`).
- Composer placeholder "Ask a follow-up", or "Ask a follow-up. I’ll send it next." while working (`:123`). Accessory chip: the shared window name or "Window" with `macwindow` (`App/Home/NotchWorkspaceView.swift:511-535`).

### 5.5 Tasks [ws.tasks]

File: `App/Home/BackgroundTasksView.swift`.
Empty: "No tasks running" / "Tasks you start run here while you work." (`:19-21`). Note: "Tasks are saved on this Mac. Perry resumes them only between steps." (`:28`). Header count "<n> active · <m> saved" with "Resume all" (`:32-39`). Loading "Loading saved tasks". Error "Couldn’t read saved tasks" / "Reopen Perry. Don’t delete the task files." Row status "<State> · step x of y" and "Needs your OK: <step>" (`:117`, `:127`). Row actions by state: Stop, Delete…, Review file, Deny, Pause, Resume, Undo…, Undoing… (`:177-225`). Dialogs: "Delete this task and its files?" and "Undo my changes?" (`:143-166`).

### 5.6 Routines [ws.routines]

File: `App/Home/HomeView.swift:140-260`. Empty: "Teach Perry a routine" / "Show Perry once. You check every step before it’s saved." / "Record a routine" (`:148-152`). Populated: list left, detail right; numbered steps, "You do this one" marker, "Perry checks the current app before each step." (or the routine's summary), "Run now" `play.fill`, "Delete…" `trash`. Dialog "Delete this routine?" / "I’ll delete the saved routine from this Mac." Capture `ws.routines.populated.png`.

### 5.7 Files [ws.files]

File: `App/Home/HomeView.swift:300-380`. Empty: "No files yet" / "Files Perry makes for you show up here. Drag one into any app." / "Open in Finder" (`:325`). Items: "Reveal in Finder", "Open". Files are drag sources.

### 5.8 Suggestions [ws.suggestions]

File: `App/Home/HomeView.swift:10-130`. Header "Morning suggestions" with a switch and "Each morning Perry reads recent activity in your connected apps and suggests tasks. It doesn’t read your screen." Example card "Reply to Maya about the launch date" / "She asked in Slack yesterday and the thread is still open." Empty "Nothing yet today" / "New suggestions show up here after Perry’s morning check." Card actions "Do it", "Adjust", "Dismiss". Adjust sheet: "Adjust suggestion", "From <source>", "Saving changes the suggestion. Choose Do it when you’re ready to run it.", "Cancel", "Save".

### 5.9 History [ws.history]

File: `App/Home/HistoryView.swift`. Search "Search messages, apps, steps". Loading "Loading history…". Empty "No history yet" / "Everything Perry does shows up here, including what it couldn’t finish." / "Ask Perry". No match "No matches" / "Try another message, app, or step." (focused face). Actions "Export Markdown", "Export CSV", "Delete selected…". Row badge "Undo available". Dialog "Delete n item(s)?" / "I’ll delete it and its transcript from this Mac. This can’t be undone." Status lines "Deleted n item(s).", "Exported n item(s).", "Showing items with matching activity."

### 5.10 Helper editor [ws.helper-editor]

File: `App/Home/PerryEditorView.swift`. Fields "What should this helper do?" (multiline) and "Name" (placeholder "Optional" or a generated two-word name). Schedule "Only when you ask", "Every few hours" with a stepper "Every n hour(s)" 1 to 24. "Paused" switch. "Open this helper and ask it anything. It keeps its own conversation and memory." Failure note "The last n run(s) failed. Perry pauses after three failures in a row." Memory note "Notes this helper keeps between runs. Perry uses them only when memory is on in Settings." "Delete…" with dialog "Delete <name>?" / "Its schedule and memory are removed. Its past conversation stays in History."

### 5.11 What's new [ws.whats-new]

File: `App/Home/WhatsNewView.swift`. Title "What’s new in Perry". Three rows: "Perry lives in your notch" / "Click it for conversations, tasks, routines and files."; "Works next to your cursor" / "I listen, point and work beside you in any app."; "Connect more apps" / "Add your own connectors in Settings > Apps." Buttons "Done", "Release notes".

### 5.12 Interaction bar and focused mode (shared by 5.13 to 5.19)

When any interaction entry shows, the notch switches to focused mode, 440 wide (section 4.3). A 30 pt bar sits under the camera: left `chevron.left` "Back to Perry" (opens the workspace, keeps the entry), right `chevron.up` "Collapse" (`App/CompactConversationView.swift:137-145`). Content scrolls with a 16 pt bottom fade when it overflows (`:282-301`). When the workspace is open over a pending entry, a "Back to task" `arrow.up.right` link appears bottom right (`:52-62`).

Entry priority, highest wins (`App/NotchPresentation.swift:6-8`, `:27-31`): approval > routine > guide > voice > activity. Ties go to the newest.

### 5.13 Voice: listening, thinking, speaking, failed [notch.listening, notch.thinking, notch.speaking, notch.voice-failed]

File: `App/Notch/NotchListeningView.swift`. Presented at voice priority without activating Perry (`App/SessionPanelPresenter.swift:172-221`).

Layout: HStack spacing 14. Lead tile 44 x 44, radius 12, sage fill at `0.14 + 0.22 x level` while listening, else 0.12; character 26 pt with face open (listening), focused (thinking, speaking), worried (failed) (`:76-85`). Text column spacing 3: headline title 15 semibold up to 3 lines (caution when failed), detail secondary 12 up to 4 lines (`:15-27`). While listening, a meter of 4 accent bars 3 wide, heights `4 + 16 x min(level x 1.4, 1) x weight` with weights 0.55, 1, 0.75, 0.4, fading to 40% as end-of-speech approaches (`:87-99`), and a 28 pt primary circle `arrow.up` "Send now" (Return) (`:37-50`). Always an `xmark` "Cancel" (Escape). Failed adds a small secondary "Try again" (`:56-60`).

Copy (`:108-124`): "Getting the microphone…"; "Listening…" then the live transcript; "Thinking…" (or the transcript with detail "Thinking…"); "Speaking…" then the answer text; failure text or "I couldn’t hear that. Try again." Hint "Pause when you’re done." for the first 3 uses (`:103-106`, `:120`).

Tapping the text area sends now. Announcements: "Listening", "Sending. Thinking" (`:65-72`).

Overlay side effects (`App/SessionPanelPresenter.swift:194-220`): bubble "Working on your request" while thinking, "Speaking" while speaking, "Answer ready" for 2.5 s after.

### 5.14 Guide step, question and map [notch.guide-step, notch.guide-question, notch.guide-map]

File: `App/GuideControlsView.swift`. Presented at guide priority (`App/GuideSessionCoordinator.swift:241`). Captures `notch.guide-step.png`, `notch.guide-step.target-sidebar.png`, `overlay.guide-highlight.png`.

Step (`:55-108`): row of character 20, "Step <n>" chip 13 textSecondary, spacer, `xmark` "Stop guide" (Escape). Then the target label in title 15 semibold. Then a small-size row: "Done" primary (Return; only when the step has no automatic completion check), "Do it for me" secondary with `cursorarrow.motionlines`, spacer, `ellipsis` menu with "Back" (disabled on step 1), "Find it again", "Skip this step". Spacing 14.

Question (`:143-160`): prompt title3 semibold, stop button, choices as InkChoice rows, first is default (Return).

Map (`:115-141`): "Pick a step to start from", a grid of 32 pt numbered circles (veil 0.06, 1 pt border), adaptive min 36, spacing 8.

On-screen pointing (`App/PerryCursorState+Guide.swift:24-34`): the companion parks beside the target center (+8, +12 local, clamped 20 pt from screen edges, `Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift:198-205`), a control glow rings the target rect grown by 6 pt each side, and its label shows. Full-path markers are point marks in #9CCBB6 with captions "<n>. <caption>" lasting 20 s (`App/PerryCursorState+Guide.swift:36-45`).

### 5.15 Running task, paused, failed [notch.task-running, notch.task-paused, notch.task-failed]

File: `App/AgentActivityStrip.swift`. Presented at activity priority when a task starts (`App/ForegroundTaskController.swift:420`). Capture `notch.task-running.png`.

Header button toggles expansion (`:59-123`): PerryFaceTile 38 (tint and face by phase: caution wide when failed or confirming, icon color asleep when paused, sage happy when reporting or verifying, sage focused otherwise; `:125-140`), 12 gap. Title rowTitle 14 (one line collapsed), risk badge (section 11 font, tier color, 5 x 1 padding, 0.15 capsule) and an elapsed timer meta 11 updating each second. Detail secondary 12. Progress bar 4 tall, subtleSeparator track, accent fill, `.smooth(duration: 0.4)` on change (`:93-107`).

Controls row, indented 50 (`:256-295`), ChipStyle, icon-only when collapsed: "Pause" `pause` (working or starting), "Resume" `play` (paused; "Continue" when handed to the user), "Take over" `hand.raised`, "Try again" small primary, "Stop" `stop` destructive.

Expanded (`:142-219`): steps list up to 180 tall, each a 7 pt tier-colored dot, summary chip 13, "Can be undone" or "Can’t be undone", and verification text (success color when it starts with "Checked", caution otherwise). Empty: "Waiting for the first step." or "I didn’t change anything." Steering row: "Hold ⌃⌥ to steer · Type"; typing reveals "Steer before the next step" with "Send" (`:221-254`). Expand transition: opacity plus move from top; steering from bottom; panelStateChange.

Phase labels (`:366-377`): Ready, Starting, In progress, Paused, Needs your OK, Checking, Saving, Failed.

### 5.16 Approval [notch.approval]

File: `App/IntentCardView.swift`. Presented at approval priority (`App/IntentCardPresenter.swift:28`). Prior-build captures `notch.approval.orange.png`, `notch.approval.orange-long.png`.

Layout spacing 16: a 7 pt tier dot plus tier label in section 11 (tier color): "Reads only", "Small change", "Bigger change", "High stakes" (`:7-16`, `:31-40`). Title 15 semibold. "Affects <target>" and "Undo Yes" or "Undo No. This can’t be undone." (danger) (`:46-60`). Detail body textSecondary, 4 lines, "Show more" / "Show less" in accent when longer than 220 characters or multiline, scroll max 200 (`:62-82`). Red tier: "Type “<phrase>” to confirm. Voice can’t approve this.", the phrase in code 12 danger, a text field "Type the phrase", focused on appear (`:83-96`). Buttons right aligned, small: "Deny" (Escape), optional always-allow label (not for red), approve button primary, default label "Approve" (Return), disabled until the phrase matches (`:98-121`, `:153-157`).

### 5.17 Task question [notch.task-question]

File: `App/TaskQuestionView.swift`. Prompt title3 semibold; up to 3 InkChoice rows, first default (Return); "Stop task" right aligned in callout textSecondary (Escape).

### 5.18 Notch dialog and failure notice [notch.dialog, notch.failure-notice]

File: `App/NotchDialog.swift:78-165`. Title title3 semibold (header trait); message secondary medium textSecondary; spacing 12. One action: buttons inline right aligned (Cancel secondary, action primary or destructive) or stacked full width if they do not fit (`ViewThatFits`). Several actions: stacked full width, cancel last. With no actions, the cancel button is primary (OK-only dialog). Return confirms only for non-destructive confirmations (`App/NotchConfirmation.swift:31`).

Failure notice (`App/FailureNotice.swift:26-46`): the first sentence becomes the title, the rest the message; cancel "Dismiss"; recovery action "Open <Page> settings", "Open Accessibility", "Open Screen Recording", "Open Input Monitoring", "Open Microphone" or "Read the full answer". Settings save error: "Perry couldn’t save that setting" with "Close" (`App/Settings/SettingsPage.swift:323-330`).

### 5.19 Routine recording, review and offer [notch.routine-*]

File: `App/RoutineReviewView.swift`, `App/RoutineOffer.swift`. Recording: "<n> step(s)", "Done", "Press Esc twice to cancel. Nothing is saved." Review: "Check what I learned.", "Name this routine", numbered steps with "You do this one" and a switch "Ask me for this text each time", note "Check each step before you save. I ask for typed text each time it runs unless you turn that off for a step.", buttons "Discard", "Save & try it", "Save routine". Run confirm: "Run “<name>”", "Cancel", "Run". Offer: "Show me one thing you do often." / "Do it once while I watch. I’ll write down the steps. You check them before I save anything." / "Not now", "Show me" / "Works best for steps inside one app window. I can’t see passwords."

### 5.20 Status pill [notch.status-pill]

File: `App/NotchStatusController.swift`. Shown when the notch is closed and any of these hold: listening for the wake word, recording a routine, background tasks running, approvals waiting (`:72-74`). Black panel, bottom corners only rounded 14 (`:121-122`), min width 220, insets top = safe-area top + 7, 16 left and right, 9 bottom (`:118-120`). Items 11 medium, spacing 6, joined by "·" separators in secondaryLabel: `waveform` accent + "Listening for “Hey Perry”"; red 7 pt dot + "Recording"; `gearshape` + "1 task" / "n tasks"; `exclamationmark.triangle` + "1 needs review" / "n need review". Fade in 0.18 ease-out, out 0.16 (`:46-58`, `:131-136`). Click or VoiceOver action "Open conversation" opens the notch. Placed on the first notched screen, else the main screen (`:86`). Prior-build capture `prior-build/notch.status-pill.png`.

### 5.21 More menu and app menu [menu.more]

There is no menu bar status item. `DESIGN.md` says so, and no `NSStatusItem` exists in `App/`. The menu is reached from the `ellipsis` "More" button in the workspace (`App/NotchPresentation.swift:110-137`, `App/Home/NotchWorkspaceView.swift:411-423`) and from the app menu.

Items (`App/StatusMenuController.swift:46-69`): "Talk to Perry"; "Ask Perry…"; "Tasks (n)" (hidden at 0); "Record a routine…" or "Stop recording"; separator; "Settings…" ⌘,; separator; Debug only "Developer" with "Brain smoke test", "Failure drills", "State fixtures"; "Update Perry" (only when an update exists); "Quit Perry" ⌘Q.

### 5.22 Settings [settings.*]

Files: `App/Settings/*.swift`. Opens inside the notch workspace, sidebar replaces the rail.

Sidebar (`App/Settings/SettingsPage.swift:113-187`): "Back" with small chevron (⌘[), padding 8 x 5; groups spacing 10; group titles uppercase section 11 with 0.4 kerning: none (General, Memory), "TALK" (Voice, Dictation, Shortcuts), "CONNECT" (Brain, Apps), "TRUST" (Privacy) (`:76-81`). Rows: SymbolTile + body 13, padding 8 x 5, selected veil 0.1 radius 8. Page symbols and tints (`:50-74`): General gearshape.fill blue; Memory person.crop.circle.fill peach; Voice waveform pink; Dictation mic.fill teal; Shortcuts command blue; Brain sparkles lilac; Apps square.grid.2x2.fill pink; Privacy lock.fill teal.

Page shell: scroll, content max width 560, padding 24 h 20 v, cards spaced 24 (`:189-203`). Card: optional title section 11 textSecondary, rows on surface radius 14 with 1 pt veil 0.05 border, 4 pt vertical padding, optional footer note (`:205-237`). Row: title body 13, detail secondary textSecondary, accessory right, padding 16 x 12 (`:248-269`, `:318-321`). Divider inset 16 (`:239-246`). "Advanced" disclosures rotate a chevron 90° with snap (`:286-316`). Controls: InkSwitch, secondary small ink buttons (`:105-107`).

Page copy (exact strings):

- **General** (`App/Settings/GeneralSettingsPage.swift`): card "Notch": "Show Perry’s eyes in the notch" / "Perry’s eyes rest beside the camera. Off hides them. The notch still opens Perry and shows what it’s doing." (`:15-18`); "Quick peek on hover" / "Point at the notch to see what Perry is doing." (`:22-24`); "Sounds" / "A soft cue when Perry starts listening and when a task is done." (`:28-30`). Card "Startup": "Open at login", footer when approval is needed "Approve Perry in System Settings > General > Login Items." (`:34-35`); "Replay the intro" / "Walk through setup again. Your settings stay as they are." with "Replay" (`:47-48`). Card "Perry <version>": "Updates" with "Check for updates"; "What’s new" with "Show" (`:51-63`).
- **Memory** (`App/Settings/YouSettingsPage.swift`): "Keep notes" with "Remember between conversations" and per-category switches, footer "Stored on this Mac, never synced." (`:25-33`). "Profile" fields with placeholder "Not set", footer "Perry reads this before every answer." (`:44-51`). "What Perry remembers" list with forget buttons (`:59-87`). "Bring notes from ChatGPT or Claude": "Ask: “…”", "Copy"/"Copied", "Paste the answer", "Add to memory" / "Perry keeps the facts about you and drops the rest." with "Add notes"/"Reading…" (`:92-117`). "Erase memory" / "Every note above and your profile. Settings, history and connections stay." with "Erase all…" (`:121-123`).
- **Voice** (`App/Settings/VoiceSettingsPage.swift`): "Spoken replies": "Speak replies"; "Voice" picker "Natural voice on this Mac" / "Apple voice"; "Speed" slider 0.5 to 1.5 step 0.1 with "1.0×" readout (`:27-46`). "Captions": "Caption opacity" slider 0.55 to 1.0 step 0.05 with "90%" readout (`:52-56`). "Realtime voice" advanced (`:61`). "Download the natural voice" / "About 380 MB. It never leaves this Mac." (`:111-115`). "No natural Apple voice yet" / "In Spoken Content, open Manage Voices and download Ava (Premium). Perry switches when it arrives." (`:123-125`). "More voices" / "Premium voices are free in System Settings." (`:140`). Keys: "<Service> key" / "Saved in your Keychain." "Remove"; "Get your <Service> key" "Get key"; "Save" (`:158-179`). "Pronunciations": "says “<spoken>”", "Add", footer "Perry says these names your way and hears them better too." (`:276-305`).
- **Dictation** (`App/Settings/DictationSettingsPage.swift`): "Input": "Microphone" picker ("Automatic"), "Level" meter with "Test"/"Stop", "Language" picker ("Automatic") (`:17-45`). "Replacements": "When you say" / "Type" fields, "Add", "Remove", footer "When you say the first phrase, Perry types the second." (`:52-84`).
- **Shortcuts** (`App/Settings/ShortcutsSettingsPage.swift`): recorder rows for "Talk to Perry", "Type to Perry", "Dictate anywhere", "Open Perry" (`App/Shortcuts/ShortcutRole.swift:13-16`); "Wake word": "Say “hey Perry” to wake" / "Listens on this Mac for the phrase and keeps no transcript." (`:13-16`). Recorder copy (`App/Shortcuts/ShortcutRecorder.swift`): "Press the keys…", "Tap the keys…", "Hold the keys…" (`:52-53`); "<owner> already uses this." with "Pick another" / "Use anyway" (`:195-201`); "Custom…" (`:229`). Check row (`App/Shortcuts/ShortcutCheck.swift:51-71`): "Check that it works in other apps." "Try it"; "<gesture> now…"; "Heard it. <keys> works in other apps."; "I can’t see that key outside Perry. Turn on Input Monitoring." "Turn on".
- **Brain** (`App/Settings/BrainSettingsPage.swift`): brain chooser section first (`:15`); "Coding agents" list with status marks and "Sign in with ChatGPT under Brain above." (`:16-27`); "Status" "Check again" (`:37-38`); "Screen control" footer "Lets Perry see your screen and act in other apps." (`:41`); Advanced: "Copy sign-in"/"Copy sign-out", "Run the copied command in Terminal, then choose Check again." "Open Terminal" (`:51-65`).
- **Apps** (`App/Settings/AppsSettingsPage.swift`): "Apps" footer "Connections stay in this Mac’s Keychain. Each app starts read-only. Perry asks before it changes anything." (`:13`); "App skills": "Skills folder" "Open", "No app skills are installed yet.", footer "Skills are notes Perry reads when you use the matching app." (`:26-32`); "Installed skills (n)" (`:39`).
- **Privacy** (`App/Settings/PrivacySettingsPage.swift`): "Permissions" rows with "Turn on…", footer "Turning on Screen Recording may ask you to quit and reopen Perry." (`:15`, `:91-102`). "Cloud brains": "Hide personal details" / "Before a message leaves this Mac, Perry swaps names, emails, phone numbers, card numbers, addresses and keys for placeholders. Perry puts the real details back in the reply.", footer "Screenshots are sent as they are. Brains on this Mac always see the real details." (`:24-27`). "Work folder" "Choose…", footer "File tasks stay inside this folder." (`:31-33`). "Always blocked" list, footer "Perry never looks at or acts in these apps. Banking, sign-in, payment and checkout windows are refused the same way, in any app." (`:36`). "Export and report": "Activity log" "Export…"; "Diagnostics" / "Setup and permission details only, never your messages, files, transcripts or memories." "Export…"; "Report a problem" "Report…" (`:51-61`). "Erase all Perry data" / "Deletes tasks, history, memory, approvals, preferences, saved sign-ins, downloaded brains and voices, temporary files and the ~/PerryDemo folder." "Erase all…" (`:64-66`).

Note: the prior-build settings captures use horizontal tabs (General, Voice, Models, Apps, Memory, Safety). The current code uses the grouped sidebar above. Follow the code.

### 5.23 Onboarding [onboarding.*]

Files: `App/Onboarding/*`. Runs inside the notch in onboarding mode, 560 wide (section 4.3). Order (`App/Onboarding/OnboardingDirector.swift:6-8`): **hello, brain, access, interview, firstGoal**.

Shell (`App/Onboarding/OnboardingNotchView.swift:15-62`): a 32 pt top row: "Back" link (hidden on the first beat) left, progress dots centered (hidden on hello), `xmark` "Close" right. Progress (`App/Onboarding/OnboardingParts.swift:114-122`): capsules 6 tall, spacing 6, current 18 wide accent, past 6 wide text 0.7, future text 0.4; label "Step n of 5"; animated with progress (0.32 s). Content padded 24 h, max 560. Beat layout (`OnboardingParts.swift:15-35`): art zone 56 tall, title display 26 serif, message input 15 max width 400 6 pt below.

Beat transition (`OnboardingNotchView.swift:53-62`): insertion from x +36 (forward) or -36 (back), blur 4, opacity 0; removal to x -24 or +24, blur 4, opacity 0, with exit timing (0.18 s). Beat change animates with enter (0.5 s). Reduced motion: opacity only, panelStateChange.

1. **hello** (`App/Onboarding/OnboardingBeats.swift:63-125`, `App/Onboarding/HelloGreetingView.swift`): the "hello." ink lettering draws itself in a 440 x 220 canvas, shown max 340 wide, 96 to 116 tall. Timeline (`HelloGreetingView.swift:21-28`): arrival 0 to 0.42 s, writing 0.42 to 2.45 s, lift 2.45 to 2.74 s, crouch 2.78 to 2.92 s, leap 2.92 to 3.36 s, total 3.4 s; the period dot appears over 0.16 s after the lift. Stroke base width 8.2 with pressure that thickens on downstrokes (`:16-36`). A 56 pt character writes it, crouches, and leaps off the top. Click skips to the end. Then, after the lift: "I’m Perry. I live in your notch.\nWhat should I call you?" (input 15, textSecondary, centered, line spacing 3), a 220 x 40 name field (surface, radius 22, accent 0.5 border when focused, placeholder "Your name"), and a large primary "Continue" (Return). Each enters with LateEntrance delays 0.06, 0.1, 0.14 s. A 30 pt happy character peeks down from the notch (spring duration 0.55 bounce 0.35, delay 3.55 s, `HelloGreetingView.swift:160-185`). Accessibility label "Hello".
2. **brain**, "Your setup" or "Choose a brain" (`App/Onboarding/SetupBeat.swift:98-309`): rows "Brain" (sparkles, lilac) with "Connect" / "Change", and "Voice" (waveform, pink) with play sample, "Download", "Get Ava", "Get key", "On-device voice, 380 MB", "Apple Premium voice". Priority picker "Recommended", "Best quality", "Most private"; chooser tabs "Cloud", "On this Mac". Status lines "Looking for your brains…", "On this Mac. Ready.", "Downloading, n%.", "On this Mac. Nothing leaves it.", "Waiting for sign-in…", "Connect ChatGPT", "Looks good", "Sign in, press Create key, then Copy." Buttons "Done", "Cancel", "Skip". Sample line "Hi <name>, this is how I sound."
3. **access**, "I need two permissions." (`App/Onboarding/OnboardingBeats.swift:146-190`): rows Accessibility "So I can read and click in your apps." and Screen Recording "So I can see what you see. I’ll restart once.", each "Turn on" or granted; "Continue"; "Not now". Spoken: "I need two permissions in System Settings. I’ll show you where." (`OnboardingDirector.swift:124`). Skipped automatically when already granted (`:135`).
4. **interview** (`App/Onboarding/InterviewBeat.swift`): "Did I say <name> right?" with a play button "Hear Perry say your name", "Yes"/"Save", "Not quite", field "For example, Hrid-yah". Then questions: "Tell me about yourself. What do you do, and what do you want to learn first?", "What’s your work?", "Which apps do you use most?", "What do you want to learn first?" (`Packages/PerryBrain/Sources/PerryBrain/Prompt/ProfileExtraction.swift:16-23`), answered by mic ("Tap the mic to answer.", "Listening…", "Thinking…") or typing ("Type or tap the mic"), "Continue", "Type", "Skip", privacy line "I keep notes on this Mac. You can delete them any time." Then "Do you use ChatGPT or Claude?" / "I can open it and read what it remembers about you." with "Neither"; "Can I open <service> and read your memory?" / "I’ll open its memory page and read it. I won’t change anything." "Open <service>", "Not now"; "Reading what <service> remembers…" / "If it asks you to sign in, sign in and I’ll carry on." "Skip"; "Did I get that right?" with "That’s right", "Type", "What should I change?"
5. **firstGoal** (`App/Onboarding/FirstGoalBeat.swift`): "What do you want to learn first?" or "Shall we start with <goal>?", field "Figma auto layout, Spanish, SQL", "Type", "Start", "Not now". Closing: "I’m up here whenever you need me." / "Hold ⌃⌥ any time to talk to me."

The prior-build onboarding captures in `prior-build/onboarding-old/` show an older order (greet, firstTalk, screenAccess, brainChoice, practice, finale). Use them for visual style only.

### 5.24 Permission helper [permissions.helper]

Files: `App/Permissions/PermissionHelperPanel.swift`, `App/Permissions/SettingsWindowTracker.swift`. A 420 x 200 card (`:5`) that flies in from the notch (from 60% size at the source, 0.42 s, 0.18 s reduced; fade out 0.18 s) and docks to the bottom of the System Settings window (min width 280) (`:26-45`, `SettingsWindowTracker.swift:111-118`). Crown black fill radius 22. Lead disc `arrow.up` accent that bobs 3 pt (ease-in-out 0.6 s forever), or `arrow.clockwise` caution for restart (`:143-148`, `:163`). Titles (`:175-180`): "Turn on Perry in the list above.", "Perry isn’t in the list yet.", "Reopen System Settings.", "Move Perry to Applications first.", "Restart Perry to finish.", "Perry has access." Subtitles (`:187-191`): "Not there? Drag me in.", "Drag Perry in again.", "Then turn on Perry in <pane>.", "Then open it from there and try again.", "Choose Quit & Reopen if macOS asks, or restart here." A draggable app tile "Perry. Drag into the list in System Settings." (32 pt icon on chip, radius 14; `App/Permissions/AppBundleDragView.swift:92-123`). Buttons "Reopen list", "Open System Settings", "Restart Perry"; note "macOS will ask for your password."

Port decision: Windows and Linux have no per-app privacy panes for accessibility and screen capture in the same form. Keep the card for whichever OS prompt exists (Wayland portal consent on Linux; none needed on Windows for UI Automation), and drop the drag tile.

### 5.25 Cursor overlay: companion, pointing, ink, captions [overlay.*]

Files: `Packages/PerryOverlay/Sources/PerryOverlay/*`. One transparent overlay per screen.

- **Companion [overlay.companion]**: the character at 24 pt beside the pointer (+20, +24) (`OverlayHost.swift:5-7`, `CompanionFollower.swift:252`). Visible only during an active spatial interaction. Idle has no follower (`DESIGN.md` "Surface hierarchy" 2). Follows with spring 0.2/0.6 (`PerryTypes.swift:23`, `CompanionFollower.swift:259`). Mood follows voice and buddy state.
- **Task bubble [overlay.task-bubble]**: 11 semibold black text on white, padding 9 x 5, radius 7, shadow, max 300 wide, beside the pointer; text changes ease-out 0.16 (`CaptionLayer.swift:134-184`). Strings: "Working on your request", "Speaking", "Answer ready" (2.5 s).
- **Guide highlight [overlay.guide-highlight]**: control glow around the target rect + 6 pt; corner radius `clamp(min(w, h) x 0.05, 10, 30)`; 5 accent strokes 5 to 1 pt wide stacked inward, 1.4 pt border at 0.78; pulses 4 times with ease-in-out 0.82 s autoreverse, blur 0.9 to 0.45 and opacity 0.68 to 0.92 (`InkLayer.swift:183-215`). Label chip: 11 semibold white on black 0.72 (`InkLayer.swift:97-105`). The companion parks at the target. Capture `overlay.guide-highlight.png` shows this on "Dark" in System Settings.
- **Ghost cursor [overlay.ghost-cursor]** (Do it for me): a working-mood character 30 pt whose tip sits on the click point, accent glow r10, travel spring 0.16/0.72, appears with opacity plus scale 0.92 (`GhostCursor.swift:22-40`).
- **Ink marks [overlay.ink]**: scribble (line width 5 default, 4.5 for arrows), rectangle and ellipse loops (4 pt, fill 0.05), default lifetime 6 s, color #9CCBB6 unless given (`GuidanceModels.swift:86-249`). Draw-on duration: scribble `clamp(duration x 0.20, 0.35, 1.2)` ease-in-out; loops `clamp(duration x 0.22, 0.38, 0.95)` ease-out (`InkLayer.swift:151-176`, `:258-262`, `:437-441`). Stroke width varies along the path (`InkStroke.widths`). Appear and disappear: opacity plus scale 0.98, ease-out 0.18. Captions: 11 semibold rounded, white bubble at caption opacity (default 0.9, `PerryTypes.swift:217`), radius 7, max 340, placed by `CaptionPlacer` to avoid other rects.
- **Circle-to-ask [overlay.selection]**: hold ⌥⌘ and drag (`App/SpatialSelectionController.swift:74`). A fading red trail (selection #DB473D) follows the drag; on release it snaps to a rect with fill 0.10, 2.4 pt stroke at 0.92 and a glow, plus a label of the element name; the trail dims to 0.35 (`InkLayer.swift:58-115`). Snap animates ease-out 0.16. Status: "Area selected. Tell Perry what to do there." Spoken: "I have <label>." or "I have the area you circled."

---

## 6. Motion catalogue

### 6.1 Spring conversion

SwiftUI `spring(response: r, dampingFraction: z)` with mass 1 means stiffness k = (2π / r)², damping c = 4π z / r. Examples: open 0.36/0.78 gives k 304.6, c 27.2. close 0.30/0.95 gives k 438.6, c 39.8. resize 0.32/0.90 gives k 385.5, c 35.3. glide 0.32/0.86 gives k 385.5, c 33.8. `spring(duration: d, bounce: b)` is response d with damping fraction 1 - b. `snappy(duration: 0.16)` is approximately spring response 0.16, damping fraction 0.85. `.smooth(duration: 0.4)` is response 0.4, damping 1.

### 6.2 Theme motion tokens (`App/PerryTheme.swift:96-109`)

| Token | Curve | Used for |
|---|---|---|
| panelStateChange | ease-out 0.16 s | composer border, strip expand, reduced beat change |
| snap | snappy 0.16 s | hover and press feedback, disclosure |
| glide | spring 0.32 / 0.86 | page switch, switch knob |
| enter | cubic-bezier(0.23, 1, 0.32, 1) 0.5 s | onboarding beat change, late entrances |
| exit | cubic-bezier(0.23, 1, 0.32, 1) 0.18 s | beat removal |
| progress | cubic-bezier(0.23, 1, 0.32, 1) 0.32 s | onboarding progress dots |
| draw | cubic-bezier(0.65, 0, 0.35, 1) 0.9 s | onboarding sketches drawing on |
| open | spring 0.36 / 0.78 | notch expand |
| close | spring 0.30 / 0.95 | notch collapse |
| resize | spring 0.32 / 0.90 | notch size changes between modes |
| contentIn | ease-out 0.16 s, delay 0.04 s | content fade in after expand |
| contentOut | ease-out 0.10 s | content fade out before collapse |
| reduced | ease-in-out 0.15 s | reduced motion replacement |
| reducedResize | ease-in-out 0.18 s | reduced motion resize |

Overlay tokens (`Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:22-25`): feedback ease-out 0.14; travel spring 0.2/0.6; travelFast spring 0.16/0.72; ambientPulse ease-in-out 0.82.

### 6.3 Notch expand and collapse

The surface (`App/Notch/NotchShape.swift:40-53`) is canvas #1B1B1A, overlaid by a black crown gradient from the top (solid down to `cameraInset + 8`, fading over 80 pt), clipped to the notch shape, with the rim and lift shadows.

Notch shape path (`App/Notch/NotchShape.swift:18-36`): top corners flare outward (quad curve from the top edge to `(top, top)`), sides straight, bottom corners rounded by `bottom`. Closed: top 6, bottom 14. Open: top 18, bottom 22. Both radii animate.

Expand (`App/SessionPanelPresenter.swift:45-58`, `App/CompactConversationView.swift:38-76`):
1. The panel orders front (activating Perry for click or hotkey opens, not for peeks and voice).
2. `open = true` with spring open (0.36/0.78): the shape grows from the closed size (hardware notch width + 12, notch height) to the mode size, and radii go 6/14 to 18/22. The shadow switches on.
3. At the same time `contentShown = true` with contentIn (ease-out 0.16, delay 0.04): content fades in and slides from y -8 to 0.

Collapse (`SessionPanelPresenter.swift:75-111`): content fades out with contentOut (0.10 s), then on completion the shape shrinks back with close (spring 0.30/0.95), then the panel orders out and the resting eyes return. Focus returns to the previously frontmost app.

Keyboard-initiated opens and closes skip all animation (`SessionPanelPresenter.swift:23`, `:47-55`, `:77-85`).

Mode changes (peek to workspace, entry to entry, content height changes) animate the size with resize (0.32/0.90) (`App/CompactConversationView.swift:76`). The first measured height applies without animation (`:107-109`, `:287-289`).

Reduced motion: no grow; the shape is drawn at full size from the start and fades with reduced (0.15 s) (`App/CompactConversationView.swift:38`, `:74`; `SessionPanelPresenter.swift:56-57`).

Timing target from `DESIGN.md`: feedback 100 to 150 ms, panel arrival 180 to 240 ms, shorter dismissal.

### 6.4 Other motion

| What | Motion | Source |
|---|---|---|
| Eyes hover swell | spring 0.30/0.72 in, 0.26/0.95 out | `App/Notch/NotchEyes.swift:93` |
| Eyes wing grows when active | spring 0.30/0.82 | `App/Notch/NotchEyes.swift:211` |
| Eyes mood change | ease-in-out 0.2 s; to asleep 0.4 s | `NotchEyes.swift:102`, `:135` |
| Blink | lid to 0.08 over 0.075 s and back 0.075 s; double blink 0.03 s apart | `NotchEyes.swift:153-160` |
| Glance | ease-in-out 0.22 s to (±2, 1), hold 0.9 s, back 0.22 s | `NotchEyes.swift:162-170` |
| Rail selection pill | matched geometry slide under glide | `App/Home/NotchWorkspaceView.swift:455-461` |
| Page switch | opacity + 6 pt rise, glide | `NotchWorkspaceView.swift:47`, `:507-509` |
| Rail count | numeric text roll | `NotchWorkspaceView.swift:440` |
| Listening meter | ease-out 0.08 per level change | `App/Notch/NotchListeningView.swift:83`, `:97` |
| Progress bar | smooth 0.4 s | `App/AgentActivityStrip.swift:106` |
| Strip expand | opacity + move, panelStateChange | `App/AgentActivityStrip.swift:27-37` |
| Queue rows | opacity + move from bottom | `App/Home/HomeConversationView.swift:212` |
| Status pill | fade in 0.18 ease-out, out 0.16 | `App/NotchStatusController.swift:51`, `:132` |
| Resting eyes on open | fade 0.08 s | `App/Notch/NotchPresence.swift:273` |
| Companion travel | spring 0.2/0.6 | `CompanionFollower.swift:259` |
| Pointer travel (ghost cursor) | spring 0.16/0.72 | `GhostCursor.swift:40` |
| Guide glow pulse | 4 x ease-in-out 0.82 s autoreverse | `InkLayer.swift:212-214` |
| Ink draw-on | section 5.25 | `InkLayer.swift:151-176` |
| Task bubble text | ease-out 0.16 | `CaptionLayer.swift:184` |
| Hello lettering | section 5.23 | `HelloGreetingView.swift:21-28` |
| Notch peek character | spring duration 0.55 bounce 0.35, delay 3.55 s | `HelloGreetingView.swift:176` |
| Permission card fly-in | 0.42 s (0.18 reduced), fade out 0.18 | `PermissionHelperPanel.swift:40`, `:58` |
| Permission arrow bob | ease-in-out 0.6 s forever, 3 pt | `PermissionHelperPanel.swift:143-144` |
| Lead spinner | linear 0.9 s per turn | `App/IconViews.swift:126` |
| Text streaming | no animation; text replaced as it arrives | `App/Home/HomeController.swift:381-390` |

---

## 7. Sound cues

Files in `App/Resources/Sounds/`, CAF, played at volume 0.45 (`App/SoundPlayer.swift:26-35`). Muted when the "Sounds" preference is off or any Focus mode is on (`:28-29`, `:65-75`).

| File | Length | Plays when | Source |
|---|---|---|---|
| wake.caf | 0.61 s | Perry wakes for a request; the wake word is heard | `App/AppController.swift:302`, `App/VoiceController.swift:515` |
| send.caf | 0.43 s | a foreground task starts running | `App/ForegroundTaskController.swift:249` |
| receive.caf | 0.75 s | an approval is requested; a task reaches awaiting approval | `App/IntentCardPresenter.swift:72`, `App/SoundPlayer.swift:55-58` |
| done.caf | 0.90 s | a session reports a completed outcome; a guide completes | `App/SoundPlayer.swift:49-50`, `App/GuideSessionCoordinator.swift:308` |
| fail.caf | 0.77 s | a session fails; a guide ends incomplete; talk fails | `App/SoundPlayer.swift:53-54`, `GuideSessionCoordinator.swift:308`, `App/Talk/TalkSession.swift:145` |

Repeated transitions within the same state do not replay (`App/SoundPlayer.swift:45-62`). Durations measured with `afinfo`. Ship the same files, converted to OGG or WAV.

---

## 8. Keyboard, pointer and focus

### 8.1 Global gestures (defaults, `App/Shortcuts/Gesture.swift:78-81`)

| Role | Default | Alternatives offered | Source |
|---|---|---|---|
| Talk to Perry | hold ⌃⌥ | hold fn, hold ⌥ + right ⌥ | `App/Shortcuts/ShortcutRole.swift:40-41` |
| Type to Perry | double-tap ⌃ | double-tap ⌥, double-tap ⌘ | `ShortcutRole.swift:42-43` |
| Dictate anywhere | hold fn | ⌥⌘Space, double-tap Caps Lock, hold ⌃⌥⌘ | `ShortcutRole.swift:44-45` |
| Open Perry | ⌥⌘P | ⌥⌘O, ⌃⌘P, ⌃⌘O | `ShortcutRole.swift:46-47` |
| Toggle notch | ⌃⌘Space | fixed | `App/Notch/NotchPresence.swift:194-200` |
| Circle-to-ask | hold ⌥⌘ and drag | fixed | `App/SpatialSelectionController.swift:74` |

Timing (`App/Talk/ModifierHoldMonitor.swift:46-50`): hold commits after 0.12 s; double-tap window 0.35 s; a tap must be shorter than 0.25 s.

Port mapping (a decision): ⌃ to Ctrl, ⌥ to Alt, ⌘ to Win on Windows and Super on Linux. Check conflicts: Win+Alt is used by Xbox Game Bar shortcuts; Ctrl+Alt holds are safe on Windows but some Linux desktops bind Ctrl+Alt+arrows. The fn key is invisible to software on most PC keyboards, so the dictate default needs a new value. Wayland blocks global key hooks without a portal; this needs an owner decision.

### 8.2 In-notch keys

| Key | Action | Source |
|---|---|---|
| Escape | dismiss the current entry, else close the notch; in other apps only cancels a pending peek | `App/Notch/NotchPresence.swift:180-193` |
| Return | default button: send, Done, first choice, approve (non-destructive only) | various `.keyboardShortcut(.defaultAction)` |
| ⌘Return | send from composer | `App/Home/WorkspaceComponents.swift:65` |
| ⌘N | new conversation | `App/Home/NotchWorkspaceView.swift:153` |
| ⌘F | focus search | `NotchWorkspaceView.swift:195-197` |
| ⌘1 to ⌘5 | Tasks, Routines, Files, Suggestions, History | `NotchWorkspaceView.swift:162-166` |
| ⌘[ | Home, and Back from Settings | `NotchWorkspaceView.swift:491-492`, `App/Settings/SettingsPage.swift:132` |
| ⌘, | Settings | `App/StatusMenuController.swift:58` |
| ⌘Q | Quit | `StatusMenuController.swift:67` |
| Esc twice | cancel routine recording | `App/RoutineReviewView.swift:90` |

### 8.3 Focus

- Initial focus: composer on open (`App/Home/WorkspaceComponents.swift:49-53`); name field on hello; phrase field on red approvals (`App/IntentCardView.swift:125-128`); steering field when the strip expands (`App/AgentActivityStrip.swift:43-48`); "Back" in the target chooser.
- Focus ring: 2 pt accent everywhere (InkButton, RailRow, Chip, InkChoice, InkSlider).
- Voice and peek open the notch without activating Perry; the panel becomes key without stealing app activation (`App/SessionPanelPresenter.swift:66-69`). Mouse passage across the notch must not steal focus (`DESIGN.md`). On close, the previous app is reactivated (`SessionPanelPresenter.swift:103-110`).
- Tab order follows layout: rail header, search, new conversation, links, threads, helpers, footer, then the main page. No explicit focus order is set; SwiftUI's default applies.

### 8.4 Pointer

- Hover: rows and icon buttons veil 0.05 to 0.08; ink buttons 0.06; tooltips via `.help`.
- Drag: files from Files page out to any app; files into the composer; the Perry app tile into System Settings; circle-to-ask drag.
- First click on the notch panel acts immediately (`App/CompactConversationView.swift:7-9`, `App/NotchPresentation.swift:106-108`).

---

## 9. Accessibility and reduced motion

Labels and hints (selection; all are verbatim):

- Notch eyes and characters: hidden from accessibility (`App/Notch/NotchEyes.swift:212`, `PerryCharacter.swift:342`).
- Status pill: label joins "Listening for Hey Perry", "Recording a demonstration", "n background task(s)", "n awaiting approval"; role button; action "Open conversation" (`App/NotchStatusController.swift:111-116`, `:182-188`).
- Listening: hint "Sends what you said"; "Send now"; "Cancel"; announcements "Listening", "Sending. Thinking" (`App/Notch/NotchListeningView.swift:33-72`).
- Peek rows: "<title>. <status>" (`App/Notch/NotchPeekView.swift:198`).
- Rail: "Home", "New conversation", "New helper", "Search conversations", selected trait on the current link (`App/Home/NotchWorkspaceView.swift:120-451`). Mode chip "Mode: <mode>".
- Guide: "Guide step position" value "Step n"; "Current control" value label; hints "Tell Perry you finished this step", "Hand the rest of this task to Perry"; "More step options"; "Start at step n" (`App/GuideControlsView.swift:63-136`).
- Approval: "Risk: <tier>"; "Confirmation phrase" hint "Type the phrase shown to approve this action" (`App/IntentCardView.swift:40`, `:94-95`).
- Task strip: "Expand task details" / "Collapse task details" with value "<title>, <phase>, <detail>, n percent complete"; "Task step i of n"; "Pause task", "Resume task", "Take over this step", "Stop task", "Send steering instruction" (`App/AgentActivityStrip.swift:114-290`).
- Settings sidebar group "Settings"; permission rows "<name> permission granted", "Turn on <name> permission", "Checking <name> permission" (`App/Settings/PrivacySettingsPage.swift:95-102`).
- Onboarding: progress "Step n of 5"; hello "Hello" image.
- Storage errors and composer notices are announced (`App/Home/NotchWorkspaceView.swift:86-91`).

Reduced motion, everywhere it is checked:

| Behavior | Reduced form | Source |
|---|---|---|
| Notch expand | full-size shape, 0.15 s ease-in-out fade | `App/CompactConversationView.swift:38`, `:74-76` |
| Content slide | none | `CompactConversationView.swift:67` |
| Page switch | opacity only | `App/Home/NotchWorkspaceView.swift:47`, `:508` |
| Eyes | no look offset on hover, no blink, no glance | `App/Notch/NotchEyes.swift:92-95`, `:119-120` |
| Character | 8 fps, no lean, stretch or hop, fixed blink open | `PerryCharacter.swift:202`, `:251-253`, `:572` |
| Onboarding beats | opacity only; hello shows the finished frame | `OnboardingNotchView.swift:50`, `:54`, `HelloGreetingView.swift:197` |
| Ink and glow | drawn at full immediately, weaker glow, no pulse | `InkLayer.swift:206-213`, `:258-259` |
| Buttons | no press scale | `App/InkButtonStyle.swift:55`, `:252` |
| Typing dots, meter | frozen or not animated | `NotchPeekView.swift:242-243`, `NotchListeningView.swift:83` |
| Permission card | fade only, no bob | `PermissionHelperPanel.swift:40`, `:132` |

Increase Contrast and Reduce Transparency: no code reads them (no matches for `IncreaseContrast`, `colorSchemeContrast` or `ReduceTransparency` in `App/` or `Packages/`). `DESIGN.md` asks for stronger edges under Increase Contrast. Surfaces are already opaque, so Reduce Transparency is satisfied by default. The port should map Windows High Contrast and GNOME high-contrast to stronger separators at least.

---

## 10. Notch-specific behavior and the no-notch decision

### 10.1 What depends on the hardware notch

- Closed shape width and height come from the camera housing (`App/Notch/NotchLayout.swift:21-22`, `NotchGeometry.swift:11-16`).
- `cameraInset` (top spacer) is the housing height (`NotchGeometry.swift:9`).
- Resting eyes sit in a wing to the right of the housing (`NotchEyes.swift:182-202`).
- Hover zone and click rect are built from the housing plus ears (`NotchGeometry.swift:18-40`).
- The status pill drops below the housing (`App/NotchStatusController.swift:118`).

### 10.2 What the Mac app does without a notch (code facts)

- Hover zone and click rect: a 120 pt wide strip, menu-bar tall (min 24), centered at the top of each screen (`App/Notch/NotchGeometry.swift:30-31`, `:37`).
- Closed shape: that same 120 x menu-bar rectangle, so the expanded notch grows from a small black tab at top center (`App/Notch/NotchLayout.swift:23-24`).
- `cameraInset` is 24 (`NotchGeometry.swift:9`), so content starts 24 pt below the top edge.
- Resting eyes: the panel exists on every screen, but on a screen without a notch the plate and eyes are drawn **only while the mood is active** (listening, working, needsYou) (`App/Notch/NotchEyes.swift:193`). At rest, nothing is visible. When shown, the plate is 150 pt wide (`NotchEyes.swift:183`) and is not offset by half a wing (`:187-189`).
- External displays: zones, eyes panels and click rects are computed for every screen (`App/Notch/NotchPresence.swift:126`, `:239`). The notch panel opens on the screen under the pointer (`App/SessionPanelPresenter.swift:153`, `NotchGeometry.swift:52-57`). Functionality is not hidden on external displays, per `DESIGN.md`.
- The status pill uses the first notched screen, else the main screen, not the screen under the pointer (`App/NotchStatusController.swift:86`).
- Lab override: `PERRY_LAB_NOTCH_INSET` fakes a 200 pt wide notch of the given height in debug builds (`App/Notch/NotchLayout.swift:26-31`).

The Mac mini used for lab runs has a 1920 x 1080 display without a notch, so its captures would show this fallback.

### 10.3 Decisions the port needs

1. **Resting presence on a notchless screen.** The Mac shows nothing at rest. Options: keep that (closest to the Mac), or show a small 120 x 24 black tab with eyes at rest (closer to the brand). Recommendation: show the tab with eyes, because Windows and Linux users have no hardware cue to point at, and the hover peek is undiscoverable otherwise.
2. **Top-edge collisions.** Windows has no top menu bar; the tab would overlap the title bar of maximized windows. GNOME has a top bar; KDE usually has a bottom panel. Decide whether the tab sits over app content or inside a reserved strip.
3. **Taskbar or tray entry.** The Mac has no status item (`DESIGN.md`). Windows users expect a tray icon for Quit and Settings. Decide whether to add one.
4. **Multi-monitor.** Keep per-screen zones and open on the screen under the pointer.
5. **Wayland.** Global pointer and key monitoring, always-on-top overlays and capture exclusion are limited under Wayland. Decide whether to support X11 only at first.

---

## 11. Reference captures

### 11.1 What was captured this session

Live capture on the Mac mini was **not possible**. The mini was at the macOS login screen (verified by a capture through the cua Space `mini`). Its password is not in the envsync vault, and the request for it timed out. `screencapture` over plain `ssh mac-mini` also fails ("could not create image from display"). No GUI was driven on this MacBook.

The mini does hold a runnable signed build at `~/Honey/perry-test/build/debug-p1/Build/Products/Debug/Perry.app` (Nov 5 12:03, team-signed, hardened runtime). Section 11.4 gives the commands to capture every state once the mini is unlocked.

### 11.2 Current-build references (real, from the repo)

All in `docs/port/ui-reference/`. Each was opened and checked against its name.

| File | Shows | Origin |
|---|---|---|
| notch.guide-step.png | Guide step 2, "Choose the project folder in the sidebar.", Done and Do it for me | `.github/assets/guide.png`, composited on a backdrop |
| notch.task-running.png | Running task "Preparing meeting notes", progress, Pause, Take over, Stop, steering hint | `.github/assets/task.png` |
| ws.conversation.png | Workspace with rail and a conversation "Project notes", composer with Window chip | `.github/assets/ask.png` |
| ws.routines.populated.png | Routines page with a saved routine and Run now | `.github/assets/routines.png` |
| notch.peek.empty.png | Hover peek welcome "Hold ⌃⌥ and ask me anything" on a notched MacBook | frame 19 of `.github/assets/demo.webp` |
| ws.home.png | Resting workspace "Evening, Hridya." with composer and mode chip | demo frame 39 |
| ws.home.typing.png | Composer with typed text and the send button | demo frame 59 |
| ws.conversation.working.png | Conversation with "Preparing a guide…", "Working on it" and Stop | demo frame 79 |
| notch.guide-step.target-sidebar.png | Guide step 1 "Appearance" with the target glow on the sidebar row | demo frame 118 |
| overlay.guide-highlight.png | Guide step 2 "Dark", glow ring on the Dark tile, parked companion, label chip | demo frame 158 |
| rec.notch-expand-guide.webp | 15 s clip: peek, notch expands to the workspace, typing, guide preparing, step 1 and 2 pointing | demo frames 8 to 185 |

`demo.webp` is a real screen recording, sped up in places (`README.md`). Frames are 960 x 540.

Other repo images: `.github/assets/banner-dark.svg`, `banner-light.svg` (wordmark art) and `social-preview.png` (hello artwork in the notch, composited). `scripts/fixtures/guide-drill.png` is a drill target, not Perry UI. `launch/perry-demo-1080p.mp4` and `launch/perry-film-x.mp4` are launch films; they were not reviewed frame by frame.

### 11.3 Prior-build references (real, older UI)

`docs/port/ui-reference/prior-build/` holds 39 captures copied from the mini at `~/Honey/perry/docs/evidence/first-impressions/before/notch/` and `phase-5/`, dated 2026-10-26. They are real renders of the notch panel from an earlier build. Differences from current code: settings used horizontal tabs, the rail said "Perrys" instead of "Helpers", and the composer chips differed. Use them for spacing, type and color, and use this spec for structure and copy. Names follow the surface IDs:

`notch.approval.orange`, `notch.approval.orange-long`, `notch.dialog.inline`, `notch.dialog.ok-only`, `notch.dialog.stacked`, `notch.failure-notice`, `notch.guide-step`, `notch.guide-question`, `notch.routine-review`, `notch.task-running`, `notch.task-failed`, `notch.task-question`, `notch.task-question.long`, `notch.task-question.bare`, `notch.status-pill`, `ws.home`, `ws.conversation`, `ws.conversation.narrow`, `ws.files.empty`, `ws.history.empty`, `ws.routines.empty`, `ws.routines.populated`, `ws.suggestions.empty`, `ws.tasks.empty`, `ws.whats-new`, `ws.helper-editor.new`, `ws.helper-editor.existing`, `settings.general`, `settings.voice`, `settings.memory`, `settings.apps`, `settings.apps.tall`, `settings.brain`, `settings.brain.model-profiles`, `settings.brain.acp-agent`, `settings.brain.acp-registry`, `settings.privacy`, `settings.privacy.alt`, `settings.privacy.narrow`.

`prior-build/onboarding-old/` holds 11 onboarding captures of the older flow (section 5.23).

### 11.4 Not captured, with reasons

Live capture of the current build was blocked for every state by the locked mini. States with no current or prior capture at all:

| Surface or state | Reason |
|---|---|
| notch.resting (eyes, all moods incl. asleep, hover swell) | mini locked; no existing capture |
| notch.peek with rows; peek conversation | mini locked |
| notch.listening, notch.thinking, notch.speaking, notch.voice-failed | mini locked; needs microphone |
| notch.task-paused, task expanded with steps and steering field | mini locked |
| notch.approval.red (typed phrase) | mini locked |
| notch.guide-map | mini locked |
| notch.routine-recording, notch.routine-offer | mini locked |
| ws.target-chooser, ws.files with items, ws.history with items, ws.suggestions with cards, ws.tasks with records | mini locked |
| settings.* in the current sidebar layout (all 8 pages) | mini locked |
| onboarding.hello, .brain, .access, .interview, .firstGoal (current flow) | mini locked |
| permissions.helper | mini locked; also needs System Settings |
| overlay.companion, overlay.task-bubble, overlay.ghost-cursor, overlay.ink, overlay.selection | mini locked |
| No-notch fallback on any surface | mini locked (the mini's 1080p display would show it) |
| Menu (menu.more) | mini locked |

To capture once the mini is unlocked, run from a cua Space shell on the mini (plain ssh cannot capture the screen):

```sh
cd ~/Honey/perry-test
export PERRY_APP=$PWD/build/debug-p1/Build/Products/Debug/Perry.app
scripts/lab/perry-drive.sh launch --perry-debug-surface settings      # or onboarding, session, activity,
                                                                       # guide-controls, history, notch, intent-card
scripts/lab/perry-drive.sh launch --perry-debug-state approval-red    # or running, paused, failed, loading, ...
screencapture -x ~/perry-capture.png
scripts/lab/record.sh notch-expand 8
```

Surfaces and states are listed in `App/DebugLaunchSeams.swift` and `App/DebugStateFixtures.swift:7-22`. `perry-drive.sh launch` sets `PERRY_ALLOW_SCREEN_CAPTURE=1`, which is required, because Perry windows are otherwise excluded from capture (`Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift:209-211`).

---

## 12. The website's web rendering of the notch

`website/src` holds a working HTML, CSS and JavaScript rendering of Perry's notch. `website/DESIGN.md` says the app is the source of truth and the site must follow it.

What it covers:
- **Notch and eyes** (`website/styles/site.css:118-152`, `website/src/main.js:43-80`, `website/src/ink/eyes.js`): black crown with radial-gradient shoulders, a 38 px wing, two capsule eyes 7 x 12 #F4F1E8 with a sage glow 0.3. Moods listening (8 x 14 sage, glow 0.55), needs (14 tall #FF9F0A, no glow), asleep (2.5 px at 0.6). Hover swell +6 x +4. Blink 3.2 to 7.5 s with 15% doubles. These match `App/Notch/NotchEyes.swift` exactly.
- **Workspace** (`website/index.html:278-306`, `website/styles/site.css:550-600`, `website/src/workspace.js`, header comment "Mirrors NotchWorkspaceView and NotchShape"): open size 780 x 520, open radius 22, rim gradient 0 to 0.16, the two-layer lift shadow, content fade 0.16 s ease-out with 0.04 s delay, rail with brand, search, new conversation, the five links with matching tints, Recent, Apps and Settings footer, separator #343432. The main area answers FAQ questions from page copy (`workspace.js:5-26`). It is not wired to any real data.
- **Mascot** (`website/src/mascot.js`): mirrors the character geometry and moods open, wide, focus, happy, closed.
- **Guide** (`website/src/guide.js`): Perry flies to an element and circles it in guide ink.

Fidelity gaps found:
- Rail width is 212 px on the site (`site.css:587`) against 184 pt in the app (`App/Home/NotchWorkspaceView.swift:29`).
- Closed notch radius is a 12 px bottom radius (`site.css:122`) against the app's closed shape 6 top and 14 bottom.
- The open transition is a CSS spring approximation, 0.47 s with `--spring-open` (`site.css:561`), not the exact spring 0.36/0.78.
- The site's guide draws a hand-inked circle. The app's guide target is a rectangular glow ring (section 5.25). The site matches the app's ink scribble style, not its guide highlight.
- No focused-mode surfaces (guide controls, task strip, approval, dialogs), no settings, no onboarding beyond the hello lettering.
- Page chrome uses Bricolage Grotesque and Young Serif; product surfaces use the system stack, as the app does.

Could a web-based port shell reuse it? Yes, as a starting point, if the port uses a web view (Tauri, Electron or a WebView2 or WebKitGTK host). Reusable as-is: the notch eye CSS and moods, the workspace rail markup and SVG icons, the mascot geometry, the crown and rim styling, the color variables. Needs work: fix the rail width and closed radii, replace CSS transitions with a spring solver using section 6.1 values, add every focused-mode surface, settings and onboarding, and remove the FAQ logic and GSAP or Lenis scroll code, which are site-only. The site depends on `gsap` 3.15.0 and `lenis` 1.3.26 (`website/package.json`); a port shell does not need either.

---

## 13. Open questions for the owner

1. Show a resting tab with eyes on notchless screens, or nothing as the Mac does (section 10.3, item 1)?
2. Add a Windows tray or Linux indicator icon, against `DESIGN.md`'s "no status-bar item"?
3. New default for "Dictate anywhere", since fn is not visible on PC keyboards.
4. Wayland support level at launch.
5. Native toolkit or web-view shell. Section 12 says the web route can reuse the site's notch code.
