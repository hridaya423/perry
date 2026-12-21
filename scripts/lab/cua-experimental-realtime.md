# Experimental cua-driver (`experimental-realtime`)

The bundled stable driver (`scripts/cua-driver.lock`: release `cua-driver-rs-v0.82.1`, revision `9daf84643781286443a1fcb949c0e76abfa9bd75`, Cua team `YCK386LBJ7`) stays the default. This opt-in build compiles trycua/cua `ee4129a045dc7adcfa74ccd992173576047c0bfb` (also cua-driver 0.82.1, a later commit than the release) with `--features experimental-realtime`. It is a development artifact: never bundled, never fetched by the app, never trusted by the stable path.

```sh
scripts/lab/cua-experimental-realtime.sh all            # fetch, build, sign, digest
scripts/lab/cua-experimental-realtime.sh validate-mini  # static checks and --version on the mini
```

Everything lands in `build/cua-experimental/` (`src`, `target`, `cargo-home`, `out`, `build.log`). Binary: `out/cua-driver`; digests: `out/manifest.env`.

## Builders

Default is `~/.cargo/bin/blaze build`, as the repo requires. It cannot build this driver today: with all build scripts through the sandbox, blaze 0.20261030.1 stops at codegen (observed 2026-12-21):

```
error: `cua-driver` reaches functions blaze could not compile, so it is not built:
  <cua_driver_core::batch_tools::RunStepsTool as Tool>::invoke: frontend: layout of Coroutine(...): Unknown
  cua_driver::serve::run_serve_cmd, cua_driver::live::run, cua_driver::private_worker::run, SdkAdapter::invoke_tool, ...
  zune_jpeg::color_convert::neon64::ycbcr_to_rgb_baseline_no_clamp: unsupported: LLVM intrinsic `aarch64.neon.sqshrun.v4i16`
```

These are limits of blaze's own compiler (async coroutine layout, one NEON intrinsic) on the driver's main paths, not build configuration. The user approved Cargo for this pinned experimental build only:

```sh
PERRY_CUA_BUILDER=cargo scripts/lab/cua-experimental-realtime.sh all
```

The cargo path uses the checkout's own toolchain (`RUSTUP_TOOLCHAIN=1.97.1`, which must already be installed; the script installs nothing), `--release --locked`, `--jobs ${PERRY_CUA_JOBS:-4}`, and `target/cargo`. Blaze compiles with its own toolchain (`blaze toolchain --path`) and ignores `rust-toolchain.toml`. `out/builder.env`, copied into `manifest.env`, records which builder and toolchain produced the binary.

## Lab patch (`PERRY_CUA_PATCH=1`)

`cua-driver live` with push fails on the mini with `cua-driver live: cannot configure cursor overlay`. At the pin, `direct_driver` (`crates/cua-driver/src/main.rs`) disables the cursor overlay on macOS, because a stdio process has no AppKit main-thread host. The overlay tools then refuse with `facility_unavailable` / `macos_cursor_overlay`. `live/transport.rs` still calls `set_agent_cursor_enabled` and `set_agent_cursor_motion` when push toggles, and treats that refusal as fatal.

[`cua-experimental-realtime.patch`](cua-experimental-realtime.patch) skips a cursor call only when every one of these holds: macOS, the direct runtime (`driver.transport` is `None`, which is the `direct_driver` path with the overlay off), the result is an error with `error_code` `facility_unavailable`, and the structured refusal names facility `macos_cursor_overlay`. Push state still changes. Authorization, policy, target and every other error still fail as before; nothing is granted or widened.

```sh
PERRY_CUA_BUILDER=cargo PERRY_CUA_PATCH=1 scripts/lab/cua-experimental-realtime.sh all
```

The build first requires a clean checkout, applies the patch after `git apply --check`, and an exit trap reverses it (and the blaze sandbox section) on success, failure or interrupt. A successful build also fails if the checkout is not clean afterwards. `PERRY_CUA_PATCH` accepts only `0` or `1`. `manifest.env` records `patch_sha256`, or `none` for an unpatched build. Off by default.

## Route and primer timing (`PERRY_CUA_TIMING=1`)

[`cua-experimental-timing.patch`](cua-experimental-timing.patch) adds opt-in marks to the macOS pixel click path: a new `platform-macos/src/timing.rs` plus calls in `tools/click.rs`, `tools/pixel_route.rs` and `input/mouse.rs`. It is independent of the lab patch above and applies to the same pin. At runtime it does nothing unless `CUA_DRIVER_ROUTE_TIMING_LOG` names a file; then every mark appends one JSON line. Delivery, ordering and pacing are unchanged.

```sh
PERRY_CUA_MIN_FREE_GB=3 PERRY_CUA_BUILDER=cargo PERRY_CUA_PATCH=1 PERRY_CUA_TIMING=1 \
  scripts/lab/cua-experimental-realtime.sh build   # after a first full `all`
PERRY_CUA_TIMING=1 scripts/lab/cua-experimental-realtime.sh sign
PERRY_CUA_TIMING=1 scripts/lab/cua-experimental-realtime.sh digest
```

