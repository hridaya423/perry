# Audit: perry-guide and perry-platform

Date: 2026-11-11. Scope: `desktop/crates/perry-guide` against `Packages/PerryGuide`, and `desktop/crates/perry-platform`.

All work ran in scratch copies outside the repository: `desktop/` on this Mac, `D:\perry-audit-gp` on `win-pc`, and `~/perry-audit-gp` in WSL Ubuntu. Nothing touched `D:\perry-desktop`, `~/perry-desktop` or C:. No repository file changed except this one. A final `diff -rq` of the Mac scratch copy against the repository showed no change.

Baselines, unmutated:

| System | Crates | Passed | Failed | Ignored |
|---|---|---|---|---|
| Windows | perry-platform, perry-guide | 360 | 0 | 4 |
| Windows | perry-platform, perry-runtimes, perry-guide | 502 | 0 | 4 |
| Linux (WSL) | perry-platform, perry-guide | 361 | 0 | 6 |
| Linux (WSL) | perry-platform, perry-runtimes, perry-guide | 503 | 0 | 6 |
| macOS | perry-platform, perry-guide | 360 | 0 | 0 |

On macOS, perry-guide tests in five workspace test files (at least 13 tests) fail with the default `TMPDIR` (see finding 14). They pass with `TMPDIR` set to a path without symlinks. macOS is not a target, so the mutation runs on this Mac used that setting.

## Counts

| Item | perry-guide | perry-platform | Total |
|---|---|---|---|
| Swift tests compared with their Rust twin | 277 | n/a | 277 |
| Weakened tests, material | 1 | n/a | 1 |
| Weakened tests, minor | 0 | n/a | 0 |
| Mutations tried | 54 | 41 | 95 |
| Mutations no test caught | 25 (3 equivalent, 2 near-equivalent) | 14 (1 equivalent on NTFS, 1 near-equivalent) | 39 |
| Missing or stubbed public items | 0 | 0 | 0 |
| Unrecorded behavior differences | 6 | 2 | 8 |
| `unsafe` blocks reviewed | 0 (forbidden) | 81 | 81 |
| `unsafe` blocks or Win32 uses flagged | n/a | 4 | 4 |

The prompt says the port records 8 differences in the "Phase 1b: perry-guide" entry of `progress.md`. That entry records none by number. It says `DIVERGENCES lists 4` (`desktop/crates/perry-guide/tests/swift_golden.rs:43-64`) and one golden fix (`progress.md:68`). Those five are checked in "Recorded differences" below.

## Findings, most severe first

### 1. High: the Windows and Linux protected-app list is incomplete, untested, and unused outside the guide

The protected list decides which apps Perry must never read.

a. No test covers the Windows or Linux entries. `tests/guide_engine_tests.rs:1308-1316` only checks the macOS ID `com.agilebits.onepassword-osx`. On Windows and Linux, G01 (`protected_window_guard` returns only the macOS IDs, `app_identity.rs:84`) and G02 (Bitwarden removed from the table, `app_identity.rs:66`) passed every test. The one Windows failure during G01 was the flaky test in finding 15, not a test of this code.

b. The agent path never sees the list. `desktop/crates/perry-runtimes/src/do_supervisor.rs:191` builds `TrustGuard::default()`, which holds only the 7 macOS bundle IDs (`perry-core/src/trust_guard.rs:131-139`). Only the guide's `GuideTargetValidator` (`perry-guide/src/guide_plan.rs:456`) uses `app_identity::protected_window_guard()`. Swift uses the same `TrustGuard()` in both places (`Packages/PerryGuide/Sources/PerryGuide/GuidePlan.swift:240`, `App/AgentDesktopClient.swift:591`). On Windows and Linux the agent would read a 1Password vault window whose title has no sensitive keyword.

c. The Linux key is a desktop-file ID (`1password.desktop`), but nothing defines what `AXSnapshot.app_bundle_id` will hold on Linux. X11 gives `WM_CLASS` (`1Password`, `Bitwarden`), Wayland gives an `app_id`, AT-SPI gives an application name. None of them is the `.desktop` file name. If Phase 2 fills the field from any of those, no Linux entry can ever match.

d. Entries are missing. See "App tables" below for the full list. The largest gaps: no LastPass or Keeper on Windows or Linux, no KWalletManager, no Windows Credential Manager or credential prompts, no polkit or GNOME Keyring prompts, and no Flatpak or Snap IDs for Bitwarden and 1Password.

Smallest fix: make `TrustGuard::default()` in perry-core include the current system's protected IDs (move `PROTECTED_APPS` there), so every caller gets them. Decide the Linux and Windows identity format in one place and key the table by it. Add one test per system that asserts each listed ID is blocked, and one that a non-listed app is not.

### 2. High: workspace undo and the anchored file system have untested link and traversal checks

Undo plans moves inside the user's workspace. These mutations passed every test on every system they compile on:

