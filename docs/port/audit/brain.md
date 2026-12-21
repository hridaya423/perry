# Audit: perry-brain (Rust port of PerryBrain)

Audited 2026-11-11 against the working tree (uncommitted). Swift: `Packages/PerryBrain`. Rust: `desktop/crates/perry-brain`. All runs used a scratch copy; nothing in the repository was changed except this file.

## Counts

| Item | Count |
|---|---|
| Swift tests compared with their Rust twins | 440 of 440 (441 Rust twins, 0 missing) |
| Weakened tests | 2 suites (PersonalDetails, RedactingToolProvider: a name-list double replaces NLTagger) |
| Mutations tried / missed | 31 tried (target was 60; see Mutations), 15 missed (2 of them equivalent) |
| Missing or stubbed items | 4 (`respond(to:instructions:)`, real name detector, real on-device model, `perry-brain-smoke`) |
| Prompts or requests without golden coverage | 14 groups (listed below); 1 differs |
| Recorded differences checked | 0 of 16: the list does not exist |
| Unrecorded differences | 9 |
| Flaky runs | 4 of 8 Windows cargo runs hit rustc toolchain faults (1 of 2 baseline, 3 of 6 mutation runs); 0 of 2,400 Stop and Pause loop runs |

## Method

- Baseline: `cargo clippy -D warnings` and `cargo test -p perry-brain --all-features` on the PC, Windows (`D:\brain-audit`) and WSL Ubuntu (`~/brain-audit`), each with a private target dir and cargo home. Linux: 459 passed, 0 failed, 2 ignored. Windows: same, on the second run.
- Test fidelity: every Swift test paired with its Rust twin by name. Literals and assertion counts compared by script. Every flagged pair read by hand. The AgentLoop, ToolGate, ToolConsent, ClickGrounder, Codex, ConversationContext, Deixis, ModelFit, LocalServer, MCPServer, SocketAuth, provider error, ClaudeCode, Acp and HTTPStreaming suites read in full.
- Mutations: 99 source edits prepared; 31 run, one at a time, against a scratch copy with the full `perry-brain` suite per mutation. 29 ran on WSL (about 150 s each), 2 on Windows (about 1,100 s each). The run stopped there because of the PC disk (see Mutations).
- Golden: `swift-golden-brain` rebuilt from a scratch copy on this Mac and run fresh. Output diffed against `tests/fixtures/swift-golden`. A second scratch Swift target (`swift-audit-brain`) and a Rust example dumped the 23 tool specs and 12 texts that have no golden coverage; the two dumps were diffed.
- Concurrency: the six Stop, Pause, Steer and interrupt tests in `agent_loop_tests.rs` run 200 times each on Windows and on Linux.

## Findings, by severity

### 1. High: Pause between two tools in one turn is untested (mutation A02 survives)

Rust `src/tools/agent_loop.rs:361-384` checks `pause_requested` inside the gate before each tool and emits the "paused after" note. Replacing that check with `if false` (A02) passes every test. The only Pause tests (`tests/agent_loop_tests.rs:294`, `:314`, `:328`) pause at a turn boundary or before the first call. No test pauses while a turn holds two tool calls, and none pauses a provider that runs its own tools (Codex, Claude Code, ACP), where only this gate can hold the next tool. Swift has the same hole: `AgentLoop.swift:260-285` has the check and `AgentLoopTests.swift` has no such test.

The TLA+ model (`verification/agent-run-controls/AgentRunControls.tla`) promises that no tool starts while paused. Nothing in the Rust suite checks that promise at the place it is enforced.

Smallest fix: one test with a scripted provider that returns two tool calls in one turn. The first tool calls `loop_.pause()`. Assert the second `ToolCallStarted` never arrives until `resume()`. A second variant with `executes_tools() == true`, driving `execute_tool` through the handler.

### 2. High: Stop paths no test catches (A07, A08, A16 to A20)

- A07. `agent_loop.rs:484-487` races `stream.next()` against `cancel::cancelled()`. Replacing the cancel arm with `std::future::pending()` passes every test. If a provider stream stalls after Stop, the run hangs instead of ending Interrupted. No test uses a provider whose stream stays silent after Stop.
- A08. `agent_loop.rs:503` maps `Done(Cancelled)` to `Interrupted`. Mapping it to `Completed` passes every test. The rule in `AGENTS.md` ("Stop is never reported as completed") is not checked here. The only producer is Codex (`src/codex/provider.rs:594`, a `turn/completed` with status `interrupted`), and no test feeds that event to the loop. Swift has the same gap (`AgentLoop.swift:150`, no test sends `.done(.cancelled)`).

