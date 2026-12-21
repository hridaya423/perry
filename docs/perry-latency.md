# Measuring Perry’s click latency

Across two sets of three 20-second runs on a Mac mini, Perry’s signed Cua driver hit 321 of 321 warm targets. The pooled median was **339 ms**, the 95th percentile was **384 ms**, and the slowest hit took **1,102 ms**. The engine still misses its targets of 50 ms median and 100 ms p95.

The fixture draws a magenta square at a seeded random position, records presentation using a display link, and moves it after each accepted click. A local detector finds the square in Perry’s returned screenshot. It has no access to the seed or the fixture log. Perry sends the click through its normal tool host. The fixture records acceptance on the same clock as presentation. Timing uncertainty is about one refresh, or 17 ms on this display.

## What changed

These runs used a Debug build on macOS 27.0.1 with the attended overlay enabled and the next decision based on the screenshot returned by each click. Each run starts a fresh fixture. The first hit is counted separately.

| Build | Warm hits | Median | p95 | First hit |
|---|---:|---:|---:|---:|
| Original working tree | 5 | 1,146 ms | 1,154 ms | 3,417 ms |
| Swift timing changes, original driver | 12 | 571 ms | 604 ms | 2,588 ms |
| Cua 0.82.1 live, Vercel removed | 151 | 359 ms | 390 ms | 668, 509, 558 ms |

The first two rows each cover one 10-second run. All three builds saw the same first six coordinates for seed 1. Restricting the comparison to those five warm targets gives medians of 1,146, 571 and 364 ms. The longer Cua run had per-run medians of 353, 362 and 360 ms. No run recorded a miss or duplicate.

This is an engineering check. The small original sample makes its p95 especially uncertain. The runs were sequential and several code paths changed together. They cannot tell us how much the removal of Vercel alone contributed. The detector excludes model inference, speech, network latency and planning. Skydive was unavailable for a head-to-head run.

## Does pushing frames help?

In a second set of three trials, we ran the signed driver first and then the [patched experimental driver](../scripts/lab/cua-experimental-realtime.md) with the same three seeds. The detector still used the view returned with each tool result. The benchmark counted pushed frames and checked their window, sequence and display-only flag.

| Driver | Warm hits | Median | p95 | First hit |
|---|---:|---:|---:|---:|
| Signed 0.82.1 | 170 | 307.8 ms | 362.2 ms | 618, 540, 561 ms |
| Experimental push | 168 | 307.5 ms | 350.8 ms | 1,213, 806, 1,698 ms |

The experimental run **failed its strict validity check**. All three subscriptions succeeded and delivered 176 frames in total. One first click was refused because the pixels changed. The harness observed again and hit the target. The warm timings exclude the delay that this refusal added to the first click. No action was duplicated. Keep the signed driver as the default. The observed median difference of 0.3 ms falls below display timing precision and is smaller than the variation between the two sets of signed runs.

## Where the time went

In the first three Cua trials, the median interval from presentation to the next tool call was 111 ms. The detector itself took 7 ms. A further 250 ms elapsed from the call to acceptance. The tool returned 128 ms after acceptance, which overlaps the next target’s visible time. Adding all three intervals would count some time twice. The driver’s event timestamp did not share the fixture clock, so the report omits that interval.

## Repeat the measurement

Run from the repo root with a signed Perry debug build and the Mac mini’s existing Accessibility and Screen Recording grants.

```sh
xcodegen generate --spec project.yml
scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh \
  --label cua-live --runs 3 --seconds 20 --seed 1 --configs attended-overlay --loop chain
```

The script prints the mini’s output path. Keep the raw fixture and harness logs under `data/` with `report.json`. To compare builds, use the same duration, seeds, display and power settings on both. Pass `--baseline-json <previous-report>` on the second run. Add `--gate` for a failing exit code when accuracy falls below 99.5% or either latency budget is exceeded. For a longer study use the default ten 60-second trials per build, alternate build order, and report each trial separately.

## Selected-window reactions, 21 December 2026

The signed Cua driver remains the default. The experimental macOS worker holds the foreground lease and streams one window through ScreenCaptureKit. A local matcher checks the latest frame. Before posting a gesture, Perry checks consent, age, window identity, geometry and coverage. Stop revokes further input. A down already sent still gets its up. An unknown outcome blocks another click. Window-local event delivery depends on private macOS symbols, so the worker refuses it if those symbols are absent.

In an instrumented Cua run all 58 clicks used BackgroundPid with the Chromium primer. The median driver preparation took 55.2 ms and the plan took 123.5 ms to reach target mouse-down. These are observations on that fixture. The experimental Cua preview is display-only. Perry's local reaction loop uses its own selected-window frames and sends window-directed input without a Cua round trip.

### What the mini measured

In ten 60-second trials with four similar-color decoys, the worker accepted 17,719 targets with one timeout, zero wrong clicks and zero duplicates. It averaged 1,771.5 correct hits per minute. The 60 Hz display gives about 16.7 ms of timing uncertainty. Measured median and p95 were 17.3 and 33.2 ms. Adding a refresh to each observation gave 34.0 and 49.8 ms. **The p95 met the 50 ms goal. The median missed the stricter 30 ms goal.** The fixture's separate draw-to-accept p95 was 33.3 ms. The last trial saw the final target but dispatched no click for it. The trace records four stale refusals in that trial without identifying the cause of that timeout.

This test measures a preselected local rule finding a new square and the app accepting mouse-down. A separate seven-test AppKit suite checks button effects, release, ambiguity, consent, geometry changes and Stop. This gives no Skydive or HeyClicky comparison, arbitrary screen reasoning time, audio latency or model speed. The zero-delay move primer is specific to the benchmark. The default policy still waits 12 ms.

### Reproduce

Use the same mini and display for both paths. The matched control and worker use a 540 × 600 point field and the same seed schedule. A strip identifies frames for diagnostics only. The long trial uses random seeds. Its strict gate returns nonzero on any failed threshold.

```sh
xcodegen generate --spec project.yml
scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh --matched-control --label finalSigned --seed 27 --runs 3 --seconds 20
scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh --reaction --primer-ms 0 --gaps 8 --label finalWorker --seed 27 --runs 3 --seconds 20
scripts/test-on-mini.sh scripts/lab/moving-target-bench.sh --reaction --label workerFinal --runs 10 --seconds 60 --gaps 8 --primer-ms 0 --gate --decoys 4 --decoy-set hard
```

Local evidence lives under `build/evidence/reaction/`. Keep `workerFinal` separate from `workerGate`, where four trials stopped on delayed redraws and display timestamps could predate the draw. The updated fixture moves logging off the main thread and discards obsolete display ticks. The strict scorer also rejects timestamps before drawing.

### Prepared decisions

Set `PERRY_PREPARED_SHADOW=1` for an opt-in run. A search-field operation can prepare an exact-match rule before the result arrives. The next observation evaluates that rule. Perry compares the candidate against the ordinary click and emits a `prepared.shadow` counter record via PerfMark at run end. No prepared candidate can dispatch input. Coverage against real workflows remains unmeasured. The rule for an enabled button refuses observations that lack enabled state.

The final matched runs recorded 162/162 warm hits with the signed driver and 1,786/1,786 with the worker. Warm median fell from 323.2 to 17.4 ms and p95 from 381.3 to 17.5 ms. This 18.6× median improvement applies to the local target task. These short trials shared seeds and screen geometry but ran sequentially, with the signed driver first.
