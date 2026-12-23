# Audit: perry-core and perry-runtimes against PerryCore and PerryRuntimes

Date: 2026-11-11. Scope: `desktop/crates/perry-core` and `desktop/crates/perry-runtimes`, compared with `Packages/PerryCore` and `Packages/PerryRuntimes`.

All work ran in a scratch copy of `desktop/`, with its own target directory. No repository file changed except this one. Baseline in the copy on macOS: every test in both crates passes, and none is ignored.

## Counts

| Item | perry-core | perry-runtimes | Total |
|---|---|---|---|
| Swift tests compared with their Rust twin | 74 | 101 | 175 |
| Weakened tests, material | 1 | 1 | 2 |
| Weakened tests, minor | 0 | 3 | 3 |
| Mutations tried | 19 | 23 | 42 |
| Mutations no test caught | 4 | 10 | 14 |
| Missing or stubbed public items | 0 | 0 | 0 |
| Items moved to perry-platform | 2 | 0 | 2 |
| Unrecorded behavior differences | 4 | 1 | 5 |

There is no `todo!`, `unimplemented!`, `#[ignore]` or fixed return value in either crate. The golden fixtures still match fresh Swift output.

## Findings, most severe first

### 1. High: the default CLI runner is never tested

Swift `CLIRuntimeTests.swift:156-167` (`testNonZeroExitThrowsWithStderr`) builds `CLIRuntime` with the real default runner and runs `/usr/bin/false`.

Rust `perry-runtimes/tests/cli_runtime_tests.rs:201-231` passes its own `command_runner` closure. That closure re-implements the exit-code check itself. So the production runner in `perry-runtimes/src/cli_runtime.rs:365-388` never runs in any test.

Mutation evidence: removing the exit-code check at `cli_runtime.rs:379` (R01) and removing the stdout trim at `cli_runtime.rs:385` (R02) both pass every test. A Claude Code failure would then come back as an empty success.

Smallest fix: pass `None` as the runner. Point the locator at a copy of the fixture binary whose config makes it exit 1 with stderr text, the way `AuthenticationProcessFixture` does. Assert the error contains `exited` and the stderr text. Add one success case that asserts trimmed stdout.

### 2. High: a repeated non-idempotent action is not tested

`perry-runtimes/src/do_supervisor.rs:464-471` (`reserve`) rejects a second attempt at an action whose policy cannot repeat. Swift has the same rule (`DoSupervisor.swift`, `reserve`).

Mutation R19 drops `|| !action.idempotency.can_repeat()`. Every test still passes. The supervisor would then run a non-idempotent action twice. Swift's suite has the same hole: no test under `Packages/PerryRuntimes/Tests` mentions a duplicate action. The port copied the gap.

Smallest fix: add a test to `typed_do_supervisor_tests.rs` that runs the same `NonIdempotent` action ID twice and expects `DuplicateAction` with no second executor call. Add a twin for the keyed case that expects `ConflictingIdempotencyKey`.

### 3. Medium: safety rules with no test

Each of these mutations passed every test:

| ID | Mutation | Location | Effect |
|---|---|---|---|
| R22 | Trash entry name may be `..` | `execution_plan.rs:903` | A restore could name the Trash's parent. |
| R06 | Digest length `== 64` changed to `>= 64` | `execution_approval_grant.rs:57` | A grant with an over-long digest decodes. |
| R21 | Fabricator prefix made case-sensitive | `workspace_file_plan_fabricator.rs:14` | "Create a file" stops planning. |
| C07 | Voice dictionary applied shortest phrase first | `voice_configuration.rs:295` | "new york" can be rewritten by a "new" entry first. Swift: `VoiceConfiguration.swift:271`. |
| C16 | Whitespace-only TaskID accepted | `perry-core/src/task_id.rs:41` | A blank task ID is accepted. |

Smallest fix: add one assertion for each. The cases are `is_safe_trash_entry_name("..") == false`, a 65-character digest in grant decode, an upper-case goal in the fabricator golden set, a two-entry dictionary where one key is a prefix of the other, and `TaskId::try_new("  ")` failing. Swift lacks these tests too.

### 4. Medium: transcript store delete-failure test uses a test double

Swift `TranscriptStoreTests.swift:430-462` sets the directory to mode 0o555 on the real file system. Rust `transcript_store_tests.rs:342-365` uses `ReadOnlyDirectoryFileSystem` (`tests/common/mod.rs:96-151`), which fakes the failure. Windows has no 0o555, so a double is reasonable there. On Unix the real path goes untested.

Smallest fix: add a `#[cfg(unix)]` variant that chmods a real temp directory and uses `StdFileSystem`.

### 5. Low: unrecorded differences from Swift

None of these is in `progress.md` or a `DIVERGENCES` list. Each was confirmed by reading both sides, and items a and b by running Swift.

a. Dictation backup files with an impossible date. Swift `DictationBackup.swift:81` uses lenient `Calendar.date(from:)`, which turns month 13 into January of the next year (run: `2020-13-01` gives `2021-01-01`). So Swift prunes such files. Rust `dictation_backup.rs:121` uses `NaiveDate::from_ymd_opt`, so they are never pruned. Safe; record it.

