# AGENTS.md: Perry execution contract

macOS 27 / Xcode 26.6, arm64 only. XcodeGen-generated project.

## Verified commands

```sh
build/tools/xcodegen/bin/xcodegen generate --spec project.yml          # regenerate project
xcodebuild build -project Perry.xcodeproj -scheme Perry -configuration Debug \
  -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64'
scripts/test-on-mini.sh                             # every test suite, on the Mac mini
scripts/test-on-mini.sh --quick                     # only what uncommitted changes touch
scripts/test-on-mini.sh --quick main                # only what changed since main
scripts/test-on-mini.sh verification/agent-run-controls/check.sh   # one command on the mini
```

Tests run on the Mac mini, never on this MacBook. `scripts/test-on-mini.sh` syncs the
working tree to `mac-mini:Honey/perry-test` (not `~/Honey/perry`, which holds files this
Mac lacks), runs `scripts/test-all.sh` there (model check, every package's
`swift test`, PerryTests), and copies logs to `build/evidence/mini-tests/`. Builds stay local.

Checks, packages and PerryTests run at the same time. PerryTests classes run in 4 parallel
processes (`PERRY_TEST_WORKERS`), each with its own preferences domain
(`AppTests/TestIsolation.swift`), so keep any other shared state (files, pasteboards, ports)
unique to the test. `--quick` maps changed files to packages and test classes;
any other change under `App/` runs all of PerryTests.

As of 2026-10-11 the machine has Xcode 27.0 and `build/` (including
`build/tools/xcodegen`) was gone; `/opt/homebrew/bin/xcodegen` works, or re-fetch
with `scripts/fetch-xcodegen.sh --fetch`.

Debug builds sign with the identity in the gitignored `Config/DebugSigning.local.xcconfig`
(included by `Config/Debug.xcconfig`). With a team identity, the designated requirement stays
the same across rebuilds, so Accessibility and Screen Recording grants survive. Without the
file, builds stay ad-hoc and every rebuild loses the grants.

## Rules

- `Perry.xcodeproj` is generated, so never hand-edit it. Add files under `App/`
  or `Packages/` and regenerate with xcodegen.
- Reuse `build/debug-p1` DerivedData; no clean builds.
- The XCUITest runner hangs in `_dyld_start` on macOS 27 / Xcode 26.6
  (testmanagerd never ready). Do not gate on the PerryUI scheme; drive the real
  app with `scripts/lab/` instead.
- Never commit `.devin/`, `.audit/`, or `build/`. No `git push`.
- No new third-party dependencies without approval.

## Adding a test

No test is the default. Before you write one, finish this sentence:

> Without this test, <a specific mistake someone would plausibly make> ships, the user loses <data, privacy, money,
> control of their Mac, or a working feature>, and no existing test catches it.

If you have to stretch to finish it, don't write the test. If you can finish it:

- Put the sentence in your report or commit message. A change that adds tests without it gets the tests deleted in review.
- Extend an existing test before adding a function, and an existing file before adding a file.
- Break the code on purpose and watch the test fail. A test that never failed proves nothing.
- One test per mistake. Inputs that take the same path belong in one table, not in a function each.

Never test private steps, call order, log names, copy, sizes, defaults, enum cases, Swift or Apple frameworks, or a mock
that returns what the test told it to. Benches and probes are scripts you delete when the question is answered.

When you change or remove code, delete the tests that only described the old way. When you meet a test that fails the
sentence above, delete it in the same change.

## Rules and their enforcement

| Rule | Enforced by |
|---|---|
| Tests run on the Mac mini | `.claude/hooks/tests-on-mini.sh` blocks local test commands; `scripts/test-all.sh` refuses to run off the mini |
| A test takes at most 1.5 s | `scripts/test-all.sh` reruns slow tests alone before `scripts/test-budget.py` fails the budget. If a suite already failed, timings stay unconfirmed until the next passing run. Exceptions and reasons are in `scripts/test-slow-allowed.txt`. |
| Preferences go through `App/PerryPreferences.swift` | `scripts/ci.sh` preferences guard |
| Notch and settings views use `PerryTheme` sizes and colors | `scripts/ci.sh` type and palette guard |
| Pause and Stop reach the agent loop with no lost or late signal, and Stop is never reported as completed | `verification/agent-run-controls/check.sh` in `scripts/ci.sh`; the `verify-agent-run-controls` skill says how to update the model |

## Lab (scripts/lab/)

- `perry-drive.sh {launch|quit}`: launch sets
  `PERRY_PERFORMANCE_EVENT_LOG` to `build/evidence/lab/perf-<ts>.jsonl`, which
  makes `PerfMark.mark(...)` append `{name, captured_at}` rows to
  `<log>.markers.jsonl`.
- `latency-report.py <markers.jsonl> [--pair a:b] [--json]` prints n/p50/p95/max ms.
- `idle-probe.sh [--seconds 60]` enforces budgets: avg CPU <= 0.5%, max RSS <= 180 MB.
- `record.sh <name> [seconds]` screen-records to `build/evidence/recordings/`.
- `control-drill.py {pause-early,stop-mid}` presses Pause or Stop on a real task and checks what Perry did.