Smallest fix: two tests in `agent_loop_tests.rs`. One provider stream that never yields after Stop; assert `Interrupted` within a short timeout. One scripted provider that yields `Done(Cancelled)` without a Stop; assert `Interrupted`.

Other Stop and Pause paths no test catches:

- A17. `agent_loop.rs:151`: Stop no longer clears the steer queue. Passes every test. A steer typed before Stop would feed the next run.
- A18. `cancel.rs:43`: `cancel()` no longer takes the admission gate. Passes every test, including `test_no_tool_call_starts_after_stop_returns` (`agent_loop_tests.rs:543`), which progress.md describes as failing "if a later tool starts". The race it guards is real but the test's 40 rounds never hit the window. The gate is the core of the TLA+ argument and nothing pins it.
- A19. `cancel.rs:88-107`: a linked child is not cancelled when its outer token is. Passes every test.
- A20. `cancel.rs:167-174`: dropping a `TaskHandle` aborts the task but no longer cancels its token. Passes every test.
- A16. `agent_loop.rs:375`: the wall-clock budget is no longer checked before each tool. Passes every test.

Smallest fix for A18: a deterministic test that holds the gate (a test-only hook, or an executor that blocks inside `admit`), calls `cancel()` from another thread, and asserts `cancel()` does not return until admission finishes. One small test each for A17, A19, A20 and A16.

### 3. Medium: on Windows, Stop leaves CLI agents running

`src/providers/claude_code.rs:148-168` and `src/providers/acp_agent.rs:412` start children with plain `tokio::process::Command`. Stop calls `perry_platform::process::terminate(pid)` (`perry-platform/src/process.rs`), which on Windows calls `TerminateProcess` on that pid only. npm installs `claude` and most ACP agents as `.cmd` shims, so the pid is `cmd.exe` and the real agent is its child. On the PC (hidden, session 0) I killed a `cmd.exe` running a shim; its `PING.EXE` and `conhost.exe` children stayed alive. A Stopped Claude Code run on Windows keeps working and keeps its tools.

The same applies to stdio MCP servers (`src/mcp/connector.rs:488-520`, `kill_on_drop(false)`) and the Codex app server (`src/codex/process.rs:190-215`). The macOS Swift code has the same tree behavior for shims, but macOS installs do not use `.cmd` wrappers, so the gap is new on Windows.

Terminating by raw pid also races pid reuse: if the child exits and Windows reuses its pid, Stop kills an unrelated process.

Smallest fix: start these children through `perry_platform::child_process::ProcessLauncher`, which already puts each child in a kill-on-close job object, and terminate through its handle instead of a pid.

### 4. Medium: the Windows MCP bridge hands its token to any pipe owner

`src/bin/perry-mcp.rs:29` connects to `\\.\pipe\perry-mcp`, one name for every user and session on the machine. Line 66 then writes `{"token":"..."}` with no check of who owns the pipe. Another local user who creates that pipe first receives the token. Swift (`Sources/perry-mcp/main.swift:5-21`) uses a Unix socket under the user's `~/Library/Application Support/Perry`, which other users cannot reach. The token file sits in Roaming `%APPDATA%` (`perry-mcp.rs:18`), so it also follows a roaming profile to other machines.

Smallest fix: name the pipe per user and session (for example with the user SID). Create it with a DACL for the current user only and `FILE_FLAG_FIRST_PIPE_INSTANCE`. In the client, check the server pid's owner with `GetNamedPipeServerProcessId` before sending the token. Keep the token under `%LOCALAPPDATA%`.

### 5. Medium (privacy): no name redaction on Windows or Linux, and the tests hide it

`src/privacy/personal_details.rs:46-55` defaults the global detector to `NoNameDetector` (`perry-platform/src/names.rs`), which finds no names. On macOS, Swift uses NLTagger (`PersonalDetails.swift:60-65`), so "Tell Sarah Johnson..." reaches a cloud model as "Tell ⟨person 1⟩...". On Windows and Linux the full name goes to the provider. Only names the user listed themselves are hidden.

The tests do not show this. `tests/personal_details_tests.rs:13-17` installs `ListedNames(["Sarah", "Johnson"])`, so the test that Swift writes against the real tagger (`PersonalDetailsTests.swift:21-24`) passes on every OS. `redacting_tool_provider_tests.rs` does the same. These are the two weakened suites.

