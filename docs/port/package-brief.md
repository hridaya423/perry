# Brief for a phase 2 work package

You are porting one work package of Perry's Windows and Linux version. Perry is a macOS Swift app in this repository. The Mac app stays in Swift, untouched. Windows and Linux get a Rust engine in `desktop/` (a Cargo workspace) inside a Tauri 2 app. The owner's bar: behavior the same as the Mac app, or better. "The same" is proven by porting every Swift test under the same name with the same assertions.

## Owner direction, 2026-11-12: build first

The owner's words: "ignore wasting just time and effort on TESTS, and focus on building the whole thing." This section overrides everything below it that conflicts.

- The goal is a Perry that runs on Windows and Linux and does what the Mac app does. Spend your time on product code.
- Do not port Swift tests one by one. Do not run break-a-check mutation rounds. `test-parity.sh` reporting missing tests is fine. Write a test only when you need it to develop a piece of logic, or to pin a rule that guards the user (consent, approval, redaction, protected apps, Pause, Stop, a process kill). Keep those few and sharp.
- The existing tests must keep passing. Do not delete or weaken them to get a build through.
- Evidence that you are done: the whole workspace builds with clippy clean on Windows and Linux through `desktop/scripts/test-on-pc.sh`, existing tests pass, and the feature is seen working. For anything visible, run it on Linux under Xvfb in WSL, capture screenshots, copy them to `build/evidence/` and look at them yourself.
- Still in force from below: derive behavior from the Swift code, same strings and stored formats, record deliberate differences, no edits to `App/`, `Packages/`, `AppTests/`, the dependency list, the PC rules, no commits.
- You own whole crates or directories, named in your task. Inside them you may edit any file, including `Cargo.toml` and `lib.rs`. Outside them, add only what your task allows and report it.
- Proof of the critical properties comes later, by formal verification, once the app works.

## Read first, in this order

1. `AGENTS.md` and `desktop/AGENTS.md`. Follow the commands and rules there.
2. The port section at the top of `progress.md`, including the "Phase 2 P0" entry.
3. `docs/port/phase2-plan.md`: sections 1, 2, 5, 6, 7.1, your package in 7.2, and the rows for your files and tests in sections 3 and 4.
4. `desktop/crates/perry-contract/README.md` and the P0 code your package builds on.
5. `docs/port/audit/core-runtimes.md`, `brain.md` and `guide-platform.md`. Independent audits of earlier ports found the same faults each time. Do not repeat them.

## What the audits found, and what you must do instead

- Tests that passed their own test double where Swift used the real type. Test the real type. Use a fake only for the operating system or an external process.
- Safety rules with no test. For every check that guards the user (consent, approval, redaction, path containment, protected apps, Pause, Stop, a process kill), there must be a test that fails when the check is removed. Before you finish, break at least 15 such checks one at a time with `test-on-pc.sh --mutate` (see Testing) and confirm a test fails each time. Add a test for every break that passes. Save the tables under `build/evidence/mutations/`.
- Differences from Swift that were never written down. Record every deliberate difference in `progress.md` and in the crate's `DIVERGENCES` list, with the Swift `path:line`.
- Processes that outlived Stop on Windows. Every child process goes through perry-platform's launcher, which uses a job object on Windows and a process group on Linux.
- Tables keyed by macOS bundle IDs that matched nothing on Windows or Linux. Any such table in your scope needs per-system entries and a test per system.

## Rules