b. CRLF in backup files. Swift splits on the Character `"\n"` (`DictationBackup.swift:48`). `"\r\n"` is one Character, so the split does not happen (run: `"a\r\nb"` gives one part). Rust splits on the `'\n'` byte (`dictation_backup.rs:75`), so it reads CRLF lines Swift drops. Safe, since Rust only writes `\n`; record it.

c. Percent-encoded hosts. Rust `network_endpoint_policy.rs` parses the host itself and rejects `http://%31%32%37.0.0.1`. Swift reads `URL.host`. Stricter, so safe; record it.

d. Terminal bundle IDs. `voice_configuration.rs:288` keeps the four macOS bundle IDs. On Windows and Linux the frontmost-app identity is never a bundle ID, so the terminal line-joining branch can never run. This matches Swift on paper but is a feature gap for the port. Record it, and decide the Windows and Linux identities in Phase 2.

e. Error text. Swift `WorkspaceFileRuntime.swift:766` says `typed workspace path requires directories`. Rust reports `typed workspace path contains an unavailable directory` from `open_directory` (`workspace_file_runtime.rs:590`). Both fail closed. Record it if copy parity matters.

Checked and not a difference: `{:.2}` against `String(format: "%.2f")` on 0.125, 0.375, 2.675, 1.005 and 0.005. Both give the same text.

### 6. Low: minor test weakenings

- `codex_runtime_tests.rs:225-232`. Swift `CodexRuntimeTests.swift:187-201` passes `PERRY_CODEX_PATH` and `PATH` and checks that both are ignored. `bundled_locator` takes no environment, so the test cannot offer them. Equivalent by construction. Keep it, but name the reason in the test.
- `strict_action_decoding_tests.rs` and `typed_execution_plan_tests.rs:304` round-trip through Rust's own `to_json`. Swift encodes with synthesized `JSONEncoder`. The golden files cover the shape, so the risk is small.
- `typed_workspace_file_runtime_tests` uses `TempDirectory` (`tests/common/mod.rs:28-48`), which resolves symlinks up front. On macOS Swift's temp path goes through `/var`, a symlink to `/private/var`, so Swift also tests workspace symlink resolution. Rust does not. Add one test that binds the workspace through a symlinked path.

### 7. Low: mutations missed at boundaries or with near-equivalent effect

- R03, `execution_approval_grant.rs:144`, `<=` changed to `<`: expiry at exactly now. Rust reads the wall clock, as Swift does, so the boundary cannot be tested without an injected clock.
- C13, `dictation_learning.rs:30`, `>` changed to `>=`: an observation exactly 20 s after insertion.
- C19, `dictation_learning.rs:30`: an observation dated before its insertion.
- R17, `workspace_file_runtime.rs:597`: a link check in `approved_identity`. A symlink cannot share the approved file's inode, so this is close to equivalent.
- R20, `do_supervisor.rs:300`: the `Stopped` event's reason text.
- R23, `do_supervisor.rs:177`: the 1 ns minimum timeout. Equivalent, because the decoder rejects a zero timeout (`execution_plan.rs:251`).

Add the C13 and C19 boundaries to `personal_dictionary_learner_tests.rs`. They are cheap.

### 8. Low: code quality

- `perry-core/src/dictation_backup.rs:50` calls `timestamp_opt(...).unwrap()`. It panics for a `Date` outside chrono's range. Fix: return `Option` and treat it as "no day file".
- `perry-runtimes/src/execution_plan.rs:190-193` calls `json::encode(...).unwrap_or_default()`, and grant `encode` does the same. Encoding a `serde_json::Value` cannot fail, so an empty digest input would hide a bug. Fix: `expect` with the reason, or return the bytes from an infallible writer.
- `perry-runtimes/src/bin/perry-runtimes-fixture.rs` is a test fixture built as a binary of the production crate. Cargo builds and installs it with the crate. Fix: move it to a dev-only crate or behind a `required-features = ["fixture"]` gate.
- `direct_ai_provider.rs` `official_host` has one caller. Inline it.
- `tests/common/mod.rs` has `///` comments on test helpers. These are not public API docs, so the repo rule says to remove them.
- No `unsafe` in either crate. Both forbid it. No non-doc `//` comments in `src`. The four traits (`Confirmer`, `TypedActionVerifier`, `ExecutableActionExecutor`, `FromJson`) mirror Swift protocols and have several implementations.
- The other `unwrap` calls in `src` are on `Mutex` locks and `LazyLock` regexes. `execution_plan.rs:823` runs after `enum_payload` has checked the case name. All three are fine.

## Test fidelity detail

I compared all 175 pairs for inputs, assertion count and strength, and expected values. Everything not named above is faithful.

perry-core: TrustGuard, EndOfTurn, VoiceConfiguration, SymbolicHotkeys, PersonalDictionaryLearner, DictationBackup, IntegrationDescriptor, NetworkEndpoint, ActivityLog, TranscriptStore (except finding 4).