Smallest fix: record the loss in progress.md and the privacy copy. Rename the double so the tests state what they cover, and add one test that runs with the shipped default and asserts what a user actually gets. A real detector (Windows has no system NER; a small bundled model would be a new dependency) needs approval.

### 6. Low: the rate-limit time is always US 12-hour

`agent_loop.rs:118` fixes `"%-I:%M\u{202F}%p"`, and `short_time` (`:284-288`) uses it. Swift uses a locale-aware `DateFormatter` (`AgentLoop.swift:328-333`). My dump with a fixed reset time: Swift (en_GB) "OpenAI is out of requests until 08:00. ...", Rust "until 8:00 AM.". The golden misses this because `swift-golden-brain/main.swift:261` passes `.rateLimited(resetAt: nil)`.

Smallest fix: format with the user's locale (or 24-hour where the OS says so), and add a golden case with a fixed `resetAt` and a pinned locale.

### 7. Low: other gaps

- `AppleFoundationModelProvider.respond(to:instructions:)` has no Rust counterpart. The Mac app calls it at `App/Brain/BrainController.swift:436`. The unavailable path matches Swift.
- `src/grounding/click_grounder.rs:74` tells the model "You control a Mac." on Windows and Linux. It matches Swift byte for byte, so it is a port decision, not a bug. It should say the real OS.
- Windows builds are unreliable on the PC. The first baseline run failed with "only metadata stub found for `rlib` dependency `test`" (E0786) and "crate `ring` required to be available in rlib format". Mutation runs then failed 3 times in 6 with "only metadata stub found for `rlib` dependency `core`", "cannot find type `Vec` in this scope" and rustc exiting `STATUS_STACK_BUFFER_OVERRUN`. Every one used a private target dir on D:. progress.md blames such failures on other agents' syncs; the evidence points at the toolchain under `C:\Users\mukes\.rustup` or the machine (C: near full, pagefile on C:). Fix: free C:, then rerun with `rustup toolchain install --force 1.99.1`.
- On Windows, the `blocked-initialize` fake cannot ignore a terminate signal, so the Codex "unresponsive child" escalation path (`codex/process.rs:304`) never runs there.

## Test fidelity

- 440 Swift tests, 441 Rust twins, 0 missing. Two are ignored on both sides (live ACP registry, grounder eval).
- Assertions, literals and expected values match in every pair I read, apart from the name double above.
- No `cfg` gating hides a Swift test on any OS. Per-OS branches exist only where the platform differs (token DACL on Windows).
- `http_streaming_tests` is stronger than Swift's: it uses a real loopback server with delayed chunks.
- Fakes: `perry-brain-fake` matches `fake-mcp-server.py`, `fake-codex-app-server.py` and the shell fakes for Claude and ACP, case by case. One small change: Python's `assert jsonrpc == "2.0"` becomes `exit(1)`. Both end the process, so tests see the same thing.
- `tests/fixtures/fake-mcp-server.py` and `fake-codex-app-server.py` were copied over but no Rust test uses them. Delete them.

## Mutations

31 of 99 prepared mutations ran. 16 were caught (one, A15, by a hang past the 900 s limit), 15 were missed. A05 and A06 are equivalent: a later `cancel::check` catches the same Stop. A01 is close to equivalent: the tool host's own `admit` refuses the call, but the loop still emits a false `ToolCallStarted`.