- Derive every field, event, string and rule from the Swift code. Do not invent product behavior. Same strings, same decisions, same stored formats, so files the Mac app wrote load in Rust and the reverse.
- Port every Swift test mapped to your package in `desktop/parity/app-tests.tsv`, under the same name, with the same assertions. Never weaken, skip or delete an assertion. `desktop/scripts/test-parity.sh <package>` must report 0 missing.
- Where the Swift has a defect that harms the user, fix it in Rust, pin the fix with a test, and record it. Otherwise match Swift exactly.
- Stay inside the files your package owns in section 7. Never edit `App/`, `Packages/`, `AppTests/` or another package's module directory. Other agents are working in this checkout at the same time.
- Shared files: you may add fields only in your own slice file under `perry-contract/src/state/`, and then you must regenerate `contract.ts` (`PERRY_UPDATE_CONTRACT=1`, see the P0 entry). You may add a dependency line to your crate's `Cargo.toml` and the workspace `Cargo.toml` only for a crate on the approved list; re-read the file just before you edit it, and add lines without reordering. Anything else in a shared file: stop and report.
- Approved dependencies beyond what the workspace already uses: tauri 2, Svelte 5, ts-rs, cpal, sherpa-onnx, ort, tokio-tungstenite, the full `windows` crate, x11rb, smithay-client-toolkit, atspi, pdfium-render, whatlang, velopack, tiny-skia. Anything else needs the owner's approval: stop and report.
- `unsafe` only in perry-platform, each block with a `// SAFETY:` line. No other code comments except public API docs and notes on external constraints. No single-implementation traits outside perry-platform, no wrappers called once, no defensive checks for impossible states, no tests that cannot fail.
- No git commit, no git push. Do the work yourself; start no subagents.

## Testing

- `desktop/scripts/test-on-pc.sh <crate>` builds, runs clippy and runs tests on the Windows PC and in its WSL2 Ubuntu. It queues concurrent runs behind a lock, so a wait is normal. The WSL image now sits on a slow hard disk; Linux runs take longer than Windows runs.
- The PC is shared and a person uses its desktop. Open no windows there, send no keyboard or mouse input, and start nothing in the logged-in session, unless your task text below says a time window is open. Tests that need a live desktop are written, marked `#[ignore]` with a `live_` name, listed in your final message, and left for a later run.
- Never copy the workspace on the PC or in WSL, and never point a build at your own target directory there. On 2026-11-12 such copies filled D: (the owner's disk too), and Ubuntu's file system shut down. The script has a mode for each case that needed a copy; they reuse one fixed directory per system, under the same lock. Details are in "Private and mutation runs" in `desktop/AGENTS.md`.
- Other agents' unfinished test files in a shared crate can break a shared run. Retry once, then run `desktop/scripts/test-on-pc.sh --private <crate> <your test files>`. It builds the whole workspace but keeps only the named entries of that crate's `tests/`. Say plainly which runs were private.
- Run the break-a-check step with `desktop/scripts/test-on-pc.sh --mutate <crate> <patch>... -- <test target>...`. Write one patch per broken check (`diff -u`, paths relative to `desktop/`) in your scratchpad on the Mac. The script applies one patch at a time, runs the named tests with a timeout, restores the files and writes a table per system. Use `PERRY_PC_SYSTEMS=linux` or `windows` for a break that only one system has.
- A run refuses to start when D: has under 30 GB free or the Ubuntu image is over 110 GB. Stop and report it; do not delete anything to get past it.
- This MacBook's disk is full (about 5 GB free on 2026-11-11); the Mac mini's is too. Build nothing extra here. `~/.cargo/bin/blaze check` is the only local build allowed, and it is not evidence: on 2026-11-12 it reported "Fresh, nothing to rebuild" while a file had a type error that both PC systems hit. Compile evidence comes from the PC. Do not build other targets, release builds or scratch copies on this Mac.
- No test may call a real model provider or a real third-party service.

## Records

- Keep an entry for your package in the port section at the top of `progress.md` current as you go: done, remaining, evidence paths, differences from Swift. Another agent must be able to resume from it if you are interrupted.
- Update the crate table in `desktop/AGENTS.md` if what a crate holds has changed.

## Done

Your package's done bar in section 7.2 is met. Its crates pass on Windows and Linux through the script with clippy clean. The parity script reports 0 missing for your package. The break-a-check log shows every break caught. Evidence is output you saw in this session; quote the counts. If you cannot finish, say exactly what remains.

## Final message

Test counts per system. Parity output. Break-a-check totals. Dependencies added. `live_` tests left to run. Every difference from Swift with `path:line`. Every correction you made to the plan. What later packages must know.