`PERRY_CUA_TIMING=1` writes to `build/cua-experimental/out-timing/` (binary, `builder.env`, `manifest.env` with `timing_patch_sha256`), so the `out/` build used by the comparison above is never replaced. `check` requires the timing marker in an `out-timing` binary and rejects it in `out`. `PERRY_CUA_MIN_FREE_GB` (default 6, minimum 3) only lowers the pre-build free-space guard for an incremental rebuild on a tight disk; the 2 GB mid-build floor and the 8 GB target cap stay. To run, start the driver with `CUA_DRIVER_ROUTE_TIMING_LOG=<path>`; point the Perry test host at `out-timing/cua-driver` by digest in place of `out/cua-driver`.

Each line carries `seq`, `click` (id of the pixel click in flight; concurrent clicks are not told apart), `stage`, `mono_ns` (since the first mark), `wall_ns` (Unix epoch), `thread`, and the stage's fields.

| Stage | Meaning |
| --- | --- |
| `click.pixel.begin` | pixel branch entered (`pid`, `window_id`, `button`, `foreground`) |
| `click.pixel.frame_and_gate` / `guard_pixel` | frame resolve, background gate, fast-path guard done |
| `click.pixel.cursor_glide.begin` / `.end` | overlay cursor glide the click awaits |
| `click.pixel.ax_hit_test` | AX hit-test backend outcome: `acted`, `missed`, `web_popup_item`, `error` |
| `route.resolved` | route (`BackgroundPid`, `BackgroundJavaAwt`, `ForegroundHid`, ...), toolkit, `toolkit_probe_ns` |
| `click.pixel.route` | route plus activation policy |
| `prepare.focus_without_raise` | `activate_ns`, fixed 50 ms settle, `total_ns` |
| `click.pixel.prologue_done` | focus guards and prologue finished |
| `plan.begin` | `kind` (`chromium_primer` or `native_no_primer`), `planned_delay_total_ms`, `planned_delay_before_target_down_ms`, `post_route` |
| `plan.step` | per event: `label`, `phase`, `prep_ns`, `post_ns`, `planned_delay_ms`, `slept_ns` |
| `plan.still_target` / `plan.end` | recheck before target down; `posted`, `total_ns` |
| `inner.primer`, `inner.down_posted`, `inner.up_posted` | public-API pid path (`mouseMoved` primer plus settle) |
| `hid.warp_settle`, `hid.primer`, `hid.down_posted`, `hid.up_posted` | foreground HID path |
| `click.pixel.dispatch.begin` / `.end` | whole dispatch block; `ok` |
| `click.pixel.restore_done` | user focus restore finished (50 ms sleep plus up to 300 ms frontmost wait) |
| `click.pixel.observation_done` | window observation finished, result about to return |

Not covered: right and middle clicks beyond `route.resolved`, drags beyond `prepare.focus_without_raise`, the AppKit-activated route, and the AX element-token path. Marks are driver-side timestamps; they do not show when the target app handled the event.

### Route timing from the Perry test host

Perry's `embeddedEnvironment` forwards a fixed key list, so `CUA_DRIVER_ROUTE_TIMING_LOG` never reaches the driver it launches, and a driver started over ssh has no Screen Recording grant. The test host does. `MovingTargetBenchTests.testMovingTargetRouteTiming` runs the experimental push launch with `out-timing/cua-driver`, named by `PERRY_MT_ROUTE_TIMING_SHA256`, through `CuaLiveProcessChannel.launchRouteTimed`. That function exists only in Debug builds and adds the one variable `CUA_DRIVER_ROUTE_TIMING_LOG`, pointing at `run-NN.route-timing.jsonl` in the fixture evidence directory. The signed launch path and the ordinary experimental comparison (`out/`) are unchanged.

[`cua-experimental-route-timing.sh`](cua-experimental-route-timing.sh) runs it on the mini and then [`cua-experimental-route-timing-report.py`](cua-experimental-route-timing-report.py) joins the marks with the fixture and harness logs using each run's `clock_offset_ns`. The exact commands are in `build/route-command.md`.

## Guards

- Pinned revision; `Cargo.lock` honoured with `--locked` by either builder.
- Sparse checkout of `libs/cua-driver`, `libs/cua`, `libs/images` (path dependencies and vendored JSON). `fetch` and `build` refuse a `src` with any edit, tracked or untracked, and never discard one: the exit trap undoes only the sandbox section and patch that run applied. The script deletes nothing outside its own `out` artifacts.
- Blaze only: it sandboxes build scripts, and `apple-cf`, `apple-metal`, `screencapturekit`, `platform-macos` and `cua-driver` run Swift builds or emit link paths and rpaths into the Xcode toolchain, which the sandbox rejects. The script appends `[workspace.metadata.blaze.sandbox] unsandboxed-build-scripts` with all five to the checkout's own `Cargo.toml` (build directory only). An exit trap undoes it after the build, on success, failure or interrupt.
- Needs 6 GB free; the build stops if `target` passes 8 GB or free space drops under 2 GB. Each run deletes the previous `out/cua-driver*` and `manifest.env` first, so a failed build never leaves a stale binary behind.
- Signing is ad hoc with identifier `cua-driver` unless `PERRY_CUA_SIGN_IDENTITY` names an identity. Perry's trust check (`App/CuaDriverConfiguration.swift`) accepts only the upstream Cua team, or a driver with the same Developer ID team as the host.
- `validate-mini` makes a fresh `mktemp` directory under `~/Honey` on the mini, copies the binary, checks digest, signature, feature markers and `--version`, then removes only that file and directory. It starts no MCP session and needs no GUI or permissions. Host override: `PERRY_CUA_MINI_HOST`.

