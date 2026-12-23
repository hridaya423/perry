# perry-contract

Every type that crosses the edge between the engine and the shell. The engine
writes `AppState` slices; the shell renders them and sends `ShellEvent`s back.
`desktop/ui/src/contract.ts` is generated from these types; `tests/typescript_tests.rs`
fails when the checked-in file differs from a fresh export.

```sh
PERRY_UPDATE_CONTRACT=1 cargo test -p perry-contract --test typescript_tests   # regenerate contract.ts
PERRY_UPDATE_CONTRACT=1 cargo test -p perry-engine --test fixtures_tests       # regenerate desktop/ui/fixtures/*.json
desktop/scripts/test-on-pc.sh --regen                                           # both of the above, on the PC, copied back here
deno check desktop/ui/src/*.ts && deno test --allow-read desktop/ui/src/       # the UI compiles against the contract
```

Wire format: struct fields are snake_case. Data enums carry a `kind` tag,
`ShellEvent` carries a `type` tag, and `SliceValue` is `{ slice, value }`.
Timestamps are Unix seconds as `f64`. Ids are UUID strings.

## Cross-check against `docs/port/phase2-plan.md` section 2

Each row below is one row of the plan's tables. "Same" means every field the
plan names exists with that name. Differences are listed with the reason.

### Slices (section 2.3), `state/<slice>.rs`