| ID | Mutation | Location | Effect |
|---|---|---|---|
| G33 | Remove the symlink-resolution check for receipt paths | `perry-guide/src/workspace_undo.rs:274` | A receipt path through a symlinked folder is planned as if inside the workspace. |
| G38 | Same check for Trash entries | `workspace_undo.rs:294` | A Trash entry that is a link to outside is planned. |
| G36 | Accept a link in `require_identity` | `workspace_undo.rs:310` | Near-equivalent: a link has its own inode, so it rarely matches. |
| P17 | `identity(path)` follows a final link | `perry-platform/src/identity.rs:259` | Undo identity checks would see through a link at the target name. |
| P01 | `check_name` accepts `..` | `identity.rs:88` | `Directory::open_directory("..")` would climb out of the anchored root. Callers in perry-runtimes reject `..` first, so nothing else catches it. |
| P16 | `open_root` ignores `.` and `..` | `identity.rs:139-141` | A path with `..` is opened as if normalized. |
| P03 | Windows `check_name` accepts `\` | `identity.rs:87` | A name with `\` becomes two components on Windows. |

Swift's suite also lacks link cases for undo (`WorkspaceUndoTests.swift` has only `../escape.txt`). The port copied the gap.

Smallest fix: add to `workspace_undo_tests.rs` a receipt whose path runs through a symlinked folder (expect `Conflicted`), and a Trash entry that is a symlink (expect `Conflicted`). In perry-platform, add unit tests that `check_name("..")`, `check_name("a\\b")` (Windows) and `open_root("/a/../b")` fail, and that `identity` of a symlink reports `FileKind::Link`.

### 3. High: Windows process-tree kill is untested, and the job name can collide

`perry-platform/src/child_process.rs` puts each Windows child in a job object so Stop ends the whole tree.

- P20: dropping `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (`child_process.rs:311`) passed every Windows test.
- P22: replacing `TerminateJobObject` with a kill of the direct child only (`child_process.rs:450`) passed every Windows test. A Stop would leave grandchildren running.
- The job is named `Local\perry-runtime-job-<pid>` (`child_process.rs:287-289`). `CreateJobObjectW` (`child_process.rs:308`) opens an existing job of that name and reports `ERROR_ALREADY_EXISTS`, which is not checked. If a job of that name is still open (pid reuse while an earlier `WindowsChild` or one of its descendants holds it, or another same-user process created the name), the new child joins that job. A later Stop then kills the other job's processes too.

The Linux side is mostly covered: P18 and P19 were caught by `cli_process_lifetime_tests`. P23 (Terminate sends `SIGKILL`) was not; see the mutation table.

Smallest fix: add a Windows test that launches the fixture with a grandchild, sends `Group` Kill, and asserts the grandchild is gone; and one that drops the child and asserts the same. After `CreateJobObjectW`, fail when `GetLastError() == ERROR_ALREADY_EXISTS`, or make the job unnamed and keep a pid-to-job map for `kill_group_leader`.

### 4. Medium: the keychain round-trip test exercises a test double

Swift `RuntimeLadderTests.swift:12-24` (`testKeychainRoundTrip`) uses the real `KeychainStore`. Rust `perry-guide/tests/hardware_and_keys_tests.rs:27-30` runs the same steps on `MemorySecretStore`. The real stores run only in the two `#[ignore]`d `live_keychain_round_trip_*` tests (`hardware_and_keys_tests.rs:32-48`), which `scripts/pc-run.sh` never calls (`desktop/AGENTS.md`: "run by hand over SSH").

The real stores are well exercised by perry-platform's own live tests, which `pc-run.sh` does run: on Windows they caught P28, P29 and P31 (finding 8), and on Linux P33.

Smallest fix: call `crates/perry-guide/live/run.sh` from `pc-run.sh` as the platform live tests are, or move the guide round trip into the platform live run.

### 5. Medium: approval and journal checks with no test

Each of these passed every perry-guide test:

| ID | Mutation | Location | Effect |
|---|---|---|---|
| G47 | Journal grant digest not compared with the plan's digest | `perry-guide/src/workspace_journal.rs:164` | A tampered `tasks.json` whose grant names another plan loads. The runtime's grant registry still checks the digest at execution. |
| G48 | Grant scope's action ID not compared with the action | `workspace_journal.rs:171` | A grant for action A loads against action B. |
| G49 | Receipt digest not compared with the grant | `workspace_journal.rs:199` | A verified receipt from another plan loads as proof. |
| G52 | Approval allowed whatever the recovery disposition | `perry-guide/src/task_coordinator.rs:568` | A restored-backup record with no current attempt can be approved without reconciliation. The tests only try the case with a prepared attempt, which a second check also blocks. |
| G53 | Dispatch allowed for a paused task with any intent | `task_coordinator.rs:414` | A paused task with a cancel intent could dispatch. |
| G55 | Action offered for approval while one is in flight | `perry-guide/src/task_record.rs:191` | Near-equivalent: the journal check below also blocks it. |

Grant expiry itself is well covered: G44, G45 and G46 were each caught by two or more tests.

Smallest fix: one decode test each for G47, G48 and G49 (edit the stored JSON as the existing `edit_stored_grant` helper does and expect `RecoveredCorruptFile`), one approval test on a restored backup with no current attempt, and one dispatch test with `Paused` plus `Cancel`.

### 6. Medium: the resumable runner's stop and retry paths are thinly tested

| ID | Mutation | Location | Effect |
|---|---|---|---|
| G40 | Run a record that no longer matches the stored one | `perry-guide/src/resumable_task_runner.rs:93` | Mostly caught later by the revision check in the coordinator. |
| G41 | `report_workspace_task` does not claim the running ID | `resumable_task_runner.rs:124` | Two reports of one task can run at once. |
| G42 | A failed report does not pause the task for retry | `resumable_task_runner.rs:186` | After a history failure the task stays running, not paused. |
| G39 | No cancellation check before execute | `resumable_task_runner.rs:96-98` | Equivalent: `execute_workspace_action` checks the token first. |

Smallest fix: a test that starts two `report_workspace_task` calls on one record and expects one `InvalidTransition`, and an assertion in `test_history_failure_retains_receipt_and_relaunch_retries_only_reporting` that the retained record is `Paused`.

### 7. Medium: the encrypted secrets file

`perry-platform/src/secrets/encrypted_file.rs`.