| ID | Mutation | Result |
|---|---|---|
| A01 | tool admission ignores Stop | missed (near equivalent) |
| A02 | tool admission ignores Pause | **missed** (finding 1) |
| A03 | `interrupt()` cancels nothing | caught (3 tests) |
| A04 | no pause hold at turn boundary | caught |
| A05 | resume after Stop-while-paused reports not cancelled | missed (equivalent) |
| A06 | no cancel check after a tool returns | missed (equivalent) |
| A07 | stream wait ignores Stop | **missed** (finding 2) |
| A08 | provider cancel reported as completed | **missed** (finding 2) |
| A09 | tool budget off by one | caught |
| A10 | stop-reason mismatch accepted | caught |
| A11 | tool outside the offered set runs | caught (3 tests) |
| A12 | dropping the events no longer stops the run | caught |
| A13 | unattended question completes | caught (2 tests) |
| A14 | image sent to a text-only model | caught |
| A15 | `resume()` wakes nobody | caught (hang) |
| A16 | wall-clock budget not checked per tool | **missed** |
| A17 | Stop keeps queued steers | **missed** |
| A18 | `cancel()` skips the admission gate | **missed** |
| A19 | linked child not cancelled by its outer token | **missed** |
| A20 | `TaskHandle` drop does not cancel its token | **missed** |
| T02 | tool host runs a tool not offered on the surface (`tool_host.rs:194`) | **missed** |
| T03 | schema validation skipped | caught (Windows, 4 tests) |
| T04 | Orange denial ignored | caught |
| T06 | Orange runs without a confirmer | caught (3 tests) |
| T08 | approval wait ignores Stop (`tool_host.rs:248-253`) | **missed** (guards a Rust-only improvement no test covers) |
| T10 | fractional number accepted as integer (`tool_host.rs:327`) | **missed** |
| T12 | suggestions surface may write to integrations | caught |
| T14 | consent grant leaks across threads | caught |
| T16 | `integrations.read` runs a write | caught |
| W02 | symlink escape on read | caught (Windows, 2 tests) |
| T18 | `files.write` tier lowered (`file_tools.rs:337`) | **missed** |

Every missed mutation except T08 survives the Swift suite too: the Rust tests are faithful twins, so the gaps are inherited. That makes them fixable in both suites at once.

Not run (68): T01, T05, T07, T09, T11, T13, T15, T17, T19, T20, W01, W03 to W10, R01 to R11, O01 to O12, P01 to P15, X01 to X11. They cover the remaining gates, the workspace sandbox, redaction, OAuth checks, provider wire details and stores. They are in the scratch `mutations.py` and can run as they are.

Why the run stopped:

- WSL stores its disk in `ext4.vhdx` on C:. My two mutation target dirs grew that image from 112.3 GB to 117.1 GB. C: fell to 1.6 GB, WSL failed with I/O errors, and WSLg's `weston` crash-looped, writing a 0.29 GB dump to `%TEMP%\wsl-crashes` every two minutes (WSL keeps 10). I terminated Ubuntu and deleted my WSL dirs; usage inside the image fell from 110 GB to 85 GB. The image file does not shrink by itself.
- On Windows, with everything on D:, a two-worker build took C: from 2.6 GB to 0.2 GB in five minutes (most likely the 38 GB pagefile on C: growing), and rustc failed in 3 of 6 runs (`only metadata stub found for rlib dependency core`, `cannot find type Vec`, `STATUS_STACK_BUFFER_OVERRUN`). I stopped there. C: recovered to 2.6 GB.
- To finish: compact the Ubuntu `ext4.vhdx` (WSL shut down, `Optimize-VHD` or `diskpart compact vdisk`) to return about 30 GB to C:, or run the 68 on another machine.

## Completeness

- All 609 public Swift names map to a Rust item. Every Rust file is at least as long as its Swift source, except the loopback agent, which is equivalent.
- No `todo!`, `unimplemented!` or fixed-value stub in `src`.
- The three Apple fallbacks:
  - Names: `NoNameDetector` returns none. This matches Swift when NLTagger finds nothing. Users lose redaction of third-party names (finding 5).
  - Embeddings: perry-platform's `TextEmbedder` falls back as Swift does when `NLEmbedding` is missing, but PerryBrain never used embeddings; PerryGuide's `MemoryStore` does. Nothing is lost in this crate.
  - On-device model: `apple_foundation_model.rs` reports Unavailable with "Apple Intelligence is not available on this device", as Swift's unavailable path does. Users lose the free local model and `respond()`; the router falls through to the next provider.
- Missing: `respond(to:instructions:)`, the `perry-brain-smoke` executable (a manual smoke tool; nothing depends on it), and a shared `ProviderDecorator` file (folded into each decorator, which is fine).

## Prompts and wire formats

A fresh Swift run of `swift-golden-brain` is byte-identical to the committed `requests.json`, `streams.json`, `text.json`, `files.json` and SSE fixtures. `tests/swift_golden.rs:31` lists 0 divergences, and that is true for what the golden covers.

The golden covers five HTTP presets of 17. The other twelve share the OpenAI chat wire format with a covered one.

No golden coverage. Compared by hand or by my scratch dump:

