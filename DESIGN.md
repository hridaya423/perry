# Perry: the swift

## Direction and evidence

Perry is a fast, confident helper inside the Mac you already use. Its mark is a swift: a bird that flies with open wings and folds into a pointer when it shows you something. The look matches the website: true black, warm cream, one orange.

The first-run shape is a focused welcome, a short introduction, a transition into the notch, permissions asked in context, and a small companion beside the normal pointer. Home exists but does not lead every interaction.

## Surface hierarchy

1. **Notch is home base.** The opaque black surface grows directly from the top edge and incorporates the camera exclusion area. It must never appear as a detached card beneath the notch. On displays without a notch, use the same top-edge anchored surface. Do not hide functionality on external displays.
2. **The pointer stays yours.** A 20–24 pt swift may appear beside it during an active spatial interaction. Idle has no follower. No oversized glass pointer, persistent orbit, glow or animation loop. Contextual guide marks disappear when their target or session ends.
3. **The workspace expands inside the notch.** A compact left rail holds saved Perrys and recent conversations. The main resting surface centers the swift and voice action; Tasks, Routines and Files remain easy to reach. There is no standalone Home window or Perry status-bar item. Typing is a secondary option; existing drafts remain recoverable.
4. **Approvals remain explicit.** Notch status can announce that review is needed; full consequences, scope and Approve/Stop remain readable in an appropriately sized review surface. Red-tier confirmation and recovery behavior must survive the redesign.
5. **Settings stay inside the notch.** Use native grouped controls, horizontal section navigation, understandable labels and inline recovery. Technical routing belongs here rather than in the welcome.

## Visual language

Black ground, cream text, neutral greys with no colour cast, and one orange accent. Orange marks what is live, selected or pointed at. Everything else stays cream and grey. Text and icons on an orange fill are black in dark mode. The main action on a surface is a cream capsule with black text. Shapes and strokes are clean; nothing imitates handwriting.

`PerryTheme.Colors` holds the palette, and `PerryOverlayTheme` holds the few values the pointer layer needs.

| Role | Light | Dark |
| --- | --- | --- |
| canvas | #FAF7F2 | #000000 |
| surface | #FFFFFF | #161413 |
| chip | #F0ECE6 | #242120 |
| text | #0F0D0C | #FFF9EF |
| secondary text | #5F5A57 | #B3AFAD |
| tertiary text | #6B6663 | #94908E |
| separator | #DDD8D2 | #2E2B29 |
| primary action | #0F0D0C | #FFF9EF |
| on primary | #FFF9EF | #080707 |
| accent | #B84300 | #FF812C |
| on accent | #FFFFFF | #080707 |
| success | #1A7535 | #30D158 |
| caution | #7A5D00 | #FFD60A |
| danger | #C4121F | #FF5D62 |

Every text and state colour has at least 4.5:1 contrast on canvas, surface and chip. Check it again when a value changes.

Approval tiers use green for reading, yellow for a small change, orange for a bigger change and red for high stakes. Each tier also has its own words, so colour is never the only signal. Status colours are never decoration. Increase Contrast strengthens edges; Reduce Transparency uses solid surfaces.

Typography: system SF everywhere, through `PerryTheme.Scale`. Headings are semibold with slightly tight tracking (`displayType()`, `headingType()`, `titleType()`). Body is 13–15 pt and metadata 11–12 pt. No serif, no rounded type, no bundled fonts. Text must wrap and stay usable at larger sizes.

Spacing: 4/8/12/16/24/32/48 pt. Controls use 8 pt radii, cards 14 pt and panels 22 pt; buttons are capsules. One clear filled action per surface. Avoid nested card borders, oversized empty composers and repeated dividers.

## Character and art

The swift has no face. It is one outline drawn in code by `PerryCharacter`, so it stays sharp at every size and takes light or dark from its surroundings. The same outline opens its wings to fly and folds into a pointer. The pointer's tip is the point it shows: `PerryBodyShape.tip` must not move.

Mood comes from wings, colour and one small sign: orange with sound bars when listening, dots when thinking, arcs when speaking, flat wings with a wake when working, a green tick when done, yellow when it needs you, dim with z's when asleep. Moods must be easy to tell apart at 20 pt. Small sizes drop detail.

`PerryWordmark` is the logo with the name. Use it once, at the top of the workspace rail. The app icon is the cream swift on a black tile, made by `scripts/generate-app-icon.sh`. The installer background is made by `scripts/dmg/background.swift`.

## First-run experience

The first-run welcome appears inside the notch. The swift flies across and leaves "Hello" behind it, folds into a pointer, and presses in an orange full stop. Below it sit one sentence, a name field and **Continue**. Reduce Motion shows the finished frame; no automatic microphone recording or speech on launch.

Introduce where Perry lives with a short, skippable visual transition into the notch. Reduced Motion uses a cross-fade and the same explanatory text. Connect an account with one recommended action and a Change button for choosing another brain. Preserve pending, cancellation, error and retry states without discarding input.

Ask for screen access at the moment the user chooses help in other apps. Explain Accessibility and Screen Recording separately, show their actual status, and offer a useful typed path without permission. Microphone access follows an explicit voice action. Never fire several system permission prompts merely by entering a page.

Practice demonstrates one small action at a time with sample content and a visible skip. Back, dismiss and relaunch preserve coherent progress. Completion settles into the notch rather than opening an unrelated dashboard.

## Interaction and motion

The first welcome plays once. Subsequent invocations are fast: feedback within 100–150 ms, panel arrival around 180–240 ms, shorter dismissal. Move the same character between surfaces to establish continuity. Do not replay onboarding spectacle in everyday use.

Idle is still. Listening, thinking, acting and awaiting approval have distinct labels or shapes; motion is supplemental. Escape dismisses or cancels according to the current operation without silently approving anything. Keyboard focus is visible and initial focus is intentional. Mouse passage across the notch must not unexpectedly steal keyboard focus.

Tasks expose Stop while running, a specific recovery action on failure and an honest completed or unverified result. Listening uses three bars beside the cursor. Working uses a short progress capsule with Stop; results can open in the notch. Long replies remain readable in the notch workspace. Background work remains discoverable when the active surface closes.

## Removal list

Remove the faceted glass cursor identity, permanent oversized follower, decorative state rings, automatic spoken first-run narration, stacked permission requests, onboarding inside the history shell, repeated model-configuration prose in the composer, duplicate Settings navigation, and primary actions competing with one another. Preserve backend capabilities, data, permission boundaries, trust checks and recovery paths.

## Acceptance

Look at and operate the real app in the approved dark appearance. Verify welcome, setup, denied permissions, voice initiation, optional typing, notch expansion, no-notch fallback, guide target, running task, approval, failure, completion, expanded workspace, settings and relaunch. Inspect actual frames for clipping, typography and character scale. Unit tests do not prove visual quality; generated concepts do not prove motion quality. Build, relevant behavioral tests, visual evidence and code review must all pass before this contract is considered implemented.