- Construction is sound: Argon2id v1.3, 64 MiB, t=3, p=1 (`:26-30`), 16-byte random salt, XChaCha20-Poly1305 with a fresh 24-byte random nonce per write, and the header as associated data. 64 MiB with t=3 meets RFC 9106's second recommended setting except for parallelism, and is above OWASP's 19 MiB, t=2 floor.
- P36 (fixed all-zero nonce) and P37 (KDF cost ignored, `Params::new(8, 1, ...)`) passed every test on both systems. A nonce reuse would expose the XOR of two file versions and allow forgery.
- The cost comes from the file header with no bounds (`:118-128`). A crafted file with `memory_kib = 0xFFFF_FFFF` makes `open` try to allocate 4 TiB, and Rust aborts on allocation failure. A low cost such as 8 KiB, t=1 is accepted.
- The derived key (`:70`), the plaintext (`:193-197`), the encoded items (`:213`) and every returned secret are plain `Vec`s or arrays that are never zeroed.

Smallest fix: test that two saves of the same items produce different nonces, and that the header's cost equals the requested cost. Reject a header cost outside, for example, 19 MiB to 1 GiB and t 1 to 10 with `DECODE`. Enable `chacha20poly1305`'s `zeroize` feature and wrap the key and plaintext in `Zeroizing`.

### 8. Medium: Windows secret store

Live mutation results, run in the logged-in session through a headless scheduled task with unique service names: P28 (an overwrite leaves the old DPAPI file), P29 (overflow not bound to its target) and P31 (delete leaves the DPAPI file) were caught by `live_credential_manager_round_trip`. Two passed:

- P27: the inline limit `<=` changed to `<` (`secrets/windows.rs:231`). No test saves exactly 2,560 bytes.
- P30: the overflow file name check reduced to "not empty" (`:59`). The name comes from a credential attribute that any same-user process can write. With the check gone, `read` would open `overflow_dir.join(name)`, and a name such as `..\..\x.dpapi` walks out of the folder. The entropy binding still stops a foreign file from decrypting, so the effect is a read of an arbitrary path, not a secret leak.

Smallest fix: add a 2,560-byte and a 2,561-byte save to the live test, and a unit test of `overflow_path` with `..\x.dpapi`, a 31-digit stem and a non-hex stem.

Review of `perry-platform/src/secrets/windows.rs`, all 19 `unsafe` uses: every pointer passed to `CredReadW`, `CredWriteW`, `CredDeleteW`, `CredEnumerateW`, `CryptProtectData` and `CryptUnprotectData` points into a local that outlives the call. `CredFree` and `LocalFree` run exactly once. Wide strings are NUL-terminated. Errors are mapped on every call. The DPAPI file is bound to its target through the entropy (`:236`, `:256`), and its name is checked to be 32 hex digits before use (`:57-63`), so an attribute cannot point outside the overflow folder. Gaps:
- The secret is copied into an unzeroed `Vec` (`:169`) and returned in one (`:116`).
- Two concurrent saves of one large secret can each read the same `previous` file (`:230`) and orphan one DPAPI file. Low.
- A user name longer than 513 UTF-16 units is silently dropped (`:156-160`). Harmless, since the account is in the target.

### 9. Medium: a Windows lock-order hazard in `WindowsChild`

`child_process.rs:456`: `match self.child.lock().unwrap().kill()` keeps the guard alive for the whole `match`. Its error arm calls `self.is_running()`, which calls `try_wait`, which locks `self.child` again (`:427`). `std::sync::Mutex` is not reentrant, so this deadlocks or panics. It runs only when `TerminateProcess` fails on a live process, so it is rare. Separately, `wait` (`:437`, and the Unix `:180`) holds the `child` lock for the whole blocking wait, so `send(Process, Kill)` from another thread waits until the child exits on its own. perry-runtimes only calls `wait` after the child stopped (`cli_runtime.rs:186-195`), so this is latent.

Smallest fix: bind the result first (`let result = self.child.lock().unwrap().kill();`) and match on it. Make `wait` poll `try_wait` without holding the lock across the blocking call, or store the process handle separately and wait on it unlocked.

### 10. Medium: Linux file identity's inode-reuse defense is not reliably tested

P08 removed the kernel file handle from the Linux identity (`identity.rs:233-235`). Every test passed. `progress.md` says the handle was added because ext4 reused an inode at once and `RenameRejectsChangedSourceIdentity` let a replacement through. That reuse depends on timing, so the test catches it only sometimes. P09 (bare inode number, no birth time either) was caught.

Smallest fix: a unit test that compares `identity` of a file with an identity built from the same `statx` data but a different handle, so the handle's effect is checked without relying on inode reuse.

### 11. Low: guide matching and replay rules with no test

| ID | Mutation | Location |
|---|---|---|
| G05 | Verification reads skip the protected-window check | `perry-guide/src/guide_engine.rs:459` |
| G06 | Default click tolerance 8 changed to 0 | `perry-guide/src/click_advance_matcher.rs:13` |
| G08 | Minimum hit side applied only when both sides are small | `click_advance_matcher.rs:42` |
| G19 | A clicked control's value change is ignored | `guide_engine.rs:533` |
| G21 | Window ID 0 accepted for a routine | `perry-guide/src/routine_replay.rs:89` |
| G23 | Subrole ignored when resolving a routine target | `routine_replay.rs:231` |
| G32 | Import size cap removed | `perry-guide/src/learned_routine.rs:722-724` |
| G50 | Memory expires at its expiry instant or one tick later | `perry-guide/src/memory_store.rs:99` |