| Item | Result |
|---|---|
| 23 tool specs (name, description, schema bytes, tier, surfaces, readOnly, caps) | identical (dump) |
| TalkPrompt, AgentTurnPrompt, conversation summary prompt | identical (dump and reading) |
| `describe` text with a reset time | **differs** (finding 6) |
| Codex app-server `initialize`, `thread/start`, `turn/start` | match by reading (`codex/provider.rs:353-470`, Swift 197-270) |
| Claude CLI arguments and stdin | match by reading (`claude_code.rs:237-238`) |
| ACP prompt and server config | match by reading |
| MCP client and server messages | match by reading |
| OAuth registration, token and authorization URL | match by reading |
| Click grounder request | match (dump; "Mac" wording kept) |
| Capability probe and local discovery requests | match by reading |

Smallest fix: add the Codex, Claude CLI, ACP, OAuth and tool-spec outputs to `swift-golden-brain`. Those are the requests most likely to drift.

## Recorded differences

The brief says progress.md "Phase 1b: perry-brain" lists 16 differences. It does not. The entry (progress.md lines 57-64) records one fixed divergence (Unicode `\b`) and the Windows token DACL. `tests/swift_golden.rs:31` `DIVERGENCES` is empty. There was nothing to check against.

Unrecorded differences I found:

1. The approval wait honors Stop (`tool_host.rs:248-253`). Swift awaits approval without cancel (`ToolHost.swift:134,141`). Safe improvement.
2. `run()` stores the loop token synchronously (`agent_loop.rs:160-169`). Swift attaches it in a task. Safe improvement: closes a Stop-before-start window.
3. Tool admission runs under the cancel gate (`agent_loop.rs:361-384`, `cancel.rs:43-78`). Swift checks without a lock. Safe improvement, matches the TLA+ model.
4. Windows named pipe shared by all users (finding 4).
5. Windows terminate reaches only the direct child (finding 3).
6. No third-party name redaction off macOS (finding 5).
7. Fixed 12-hour time format (finding 6).
8. Codex `SHELL` is `/bin/sh` on Linux; ACP install dirs differ per OS. Expected, but not written down.
9. The Windows build failures are attributed to other agents; my evidence points at the toolchain or the near-full C: drive (finding 7).

Smallest fix: list these in the progress.md entry, and add the behavioral ones to `DIVERGENCES` or a pinned test.

## Concurrency

- `cancel.rs`: `cancel()` takes the gate, so a cancel either happens before an admission check or after the admitted work starts, never between. `linked` (88-107) cancels the child when the parent cancels. `TaskHandle` drop (167-174) cancels and aborts. Read and found correct.
- `interrupt()` (`agent_loop.rs:147-158`) clears pause and steers, then cancels the token. Correct order: a Stop while paused does not resume into a tool.
- Loop runs, 200 each of six tests (pause holds at boundary, created paused, interrupt while paused, interrupt during tool calls, no tool after Stop, steer): Windows 1,200 of 1,200 passed; Linux 1,200 of 1,200 passed, run under mutation-test load.
- The gaps are in coverage, not in the code: findings 1 and 2.

## Code quality

- No `unsafe`. No non-doc `//` comments. No `todo!`.
- Every `expect` is on a piped stdin or stdout handle, or on a regex or URL literal. No run-time `unwrap` on input.
- `tool_host.rs:242` logs a tool's error text, as Swift does. No key or token reaches a log. `src` has two log calls (`tool_host.rs:242`, `talk/tool_surface.rs:45`) and the `perry-mcp` `eprintln!`s, which never print the token and preview stdin only under `PERRY_MCP_DEBUG`, as Swift does.
- `HttpDataLoading` (`http.rs:89`) and `McpHttpPerforming` (`mcp/connector.rs:249`) are the same trait twice. Merge them.
- 18 `///` doc comments sit on private items (for example `file_tools.rs:44,61`, `agent_loop.rs:324`, `personal_details.rs:93`). The repo rule allows doc comments only on public API. Delete them or move the facts to tests.
- `codex/process.rs:206` reads `PERRY_FAKE_STDERR` in production code. Inherited from Swift (`CodexAppServerProcess.swift:147`). Move it behind `cfg(test)` or a test feature.
- Unused Python fixtures (see Test fidelity).

## Verdict

Faithful port with sound concurrency code, but not ready to sign off. Its Stop and Pause guarantees are untested where they matter (A02, A07, A08, A17 to A20). On Windows, Stop leaves shim-started agents running and the MCP pipe hands its token to any local user. Mutation coverage is 31 of the 60 asked for, because the PC's C: drive ran out.