perry-runtimes: StrictActionDecoding, TypedForegroundExecution, ExecutionApprovalGrant, ExecutionApprovalRegistry, WorkspaceFilePlanFabricator, CodexRuntime (except the locator note), CLIProcessLifetime, CLIRuntime (except finding 1), TypedExecutionPlan, TypedDoSupervisor, TypedWorkspaceFileRuntime.

Documented substitutions I accept:
- Process tests launch `perry-runtimes-fixture` instead of `/bin/sh` and `/bin/sleep`.
- `cli_runtime_tests.rs:128-135` and `:163-169` use `cfg!` to expect per-OS paths and shells, as `progress.md` records.

## Mutation detail

Run in the scratch copy with `cargo test -p <crate> --no-fail-fast`. Each file was restored after its run, and a final `diff -rq` against the repository showed no change.

Caught, perry-core (15):
- C01, C02: shell tier.
- C03: IPv6 loopback.
- C04, C05, C06: end-of-turn timing. C05 and C06 were caught only by the golden replay, not by a Swift twin.
- C08: vocabulary sort.
- C09, C10: persistence version checks.
- C11: CSV quoting.
- C12: backup prune boundary.
- C14: `/` escape.
- C15: double format threshold.
- C17: quarantine name.
- C18: markdown text.

Caught, perry-runtimes (13):
- R04: future grant.
- R05: validity bound.
- R07: trash approval floor.
- R08: timeout bound.
- R09: idempotent non-reversible.
- R10: `..` in paths.
- R11: canonical `\/`. The first form did not compile; a corrected form was caught.
- R12: `DISABLE_AUTOUPDATER`.
- R13: login exit code.
- R14: pipe limit boundary.
- R15: group kill escalation.
- R16: last Codex message.
- R18: workspace binding identity.

Missed (14):
- perry-core: C07, C13, C16, C19.
- perry-runtimes: R01, R02, R03, R06, R17, R19, R20, R21, R22, R23.

Findings 1, 2, 3 and 7 cover each one.

## Completeness

Every public Swift type, function, constant and enum case in both packages has a Rust counterpart. The `errorDescription` members are `Display` impls. `DictationWords`, `PersonalDictionaryLearner` and `VoiceTextPolicy` became module functions. `PerryPermissionProbe`, its status and its snapshot became `permission_probe::PermissionSnapshot` plus the perry-platform `PermissionProbe` trait.

Two items were moved to perry-platform, by design:
- `SymbolicHotkeys.load`, which reads the macOS plist, is now the `SystemHotkeys` trait.
- `requestMicrophone` is on the platform probe.

Every Swift error-message literal appears in Rust, with these exceptions:
- `unknown ... variant` and `unknown workspace receipt effect` sit in `default:` branches that `enumPayload` makes unreachable.
- The `requireDirectory` message is covered in finding 5e.

Branch comparison found no Swift branch without a Rust equivalent outside the recorded differences.

## Golden files

I rebuilt `swift-golden` and `swift-golden-runtimes` (`-enable-testing`) and wrote fresh output to scratch: 13 core entries and 90 runtimes files. The file sets match the fixtures. After sorting keys with `jq -S`, the only remaining differences are:
- random UUIDs: the `fabricated.json` action IDs, and the `id` in `grant-action.json` and `grant-plan.json`;
- key order inside JSON embedded as strings: `codable.json` and `receipt-results.json`.

The fixtures are current.

Both golden tests compare whole outputs:
- `perry-core/tests/swift_golden.rs` compares bytes for the activity log, backup, export, markdown, CSV and dictionary, compares codable values whole, and replays end-of-turn event by event.
- `perry-runtimes/tests/swift_golden.rs` compares canonical plans byte for byte. It compares decode outcomes, grants, receipts, URLs, login and Codex parsing, the policy table, validation, the fabricator and the environment as whole values.
- The fabricator compares the whole fixture object (`goal`, `taskID`, `requestedScopes`, `actions`). Action IDs, which are random, are checked for UUID format only.

## Recorded differences

Each item in `progress.md` Phase 1a and 1b and in both `DIVERGENCES` lists matches the Swift source:
- `NetworkEndpointPolicy.swift:46` uses `hasPrefix("127.")`.
- `ExecutionPlan.swift:421` splits on graphemes.
- `WorkspaceFileRuntime.swift:994` trims.
- The CLI environment is at `CLIRuntime.swift:228-233`.
- The candidate paths and the group kill are as described.

I ran Swift for the separator claim. `a𝐀b` splits into `a` and `b`, and `a😀b` does not split, as recorded.

Every Rust choice is safe: each is either stricter than Swift or a platform necessity. The one that loosens a check is IPv6 loopback: expanded `0:0:...:1` is accepted. That is still loopback, so it is safe.

## Verdict

Both crates are sound to build on. The code matches Swift closely, and nothing is stubbed. Fix findings 1 and 2 first. They are cheap, and they guard the two behaviors where a regression would do harm unseen: a CLI failure reported as success, and a non-idempotent action run twice.