| Slice | File | Check |
|---|---|---|
| `session` | `session.rs` | Same: `state` (`SessionView`: idle, invoking, guiding, asking, talking, executing, reporting, failed, each with the plan's fields), `status_line`, `transcript_preview`. Executing carries the derived `phase, progress, current_tier, is_finalized, pending_approval_id`. |
| `notch` | `notch.rs` | Same: `entries` (`NotchEntry`: `id, priority, title, card, preserves_workspace, content_height`), `shows_interaction`, `current`, `open, content_shown, peeking, onboarding_height, peek_height, peek_thread`, `layout_mode`, `panel_frame`, `status_pill`, plus `peek_rows`, the derived rows of `PeekRow.rows(model:presentation:)` that the plan's table missed. `StatusPill` carries `listening_for_wake, is_recording, background_count, awaiting_approval` and the derived `count_label, review_label, accessibility_label` from `App/NotchStatusController.swift:76-118`. |
| `activity` | `activity.rs` | Same, including the four derived `*_available` flags. |
| `guide_controls` | `guide_controls.rs` | Same, plus `map_is_presented` and `input_is_pending`, which `GuideControlsView` also reads (`App/GuideControlsView.swift:7-13`). |
| `routine_review` | `routine_review.rs` | Same. Each step row is `{ summary, requires_human, types_text }`. |
| `talk` | `talk.rs` | Same. |
| `overlay` | `overlay.rs`, re-exporting `perry_overlay::state` | Same, including `pointer_position, pointer_on_screen` and `eyes { mood, lid, look, swollen }`. |
| `home` | `home.rs` | Same, plus `onboarding_active`. Per-thread derived values (`draft, displayed_turns, is_busy`) live on `ThreadRow`; answer blocks are `Turn.answer_parts`. `filtered_threads` and `running_threads` are left for E10, which owns this file. `target_choices` (`TargetChoice { target, name, detail }`) is `CompactTargetChooser`'s list (`App/CompactConversationView.swift:186-260`), refreshed by `TargetChooserRefresh`. |
| `background_tasks` | `background_tasks.rs` | Same. Per record: `is_running, message, undoable_descriptions, is_undoing, can_resume, state, step, needs_ok, recovery` on `TaskRow`. E5 adds the record's stored fields here. |
| `brain` | `brain.rs` | Same, with `local_phase` and `kokoro { downloading, failure }`. |
| `onboarding` | `onboarding.rs` | Same: `beat, direction, permissions, choosing_brain, interview { step, reaction, extracting, thinking, draft, facts, notes, import_failed, summary_lines, question_count }, listening`. |
| `permission_guide` | `permission_guide.rs` | Same: `phase`. |
| `connectors` | `connectors.rs` | Same. |
| `settings` | `settings.rs` | Same: `preferences` (one field per key in `App/PerryPreferences.swift:48-150`; `PreferenceKey` holds each stored key string), `mic_meter { level, is_running, problem }`, `shortcut_check`, `voice_key_capture`, plus `shortcuts` (one `ShortcutRow` per role: `role, title, pill_text, recording, notice, conflict, presets [{ gesture, label, selected }], custom_selected`, from `App/Shortcuts/ShortcutRecorder.swift:163-260`) and `shortcut_error` (`ShortcutRecorders`' error dialog). |

### Notch cards (section 2.3), `card.rs`

| Variant | Check |
|---|---|
| `ActivityStrip`, `GuideControls`, `RoutineReview`, `Voice` | Same: no data; each reads its slice. |
| `IntentCard` | Same, plus `detail` and `reversible`, which `IntentCardView` shows. Answers `Approve`, `Deny`, `AlwaysAllow`; a red card (with `required_phrase`) answers `ApproveTyped { phrase }`, and the engine denies a plain `Approve` or a wrong phrase. |
| `Dialog` | Same. Answers `DialogAction { index }` or `Cancel`. |
| `TaskQuestion` | Same. Answers `Choose { index }` or `Cancel`. |
| `RoutineOffer` | No data: the offer copy is fixed text in `RoutineOfferView` (`App/RoutineOffer.swift:30-50`). Answers `ShowMe` or `NotNow`. |
| `BackgroundApproval` | `record_id, revision`. The action is read from that record in the `background_tasks` slice, as `WorkspaceTaskApprovalView(record:)` does. Answers `Approve` or `Deny`. |

### Shell events (section 2.4), `event.rs`

Every variant in the plan's table exists under the same name, with these payloads:

| Group | Check |
|---|---|
| Global gestures | Same. |
| Pointer | Same. |
| Notch | Same. `PeekOpen { row }` carries the id of a row in `notch.peek_rows`: a peek row can be a card, a task, a thread, setup, a Perry or a suggestion (`App/Notch/NotchPeekView.swift:6-60`). `NotchAnswer { entry_id, answer }` answers every card. |
| Activity strip | Same. |
| Guide controls | Same; the index fields are named `index`. |
| Routines | Same. `RoutineEdit` carries `name`, `parameterized` (step indexes) and `values` (name, value pairs). |
| Click to talk | Same. |
| Home | Same; payloads are thread and row ids, plus text where the view sends text. `SendQueuedNow { thread, id }` names the queued row (`HomeModel.sendQueuedNow(threadID:id:)`); `SuggestionAdjust { id, body }` carries the edited body (`SuggestionController.adjust`). Added for the target chooser, which the plan's table missed: `TargetChooserRefresh` (on appear and Refresh) and `ChooseTarget { target }` (`None` is "No window"; it sets the selected thread's target, else the new conversation's). |
| Background tasks | Same; record ids are strings, as the Mac stores them, and approvals carry the record `revision`. |
| App | Same. |
| Onboarding | Same. |
| Interview | Same. |
| Permissions | Same. |
| Brain | Same; `SignInChatGPT` is spelled `SignInChatGpt` in Rust and `sign_in_chat_gpt` on the wire. |
| Integrations | Same. |
| Settings | Same. `SetPreference { key: PreferenceKey, value }`; `value: null` resets the key. The shortcut recorders, which the plan reduced to `UpdateGesture`, send what `ShortcutRecorder` does: `ShortcutRecordersShown`, `ShortcutRecordersHidden`, `ShortcutRecordToggle { role }` (the pill and "Custom…"), `ShortcutChoosePreset { role, gesture }`, `ShortcutUseAnyway { role }`, `ShortcutPickAnother { role }`, `ShortcutErrorDismissed`. Roles and gestures are their raw values. |
| Windows | Same. |

`tests/serde_tests.rs` round-trips one sample of every variant from
`desktop/ui/fixtures/contract-samples.json` and fails when a variant has no sample.

### Engine to shell (section 2.5)

`Shell` lives in `perry-engine::shell` because only the engine calls it. Its
payload types live here: `WindowKind`, `UiCommand` (the five focus and scroll
commands), `Cue` (wake, send, receive, done, fail), `MenuModel`. The shell also
receives state through `Shell::publish(StateUpdate)`.

### Bridge (sections 2.6 and 2.7), `bridge.rs`

`Snapshot { revision, slices }`, `StateUpdate { revision, slice, value }`,
`DispatchError { engine_stopped | malformed }`, and `Mirror`, the reference
implementation of rule 3 that `desktop/ui/src/mirror.ts` repeats in TypeScript.

### Fixtures, `fixtures.rs`

`StateFixture` holds the 14 `--perry-debug-state` values of
`App/DebugStateFixtures.swift` with the same raw strings, titles and status
text. `activity_fixture` is `App/DebugActivityFixture.swift`. The session state
of each fixture needs engine types, so `perry_engine::fixtures::app_state` builds
the full `AppState`; `desktop/ui/fixtures/<raw value>.json` holds its output.

## Who may change what

After P0, a package adds fields only in its own slice file and regenerates
`contract.ts`. Event and card changes go through the orchestrator.