G05 matters most: a window can turn protected between the click and the check (a password manager's unlock sheet opening in the same app). Swift has the same check at the same point and no test for it either.

G01, G02, G03, G05, G21 and G23 were rerun on Windows and Linux with the same result.

Smallest fix: one assertion each. A verification read that returns a protected snapshot, expecting `Blocked`. A click 6 px outside a 40 by 40 target with the default matcher. A 30 by 4 element. A value change on the clicked control. A routine observation with window ID 0. Two elements that differ only by subrole. A 64 KiB plus one byte import. A memory whose `expires_at` equals now.

### 12. Low: secrets left in memory, and the Linux unlock prompt

- `perry-platform/src/secrets/linux.rs:256` copies the secret into an unzeroed `Vec`; `:279` returns one. Secrets cross the session bus with the `plain` algorithm (`:154`), as `progress.md` records. Any same-user process can also call `GetSecret`, so the added exposure is small.
- `linux.rs:169-171`: after a prompt timeout, the thread that waits for the `Completed` signal is never stopped. It blocks on `signals.next()` until some later signal arrives. One thread leaks per timed-out prompt.
- No secret reaches logs or error text: `SecretStoreError` carries only a status code (`secrets.rs:26-28`), and neither store logs.

### 13. Low: owner-only files and defaults

- `perry-platform/src/private_file.rs:25-27` sets mode 0600 after the caller has written the file (`perry-brain/src/fs_util.rs:18-19`). For that window the token file has the umask's mode, usually 0644. `set_permissions` also follows a symlink at the path. Fix: create the file with `OpenOptionsExt::mode(0o600)` as `encrypted_file.rs:139` already does.
- `private_file.rs:30` checks the mode bits but not the owner.
- `perry-platform/src/defaults.rs:44-54`: a malformed `defaults.json` loads as empty, and the next `set_string_array` (`:63-73`) overwrites it, so one bad byte loses every preference. Errors from `create_dir_all` and `write_atomic` are dropped (`:68`, `:71`). `JsonFileDefaults` has no test.
- `perry-platform/src/process.rs:59-67`: a process whose exit code is 259 (`STILL_ACTIVE`) reads as alive forever. `process.rs` also duplicates `child_process::process_exists` and `ignore_termination` (`child_process.rs:72-90`).

### 14. Low: unrecorded differences

None of these is in `progress.md` or a `DIVERGENCES` list.

a. `perry-guide/src/routine_replay.rs:80` compares the routine's app IDs with the snapshot's exactly. On Windows the IDs would be executable names, which ignore case, so `Chrome.exe` and `chrome.exe` do not match. Fails closed. Swift compares exactly too, but macOS bundle IDs have one spelling.

b. `perry-guide/src/workspace_undo.rs:256-263` also refuses `\` and `:` in receipt components on Windows. Swift (`WorkspaceUndo.swift:179-185`) does not. Stricter, so safe.

c. `app_identity.rs` adds per-system tables and a case-insensitive Windows lookup (`:73-80`). `desktop/AGENTS.md` mentions the tables, but no record says the skill lookup and the protected list differ from Swift on Windows and Linux.

d. The typed workspace binding. Swift compares `workspace.standardizedFileURL.path` with `baseURL`, which went through `resolvingSymlinksInPath` and so lost `/private` (`WorkspaceFileRuntime.swift:287`). Rust compares the unresolved plan path with the resolved base (`perry-runtimes/src/workspace_file_runtime.rs:330-333`). A plan built from a path with any symlink fails with "typed workspace does not match runtime binding". On macOS that is every temp dir, which is why the workspace guide tests fail there. On Windows the same happens for a `subst` drive or an 8.3 short name in `%TEMP%`. It fails closed, but Phase 2 must build plans from the resolved workspace path.

e. `ResumableTaskRunner::new` drops Swift's `activityLog` parameter (`ResumableTaskRunner.swift:18-26`). Swift never uses it, so behavior is the same.

f. `RoutineReplayError::InvalidPlan` (`routine_replay.rs:36`) wraps `ExecutionPlan` validation errors that Swift rethrows unchanged. Same outcome, different error type.

g. Linux identity's `inode` is not `st_ino` (`identity.rs:236`). Recorded for perry-runtimes in `progress.md:46`. Consequence for the guide not recorded: an undo receipt's `inode` cannot be checked with `stat`, only through `SystemAnchoredFileSystem`.

h. Windows file identity folds the 128-bit `FILE_ID_INFO` ID to 64 bits by XOR (`identity.rs:453`). P14 (keep only the low half) passed every test. On NTFS the high half is zero, so the two agree; on ReFS they would not. Recorded in `progress.md:46` without the ReFS note.

### 15. Low: a golden test fails when a second ticks over

`swift_task_files_load_and_round_trip_in_rust` (`perry-guide/tests/swift_golden.rs:1190-1212`) calls `fresh_fixture_bytes` twice for the same file (`:1193` and `:1198`). Each call rewrites `issuedAt` and `expiresAt` from its own `Date::now()` (`:1231`). When the clock crosses a whole second between the two calls, the expected and actual times differ by one. It failed this way once on Windows during this audit (`expiresAt` 816094118 against 816094119, `tasks/v4-verified.json`) with no relevant code change.

Smallest fix: compute `issued` once per test and pass it to `fresh_grant_times`.

### 16. Low: code quality

- `cargo fmt --check` flags 4 files in scope: `perry-platform/src/image_codec.rs`, `lib.rs`, `on_device_model.rs`, `private_file.rs`. perry-guide is clean. Out of scope, but the same command flags about 100 files in perry-brain.
- `unwrap` on mutex locks in production code: `child_process.rs:160, 164, 168, 170, 176, 180, 417, 421, 425, 427, 433, 437, 456`. A panic while holding one poisons it and every later call panics. Elsewhere the crates recover with `unwrap_or_else(|p| p.into_inner())`. `perry-guide/src/runtime_ladder.rs:448` unwraps `String::from_utf8` on bytes it filtered itself; safe.
- `identity.rs:451-452` unwraps a slice-to-array conversion of a fixed 16-byte field; cannot fail.
- Doc comments on private items, against the repo rule that only public API docs survive: `perry-guide/src/workspace_undo.rs:46` and `:256`, `learned_routine.rs:437`, `:580`, `:645`, `runtime_ladder.rs:415`, `task_coordinator.rs:915`, `app_skill_library.rs:203`, `workspace_journal.rs:23`.
- No non-doc `//` comments in either crate other than `// SAFETY:` lines. Every `unsafe` block in perry-platform has one.
- Traits outside perry-platform: `Notifying` has one implementation, a test double (`tests/workspace_task_runner_tests.rs:39`). It mirrors Swift's protocol, whose implementation lives in `App/`, so it is a real seam. `GuideObserving`, `GuidePlanner` and `Decode` have several.
- Wrappers called once: `routine_replay.rs` `key_modifiers`, `learned_routine.rs` `valid_identifier_character` and `trim_whitespaces`, `secrets/windows.rs` `write_overflow`, `identity.rs` `invalid_name`, `permissions/linux.rs` `session_bus` and `pulse_socket`. Most mirror Swift helpers. Inline the platform ones.
- No `todo!`, `unimplemented!`, `unreachable!` or `#[ignore]` in either crate's `src`.

## Test fidelity detail

I compared all 277 Swift tests with their Rust twins. First, a script extracted each pair's body and compared assertion counts (counting Rust helper assertions such as `assert_conflicted`) and string literals. That flagged 12 pairs with fewer assertions and about 100 with missing literals. I read every flagged pair and the safety-heavy files in full: `WorkspaceUndoTests`, `TaskCoordinatorWorkspaceJournalTests` (expired and legacy grants, restored backups, malformed scope), `LearnedRoutineTests` (replay refusals), `WorkspaceTaskRunnerTests`, `WorkspaceActionJournalTests` (persistence failures), `TaskCoordinatorTests` (pause persistence), `MemoryAndRunnerTests`.

All flagged pairs but one are faithful. The differences are mechanical: a Rust helper asserts what Swift wrote inline, `assert_eq!(result.err(), Some(..))` replaces `XCTAssertThrowsError` plus an inner `XCTAssertEqual`, and an identity tuple is compared in one assertion instead of two. Missing literals are failure messages, temp-dir names and `com.example.app`, which the Rust helpers supply.

Failure injection uses the real file system in both, the same way: a file where a directory must be (`workspace_task_runner_tests.rs:119-127`, `workspace_action_journal_tests.rs:74-78`, `task_coordinator_tests.rs:488-489`, `memory_store_tests.rs:195-196`). The guide engine's `StubObserver` and planners mirror Swift's private stubs (`GuideEngineTests.swift:5`, `:105`, `:127`).

The one weakened test is `test_keychain_round_trip` (finding 4). No Rust test is ignored, `cfg`-gated, empty or returns early, except the two live keychain tests, which are extra.

## Mutation detail

perry-guide ran on this Mac with `cargo test -p perry-guide --all-features --no-fail-fast`. Mutations whose code is behind `cfg!(windows)` or `cfg!(target_os = "linux")` (G01 to G03) were rerun on Windows and Linux, along with G05, G21 and G23. perry-platform ran on the PC with `cargo test -p perry-platform -p perry-runtimes -p perry-guide` (perry-brain added for `private_file`, perry-core for the keymap) on each system the code compiles on, plus the live secret-store tests for the store mutations. Each file was restored after its run.

Result key: caught names a test that failed; "missed" means every test passed.

perry-guide (54):

| ID | Mutation | Result |
|---|---|---|
| G01 | `protected_window_guard` drops the per-system IDs | missed (Mac, Windows, Linux) |
| G02 | Bitwarden removed from `PROTECTED_APPS` | missed (Windows, Linux) |
| G03 | Windows skill lookup becomes case-sensitive | missed (Windows) |
| G04 | `require_unprotected` never refuses | caught: `test_protected_window_refuses_to_guide` |
| G05 | Verification reads skip the protected check | missed (all three) |
| G06 | Default click tolerance 0 | missed |
| G07 | Minimum hit side removed | caught: `click_matcher_matches_swift` |
| G08 | Minimum hit side only when both sides are small | missed |
| G09 | `element_under` picks the largest element | caught: `click_matcher_matches_swift` |
| G10 | `element_under` includes non-actionable elements | caught: `click_matcher_matches_swift` |
| G11 | Every click is a hit | caught: `test_wrong_click_does_not_advance` |
| G12 | Same-target check ignores process ID | caught: `test_verification_blocks_when_process_changes` |
| G13 | Same-target check ignores window ID | caught: `test_refresh_rejects_changed_window_identity` and 3 more |
| G14 | Same-target check ignores app | caught: `test_different_application_cannot_satisfy_declared_postcondition` |
| G15 | Judge advances whenever proof fails | caught: 4 tests |
| G16 | A proof true before the click counts as verified | caught: `test_a_proof_that_was_true_before_the_click_does_not_verify_the_step` |
| G17 | Verification reads 4 to 1 | caught: `test_signal_storm_is_bounded` |
| G18 | Step limit off by one | caught: `test_maximum_steps_bounds_the_whole_session` |
| G19 | Clicked control's value change ignored | missed |
| G20 | Replay skips the app check | caught: `test_replay_refuses_missing_ambiguous_and_foreign_targets` |
| G21 | Window ID 0 accepted | missed (all three) |
| G22 | Ambiguous target picks the first | caught: same test as G20 |
| G23 | Subrole ignored | missed (all three) |
| G24 | Empty screenshot accepted as baseline | caught: `routine_replay_matches_swift` |
| G25 | Replay steps need per-action approval | caught: `test_replay_resolves_targets_against_fresh_observation` |
| G26 | Manual steps run by Perry | caught: `test_replay_pauses_on_manual_steps` |
| G27 | Binding does not re-resolve the target | caught: `test_replay_plans_targets_that_appear_only_after_an_earlier_step` |
| G28 | Typing binding gets a baseline | caught: `test_replay_binds_each_step_to_the_screenshot_taken_just_before_it` |
| G29 | Import keeps `tested` provenance | caught: `test_import_downgrades_tested_provenance_and_writes_markdown` |
| G30 | Import keeps the run count | caught: `test_import_never_carries_another_machines_run_count` |
| G31 | Parameter cap plus one | caught: `test_rejects_more_than_twenty_parameters` |
| G32 | Import size cap removed | missed |
| G33 | Undo path symlink check removed | missed |
| G34 | Undo `inside()` always true | missed; equivalent, since `unsafe_component` already rejects `..` |
| G35 | Trash entry name may contain `/` | caught: `workspace_undo_matches_swift` |
| G36 | Undo identity accepts a link | missed; near-equivalent |
| G37 | Created file may be a directory | caught: `workspace_undo_matches_swift` |
| G38 | Trash entry symlink check removed | missed |
| G39 | Runner skips its own cancel check | missed; equivalent |
| G40 | Runner accepts a stale record | missed; near-equivalent |
| G41 | Report does not claim the running ID | missed |
| G42 | Failed report does not pause | missed |
| G43 | Stopped report recorded as completed | caught: `test_cancelled_partial_plan_retries_only_its_stopped_report_after_history_failure` |
| G44 | Dispatch checks the grant against the epoch | caught: 4 tests |
| G45 | Stale approval needs no reconciliation | caught: `test_expired_modern_prepared_grant_cannot_dispatch_or_call_executor_before_reapproval` |
| G46 | Expired grant not marked stale on decode | caught: same and `test_legacy_prepared_grant_without_expiry_requires_reapproval_before_dispatch` |
| G47 | Journal grant digest unchecked | missed |
| G48 | Grant scope action ID unchecked | missed |
| G49 | Receipt digest unchecked | missed |
| G50 | Memory expiry boundary | missed |
| G51 | `remember` ignores category toggle | caught: `test_category_toggle_blocks_write_and_recall` |
| G52 | Approval on a restored backup | missed |
| G53 | Dispatch of a paused task with a cancel intent | missed |
| G55 | Approval offered while an action is in flight | missed; equivalent |

perry-platform (41). W is Windows, L is Linux.

| ID | Mutation | Result |
|---|---|---|
| P01 | `check_name` accepts `..` | missed (W, L) |
| P02 | `check_name` accepts `/` | caught (W, L): `memory_directory_refuses_links_existing_names_and_overwrites` |
| P03 | Windows `check_name` accepts `\` | missed (W) |
| P04 | `open_directory` follows a symlink | caught (L): `test_symlink_escape_is_rejected_without_writing_outside_workspace` |
| P05 | `create_file` without `O_EXCL` | caught (L): `test_existing_file_remains_unchanged` |
| P06 | `create_file` without `O_EXCL` and `O_NOFOLLOW` | caught (L): same |
| P07 | Linux rename replaces | caught (L): `test_rename_requires_source_identity_and_does_not_overwrite_destination` |
| P08 | Linux identity drops the file handle | missed (L) |
| P09 | Linux identity is the bare inode | caught (L): `test_rename_rejects_changed_source_identity` |
| P10 | Windows never reports a link | caught (W): `test_rename_rejects_a_link_approved_by_its_own_identity` |
| P11 | Windows `open_directory` accepts a junction | caught (W): `test_symlink_escape_is_rejected_without_writing_outside_workspace` |
| P12 | Windows rename replaces | caught (W): `test_rename_requires_source_identity_and_does_not_overwrite_destination` |
| P13 | Windows `create_file` opens an existing file | caught (W): `test_existing_file_remains_unchanged` |
| P14 | Windows file ID keeps only the low 64 bits | missed (W); equivalent on NTFS |
| P15 | `resolve` keeps `\\?\` | caught (W): `task_coordinator_files_match_swift` |
| P16 | `open_root` ignores `.` and `..` | missed (W, L) |
| P17 | `identity(path)` follows a final link | missed (L) |
| P18 | Linux child stays in Perry's process group | caught (L): `test_cancellation_also_stops_the_worker_descendant` |
| P19 | Group signal reaches only the leader | caught (L): same |
| P20 | Job not killed on close | missed (W) |
| P21 | Child never joins the job | caught (W): `test_foundation_launch_creates_a_dedicated_process_group` |
| P22 | Group kill ends only the direct child | missed (W) |
| P23 | Terminate sends `SIGKILL` | missed (L) |
| P24 | Service `/` not escaped | caught (W, L): `credential_targets_never_collide_across_services` |
| P25 | Service `%` not escaped | caught (W, L): same |
| P26 | Account read without the separator check | caught (W, L): `credential_account_reads_back_only_its_own_service` |
| P27 | Inline limit off by one | missed (W, live) |
| P28 | Overwrite leaves the DPAPI file | caught (W, live) |
| P29 | Overflow not bound to its target | caught (W, live) |
| P30 | Overflow file name not validated | missed (W, live) |
| P31 | Delete leaves the DPAPI file | caught (W, live) |
| P32 | Linux save always creates an item | missed (L, live); near-equivalent, since `CreateItem` runs with `replace = true` |
| P33 | Locked items skipped silently | caught (L, live): `live_locked_keyring_is_never_read_without_unlock` |
| P34 | Encrypted file mode 0644 | caught (L): `file_holds_no_plain_text` |
| P35 | Header not authenticated on write | caught (W, L): `round_trips_overwrites_and_deletes` |
| P36 | Nonce reused | missed (W, L) |
| P37 | KDF cost ignored | missed (W, L) |
| P38 | Windows DACL not protected | caught (W): `a_restricted_file_is_owner_only`, perry-brain `test_ensure_token_creates0600` |
| P39 | Owner-only check accepts group bits | caught (L): `a_fresh_file_is_not_reported_owner_only_unless_restricted` |
| P40 | F13 evdev code wrong | caught (L): `every_column_names_each_key_once` |
| P41 | ISO section key VK wrong | caught (W): same |

P23 matters for Stop on Linux: a CLI child that needs `SIGTERM` to save state would get `SIGKILL` and no test would notice. Swift's `CLIProcessLifetimeTests` check the escalation but not that the first signal is a polite one. Smallest fix: in the fixture test that traps `SIGTERM` to exit 0, assert exit status 0 on Linux.

The perry-platform live tests were run against a baseline first: Windows 1 of 1 and Linux 4 plus 1 locked-keyring test passed unmutated. One Linux live run failed when WSL refused to start (`Wsl/Service/CreateInstance/E_FAIL`); it was rerun and passed.

## perry-guide completeness

Every public type, function, constant and property in `Packages/PerryGuide/Sources` has a Rust counterpart. A script matched 408 public Swift declarations against the Rust sources by name. The 8 it could not match are renames: `resume(withAnswer:)` is `resume_with_answer`, `screenshotMIMEType` is `screenshot_mime_type`, `enqueue(executablePlan:)` and `enqueue(agentPlan:)` are `enqueue_executable` and `enqueue_agent`, and the four `errorDescription` properties are `Display` impls. The bundled skill files in `desktop/crates/perry-guide/resources` are byte-identical to `Packages/PerryGuide/Sources/PerryGuide/Resources`.

I read the Swift and Rust side by side for `ClickAdvanceMatcher`, `RoutineReplay`, `ResumableTaskRunner` and `WorkspaceUndo`. Every Swift branch has a Rust equivalent. The extra Rust branches are in finding 14. I did not read `GuideEngine`, `RuntimeLadder`, `TaskStore` and `MemoryStore` line by line; the mutation and golden runs cover them only in part.

## Golden files

I built `swift-golden-guide` from a scratch copy of `desktop/tools/swift-golden` and `Packages/` and ran it into a scratch folder. All 24 top-level entries and their subfolders exist in both. Byte comparison differs for 21 files. After sorting keys and masking UUIDs, timestamps, temp paths and digests, every file matches except for key order inside JSON strings that hold whole encoded objects (`intent-cards.json` `encoded`, `journals/legacy.json`) and unordered arrays from Swift dictionaries and sets (`memory/configuration.json`, `memory/memory.json` category order). Those orders are random in Foundation, and the Rust tests parse the embedded JSON before comparing (`tests/swift_golden.rs:203-205`). So the fixtures still match the Swift code.

The golden tests compare whole values: `assert_same` (`swift_golden.rs:92-94`) is full equality after converting every number to `f64`. Two caveats. Integers above 2^53 (device and inode numbers) lose precision in that conversion, so a small identity difference would pass. Task files go through `masked` (`:1048-1065`), which drops paths, ids and revisions by design (`DIVERGENCES` 4).

Stored formats with no golden coverage:
- A user-saved app skill file (`AppSkillLibrary.save`), only the bundled ones (`skills.json`).
- Skill activation in defaults. Swift stores it in `UserDefaults` (a plist); Rust stores `defaults.json` (`perry-platform/src/defaults.rs:32-42`). They cannot match, and nothing records the format.
- The Linux and Windows file identities in undo receipts (`DIVERGENCES` 2), by necessity.

## Recorded differences

| Recorded | Swift | Rust | Safe |
|---|---|---|---|
| Malformed synthesis JSON error (`swift_golden.rs:44-47`) | `NSCocoaErrorDomain` 3840 text | `RoutineError::MalformedJson` | Yes. Both reject. |
| Undo fixture identities (`:48-52`) | macOS `lstat` device and inode | `SystemAnchoredFileSystem` identities | Yes. Receipts never cross systems. |
| Grant times moved to now (`:53-58`) | Fixture times | Shifted before decoding | Yes for the test. It means the golden files never test an expired grant on load. Findings 5 and the grant tests cover expiry. |
| Task paths and ids (`:59-63`) | Generator's temp paths | Compared after decoding | Yes. |
| Trailing JSON comma (`progress.md:68`) | `JSONSerialization` accepts one in the first parse | Same, now | Yes. It matches Swift. |

## App tables

`perry-guide/src/app_identity.rs:61-69`.

Checked against the vendors:

| Mac app | Windows given | Check | Linux given | Check |
|---|---|---|---|---|
| Keychain Access | none | Credential Manager has no own executable; it opens in Control Panel. | `org.gnome.seahorse.Application.desktop` | Correct. Seahorse's desktop file ID since 2019 ([GNOME commit](https://lists.gnome.org/archives/commits-list/2019-January/msg02666.html), [Debian source](https://sources.debian.org/src/seahorse/47.0.1-3/data)). |
| 1Password 8 | `1Password.exe` | Matches the installed app. | `1password.desktop` | Matches the vendor's deb and rpm. A community Flatpak uses `com.onepassword.OnePassword` ([1Password community](https://1password.community/discussion/141879/suggestion-improvements-to-the-1password-uninstallation-guide-on-linux-with-flatpak)). |
| 1Password 7 | `1Password.exe` | Same executable name. | `1password.desktop` | 1Password 7 had no Linux app; harmless. |
| LastPass | none | Missing. LastPass ships a Windows desktop app through the Microsoft Store and its Universal Windows Installer ([LastPass community](https://community.lastpass.com/discussion/2145/meet-your-new-lastpass-for-windows-desktop-app)). Executable name not verified; read it from an install. | none | Correct. No Linux desktop app. |
| Bitwarden | `Bitwarden.exe` | Matches. | `bitwarden.desktop` | Matches the deb and AppImage. Missing the Flathub ID `com.bitwarden.desktop.desktop` and the Snap ID `bitwarden_bitwarden.desktop`. |
| Dashlane | none | Correct. Dashlane retired its Windows app on 10 January 2022 ([Dashlane](https://www.dashlane.com/blog/web-first-faq), [migration guide](https://dashlane.com/blog/business-migration)). | none | Correct. |
| Keeper | none | Missing. Keeper ships a Windows desktop app, installed under `%ProgramFiles%\keeperpasswordmanager` ([Keeper docs](https://docs.keeper.io/enterprise-guide/deploying-keeper-to-end-users/desktop-application)). Executable name not verified. | none | Missing. Keeper ships a Linux Snap, `keepersecurity` ([Keeper blog](https://keepersecurity.com/blog/2025/11/04/keeper-desktop-now-available-on-the-linux-snap-store/), [Snapcraft](https://snapcraft.io/install/keepersecurity/rhel)), and older deb and rpm packages. |

System credential surfaces, all missing:

| Surface | Identity to add |
|---|---|
| Windows Credential Manager | No own executable. It is a Control Panel page, so match the window title "Credential Manager" in the guide's title keywords, or the Control Panel window's class plus title. |
| Windows Security credential prompts | `CredentialUIBroker.exe` hosts the "Windows Security" credential dialog. |
| UAC | `consent.exe` ([Windows Report](https://windowsreport.com/consent-exe/)). It runs on the secure desktop, which UI automation cannot read, but listing it costs nothing. |
| Windows Security app | `SecHealthUI.exe`. |
| GNOME Passwords and Keys | Seahorse, present. |
| GNOME Keyring unlock prompt | `gcr-prompter` (WM class `Gcr-prompter`). |
| KWalletManager | `org.kde.kwalletmanager.desktop` on KF6 packages, `org.kde.kwalletmanager5.desktop` on KF5 ones ([KDE bug 492138](https://bugs.kde.org/show_bug.cgi?id=492138), [Arch file list](https://archlinux.org/packages/extra/x86_64/kwalletmanager/files/), [Debian file list](https://packages.debian.org/sid/i386/kwalletmanager/filelist)). Also the `kwalletd` unlock prompt. |
| polkit on KDE | `polkit-kde-authentication-agent-1` (`org.kde.polkit-kde-authentication-agent-1.desktop`). |
| polkit on GNOME | Drawn by `gnome-shell` itself, so no app ID separates it from the shell. Match the dialog by title ("Authentication Required") or refuse to read GNOME Shell's system modal dialogs. |

Two unverified names (LastPass and Keeper on Windows) need one look at an installed copy. The GNOME polkit dialog cannot be keyed by app at all, which is a second reason to fix finding 1c first.

## perry-platform safety review

I read all 81 `unsafe` blocks and functions (`child_process.rs` 21, `secrets/windows.rs` 19, `permissions/windows.rs` 9, `identity.rs` 8, `process.rs` 5, `private_file.rs` 3, plus their helpers) and every Win32, D-Bus and Linux syscall use.

Sound:
- Handle lifetimes. Every Win32 handle is wrapped in `OwnedHandle` or a drop guard and closed once (`child_process.rs:291-298`, `permissions/windows.rs:65-71`, `process.rs:65`, `:75`, `private_file.rs:74`).
- Buffers. Every out-buffer is sized by the API's own size query and aligned for its struct (`private_file.rs:72`, `:96`, `:118`; `permissions/windows.rs:23-34`). `name_to_handle_at` gets a 128-byte handle matching `MAX_HANDLE_SZ` (`identity.rs:193-217`).
- Wide strings are NUL-terminated everywhere (`secrets/windows.rs:105-107`, `identity.rs:543-545`, `child_process.rs:287-289`, `private_file.rs:60-62`, and `HSTRING`).
- Launch ordering. Windows children start suspended, join the job, then resume, and are killed if any step fails (`child_process.rs:363-384`). Linux children get their own process group in `spawn` itself (`:136`). There is no window in which a child runs outside its group or job.
- Linux anchored operations use `openat`, `mkdirat`, `renameat2(RENAME_NOREPLACE)` and `O_NOFOLLOW|O_EXCL` on a held directory descriptor (`identity.rs:314-357`). No time-of-check to time-of-use gap there.

Flagged:
1. Windows anchored operations are path based (`identity.rs:553-595`). `WindowsDirectory` keeps a handle but every child operation reopens `self.path.join(name)`. The design relies on the held handles denying delete sharing, so NTFS refuses to rename an open directory or its ancestors. That holds for local NTFS and ReFS. It does not hold on SMB shares, where the server decides. Opening children relative to the held handle (`NtCreateFile` with `RootDirectory`, `SetFileInformationByHandle` with `FILE_RENAME_INFO.RootDirectory`) would remove the gap.
2. The job-name collision (finding 3).
3. The `WindowsChild` lock order (finding 9).
4. `private_file.rs` sets permissions after the secret is on disk (finding 13). Also `os()` at `:56-58` maps any `HRESULT` to `code & 0xFFFF`, which is wrong for non-Win32 failures; error text only.

Also checked: `GetForegroundWindow` and token elevation (`permissions/windows.rs:73-117`) fail soft. `RegGetValueW` with a 1 KiB buffer (`:20-35`) returns `None` for longer values instead of failing; acceptable for the switches it reads. The key code table (`hotkeys/keymap.rs:43-157`): I checked all 121 rows against Carbon `kVK_*`, Windows `VK_*`, X11 keysyms and Linux `input-event-codes.h`. All correct. The Mac JIS keys (`kVK_JIS_Yen` 0x5D, `Underscore` 0x5E, `KeypadComma` 0x5F, `Eisu` 0x66, `Kana` 0x68) have no row, and keypad keys have no Qt name, so a KDE shortcut on `Num+1` cannot be read.

## Verdict

The perry-guide port is faithful and complete: every Swift test has an honest twin except the keychain test, every public item exists, and the golden files still match Swift. It is not yet safe to ship on Windows and Linux, because the protected-app list there is incomplete, untested and bypassed by the agent path, the Windows process-tree kill is untested, and 39 of 95 deliberate breaks, many in link, approval and secret handling, pass every test.