## Feature check

A default build contains `ai.cua/push requires the experimental-realtime feature`; this build contains `ai.cua/stream removed; send a complete action batch` instead. `check` asserts both. The push path itself (`resources/subscribe` with `_meta: {"ai.cua/push": true}`) needs a watched window and a GUI session, so it is not exercised here.

## Compare the signed release and experimental push

The Perry test host needs Accessibility and Screen Recording on the mini. Its test-only launcher checks the driver digest and signature, then limits the experimental session to the moving-target process and its exact window. It records notification counts and checks that every click went through the live session. The ordinary app keeps its bundled driver and production signing requirements.

After the patched build and `validate-mini`, run from the repo root.

```sh
out=build/cua-experimental/out
digest=$(awk -F= '$1 == "signed_sha256" {print $2}' "$out/manifest.env")
test -n "$digest" || exit 1
ssh mac-mini "mkdir -p Honey/perry-test/$out"
rsync -az "$out/cua-driver" "mac-mini:Honey/perry-test/$out/"
xcodegen generate --spec project.yml
scripts/test-on-mini.sh env TEST_RUNNER_PERRY_MT_EXPERIMENTAL_SHA256="$digest" \
  scripts/lab/moving-target-bench.sh --label compare --runs 3 --seconds 20
```

The command writes `report.json` for the signed release and `report-experimental.json` for the patched build. Check `data-experimental/meta.json` for the subscription, frame counts and any failed calls. The detector uses the screenshot returned by the tool in both conditions. Pushed preview frames are display-only and never authorize input.

The optional standalone `cua-push-probe.py` measures preview delivery. A shell without Screen Recording can test subscription refusal but cannot measure frames. Use the Perry benchmark above for click latency.

## Cold observation benchmark

Run from the Perry root. Build the control first if `build/cua-experimental/out` is missing.

```sh
PERRY_CUA_BUILDER=cargo PERRY_CUA_PATCH=1 scripts/lab/cua-experimental-realtime.sh all
PERRY_CUA_BUILDER=cargo PERRY_CUA_COLD=1 scripts/lab/cua-experimental-realtime.sh all
scripts/lab/cua-cold-bench.sh 20
```

The second build applies `cua-experimental-cold.patch` temporarily and writes to `out-cold`. The benchmark checks signatures and hashes before it runs. Each trial starts a new process against an open TextEdit or Finder window on the mini and measures the first and second observations. App launch, model inference and input are outside the timer.

To compare two generations, copy the old `out-cold` directory before rebuilding and set `PERRY_CUA_BASELINE` to the copy's absolute path. The benchmark forces sampled capture on both generations for that comparison. Sampled capture skips stream startup and can delay repaint detection. The candidate also runs with normal stream negotiation. Set `PERRY_CUA_PROFILE=1` for a separate diagnostic run. It writes session timings to `build/evidence/cua-cold/last-trace.jsonl` and adds file I/O to the measured path.

### Profile the first frame

For a direct comparison with the preceding build, save its `out-cold` directory before rebuilding. This workspace has a copy in `build/evidence/cua-frame/base`. Run from the repository root.

```sh
mkdir -p build/evidence/cua-frame
PERRY_CUA_BASELINE="$PWD/build/evidence/cua-frame/base" PERRY_CUA_PROFILE=1 PERRY_CUA_BACKING=1 \
  scripts/lab/cua-cold-bench.sh 10 >build/evidence/cua-frame/profile.log 2>&1
python3 scripts/lab/cua-frame-report.py build/evidence/cua-frame/profile.log build/evidence/cua-cold/last-frames.log
python3 scripts/lab/cua-frame-report.py build/evidence/cua-frame/profile.log build/evidence/cua-cold/last-backing.log --driver backing
```

The backing variant tries Cua's private SkyLight window capture API on a visible layer-zero window after checking the owner, consent and screen recording grant. It falls back to the normal route. Check the backing-frame count before attributing any change to SkyLight. The fixture compares dimensions and downsampled luminance with the signed driver's image. These checks detect large visual errors but cannot prove freshness or exact pixel parity.

The driver trace starts inside a live turn. Discovery and preparation precede the fork. Image capture and AX overlap, so use the combined interval instead of adding both. The full cold time in COLDPAIR includes the process launch and handshake. Rerun without PERRY_CUA_PROFILE for timing without trace writes.
