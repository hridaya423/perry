#!/usr/bin/env python3
"""Lab-only validation of the experimental Cua driver's realtime push (`ai.cua/push`).

Run it on the Mac mini, never on the MacBook:

  scripts/test-on-mini.sh scripts/lab/cua-push-probe.py \\
      --driver build/cua-experimental/out/cua-driver --driver-sha256 <signed_sha256 from out/manifest.env> \\
      [--stable <bundled cua-driver> --stable-sha256 <CUA_DRIVER_BINARY_SHA256>] [--rounds 5]

What one round does (stdlib only, no new dependencies):
  1. Spawns a fresh PerryMovingTarget fixture (scripts/lab/moving-target-fixture) that this process owns.
  2. Writes a bounded capability manifest that lists only this fixture's pid and window and the five
     observation tools the live path calls. No input tool is allowed and no input is ever sent.
  3. Starts `<driver> mcp --pid <fixture pid>` in bounded permission mode with that manifest.
  4. Subscribes to cua://live/preview (with `_meta: {"ai.cua/push": true}` in push mode), opens the watch
     with `computer({})`, and waits for the frames to go quiet.
  5. Raises the fixture's SIGUSR1. The first target is drawn; the fixture logs `shown.drawn_ns` and
     `presented.presented_ns` on CLOCK_UPTIME_RAW, the clock this script reads for every receive time.
  6. Measures from that draw to the first pushed `notifications/cua/frame` that shows the target.
  7. Stops the driver and the fixture, always, including on timeout, error and signal.

Modes: `push` (experimental binary) and `notify-read` (subscribe without push, then `resources/read` on each
`notifications/resources/updated`: the path the stable driver offers). A stable binary asked for `push` must
refuse it, and one round records the refusal.

Privacy and trust: frames are analysed in memory and dropped. The report keeps only counts, sizes, a short
hash, dimensions, a magenta-pixel count and timings. Nothing here requests, grants or alters a macOS
permission (TCC) or any app trust. If macOS withholds Screen Recording or Accessibility from this process
chain, the round reports the failure and stops; fix grants yourself, outside this script.
"""

from __future__ import annotations

import argparse
import atexit
import base64
import binascii
import ctypes
import hashlib
import json
import os
import platform
import queue
import re
import signal
import stat
import struct
import subprocess
import sys
import threading
import time
import zlib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
MINI_HOST = "Hridyas-mini"
URI = "cua://live/preview"
FIXTURE_NAME = "PerryMovingTarget"
OBSERVATION_TOOLS = ["get_screen_size", "get_window_state", "list_windows",
                     "set_agent_cursor_enabled", "set_agent_cursor_motion"]
FRAME_KEYS = {"window", "sequence", "display_only", "image"}
MAX_B64 = 3 * 1024 * 1024
MAX_LINE = 6 * 1024 * 1024
MAX_QUEUED = 192 * 1024 * 1024
MAX_STDERR = 64 * 1024
MAX_DIMENSION = 4096
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
PERMISSION_HINT = re.compile(r"permission|screen recording|accessibility|not authorized|tcc|denied", re.I)

_libc = ctypes.CDLL(None)
_libc.clock_gettime_nsec_np.restype = ctypes.c_uint64
_libc.clock_gettime_nsec_np.argtypes = [ctypes.c_int]


def now_ns() -> int:
    return _libc.clock_gettime_nsec_np(8)  # CLOCK_UPTIME_RAW, the fixture's clock


def ms(delta_ns: int) -> float:
    return round(delta_ns / 1e6, 3)


class ProbeError(Exception):
    def __init__(self, status: str, detail: str = ""):
        super().__init__(f"{status}: {detail}")
        self.status = status
        self.detail = re.sub(r"[\x00-\x1f\x7f]+", " ", str(detail))[:240]


LIVE: list[subprocess.Popen] = []


def reap_all() -> None:
    for proc in list(LIVE):
        stop_process(proc)


def stop_process(proc: subprocess.Popen, grace: float = 2.0) -> int | None:
    if proc.poll() is None:
        try:
            if proc.stdin:
                proc.stdin.close()
        except OSError:
            pass
        for sig, wait in ((signal.SIGTERM, grace), (signal.SIGKILL, grace)):
            if proc.poll() is not None:
                break
            try:
                os.killpg(proc.pid, sig)  # each child leads its own session, so this group is only its own
            except (ProcessLookupError, PermissionError):
                try:
                    proc.send_signal(sig)
                except OSError:
                    pass
            try:
                proc.wait(timeout=wait)
            except subprocess.TimeoutExpired:
                pass
    if proc in LIVE:
        LIVE.remove(proc)
    return proc.poll()


def spawn(argv, **kwargs) -> subprocess.Popen:
    proc = subprocess.Popen(argv, start_new_session=True, **kwargs)
    LIVE.append(proc)
    return proc


def percentile(values: list[float], q: float) -> float:
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    rank = (len(ordered) - 1) * q
    low = int(rank)
    high = min(low + 1, len(ordered) - 1)
    return round(ordered[low] + (ordered[high] - ordered[low]) * (rank - low), 3)


def summary(values: list[float]) -> dict:
    if not values:
        return {"n": 0}
    return {"n": len(values), "min": round(min(values), 3), "p50": percentile(values, 0.5),
            "p95": percentile(values, 0.95), "max": round(max(values), 3)}


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def run_quiet(argv, timeout=15) -> tuple[int, str]:
    result = subprocess.run(argv, capture_output=True, text=True, timeout=timeout, stdin=subprocess.DEVNULL)
    return result.returncode, (result.stdout + result.stderr).strip()


class Binary:
    """A driver the caller named by path and expected SHA-256. Verified before every use."""

    def __init__(self, label: str, path: str, expected: str):
        if not re.fullmatch(r"[0-9a-fA-F]{64}", expected):
            raise SystemExit(f"cua-push-probe: --{label}-sha256 must be 64 hex characters")
        self.label, self.expected = label, expected.lower()
        raw = Path(path)
        if not raw.is_absolute():
            raw = Path.cwd() / raw
        self.path = raw
        self.info: dict = {}

    def verify(self) -> None:
        status = os.lstat(self.path)
        if stat.S_ISLNK(status.st_mode) or not stat.S_ISREG(status.st_mode):
            raise SystemExit(f"cua-push-probe: {self.path} must be a regular file, not a link")
        if status.st_uid != os.getuid() or status.st_mode & 0o022 or not os.access(self.path, os.X_OK):
            raise SystemExit(f"cua-push-probe: {self.path} must be executable, owned by you and not group or world writable")
        if self.path.resolve(strict=True) != self.path:
            raise SystemExit(f"cua-push-probe: {self.path} has a symlinked path component")
        actual = sha256_file(self.path)
        if actual != self.expected:
            raise SystemExit(f"cua-push-probe: {self.label} digest mismatch: expected {self.expected}, found {actual}")

    def describe(self) -> dict:
        self.verify()
        code, _ = run_quiet(["codesign", "--verify", "--strict", str(self.path)])
        _, signing = run_quiet(["codesign", "-dv", str(self.path)])
        fields = dict(line.split("=", 1) for line in signing.splitlines() if "=" in line)
        try:
            version = run_quiet([str(self.path), "--version"], timeout=10)[1].splitlines()[:1]
        except (subprocess.TimeoutExpired, OSError) as error:
            version = [f"unavailable: {error}"]
        self.info = {"label": self.label, "path": str(self.path), "sha256": self.expected, "codesign_valid": code == 0,
                     "identifier": fields.get("Identifier"), "team": fields.get("TeamIdentifier"),
                     "version": version[0] if version else ""}
        return self.info


def png_magenta(data: bytes, low=(180, 90, 180), budget=2_500_000):
    """(width, height, magenta pixel count), or None when this PNG is not 8-bit RGB/RGBA. Memory only."""
    if data[:8] != PNG_MAGIC:
        return None
    pos, header, chunks = 8, None, []
    while pos + 8 <= len(data):
        size = int.from_bytes(data[pos:pos + 4], "big")
        kind, body = data[pos + 4:pos + 8], data[pos + 8:pos + 8 + size]
        pos += 12 + size
        if kind == b"IHDR" and size == 13:
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            chunks.append(body)
        elif kind == b"IEND":
            break
    if not header:
        return None
    width, height, depth, color, _, _, interlace = header
    if depth != 8 or color not in (2, 6) or interlace or width * height > budget:
        return None
    step = 3 if color == 2 else 4
    stride = width * step
    want = (stride + 1) * height
    inflater = zlib.decompressobj()
    try:
        raw = inflater.decompress(b"".join(chunks), want + 1)
    except zlib.error:
        return None
    if len(raw) != want or inflater.unconsumed_tail:
        return None
    previous, count = bytearray(stride), 0
    for y in range(height):
        base = y * (stride + 1)
        kind, row = raw[base], bytearray(raw[base + 1:base + 1 + stride])
        if kind == 1:
            for i in range(step, stride):
                row[i] = (row[i] + row[i - step]) & 255
        elif kind == 2:
            row = bytearray((a + b) & 255 for a, b in zip(row, previous))
        elif kind == 3:
            for i in range(stride):
                left = row[i - step] if i >= step else 0
                row[i] = (row[i] + ((left + previous[i]) >> 1)) & 255
        elif kind == 4:
            for i in range(stride):
                a = row[i - step] if i >= step else 0
                b, c = previous[i], (previous[i - step] if i >= step else 0)
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                row[i] = (row[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        elif kind != 0:
            return None
        count += sum(1 for r, g, b in zip(row[0::step], row[1::step], row[2::step])
                     if r >= low[0] and g <= low[1] and b >= low[2])
        previous = row
    return width, height, count


class Fixture:
    """One PerryMovingTarget process this probe spawned. It is the only process the driver may watch."""

    def __init__(self, executable: Path, directory: Path, seed: int, timeout: float):
        self.log_path = directory / "fixture.jsonl"
        self.proc = spawn([str(executable), str(self.log_path), str(seed)],
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.offset, self.rows, self.ready = 0, [], None
        try:
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline and not self.ready:
                self.poll()
                if self.proc.poll() is not None:
                    raise ProbeError("fixture-exited", f"exit {self.proc.returncode} before ready")
                time.sleep(0.01)
            if not self.ready:
                raise ProbeError("fixture-not-ready", "no ready row; is a GUI session available to this process?")
            if self.ready.get("pid") != self.proc.pid or not isinstance(self.ready.get("window"), int):
                raise ProbeError("fixture-identity", "ready row does not match the process this probe spawned")
        except BaseException:
            stop_process(self.proc)
            raise
        self.pid, self.window = self.proc.pid, self.ready["window"]

    def poll(self) -> None:
        try:
            with open(self.log_path, "rb") as handle:
                handle.seek(self.offset)
                chunk = handle.read()
        except FileNotFoundError:
            return
        complete = chunk[:chunk.rfind(b"\n") + 1]
        self.offset += len(complete)
        for line in complete.splitlines():
            try:
                row = json.loads(line)
            except ValueError:
                continue
            self.rows.append(row)
            if row.get("e") == "ready" and not self.ready:
                self.ready = row

    def row(self, kind: str):
        return next((r for r in self.rows if r.get("e") == kind and r.get("id", 1) == 1), None)

    def raise_go(self) -> int:
        stamp = now_ns()
        self.proc.send_signal(signal.SIGUSR1)
        return stamp


class Session:
    """The driver's stdio. A reader thread stamps each line the moment it arrives."""

    def __init__(self, argv, env, directory: Path):
        self.proc = spawn(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, cwd=directory)
        self.inbox: queue.Queue = queue.Queue()
        self.stderr_path = directory / "driver.stderr"
        self.queued, self.lock, self.overflow = 0, threading.Lock(), False
        threading.Thread(target=self._read, daemon=True).start()
        threading.Thread(target=self._drain_stderr, daemon=True).start()

    def _read(self) -> None:
        while True:
            line = self.proc.stdout.readline(MAX_LINE + 1)
            stamp = now_ns()
            if not line:
                break
            with self.lock:
                self.queued += len(line)
                if len(line) > MAX_LINE or self.queued > MAX_QUEUED:
                    self.overflow = True
                    self.inbox.put((stamp, b""))
                    return
            self.inbox.put((stamp, line))

    def _drain_stderr(self) -> None:
        kept = 0
        with open(self.stderr_path, "wb") as sink:
            for chunk in iter(lambda: self.proc.stderr.read(4096), b""):
                if kept < MAX_STDERR:
                    sink.write(chunk[:MAX_STDERR - kept])
                    kept += len(chunk)

    def send(self, message: dict) -> None:
        try:
            self.proc.stdin.write(json.dumps(message, separators=(",", ":")).encode() + b"\n")
            self.proc.stdin.flush()
        except (BrokenPipeError, OSError, ValueError):
            raise ProbeError("driver-exited", "stdin closed")

    def stderr_tail(self) -> str:
        try:
            return self.stderr_path.read_text(errors="replace")[-400:]
        except OSError:
            return ""


class Round:
    def __init__(self, cfg, binary: Binary, mode: str, index: int, directory: Path):
        self.cfg, self.binary, self.mode, self.directory = cfg, binary, mode, directory
        self.record = {"binary": binary.label, "mode": mode, "round": index, "status": "error"}
        self.next_id, self.responses, self.pending_read = 0, {}, None
        self.baseline, self.signal_ns, self.delivered = None, None, None
        self.last_activity, self.last_sequence, self.decodes = 0, 0, 6
        self.frames, self.invalid, self.methods = [], [], {}
        self.notices, self.window, self.session, self.fixture = [], None, None, None

    def note_invalid(self, why: str) -> None:
        if len(self.invalid) < 20:
            self.invalid.append(why)

    def request(self, method: str, params: dict) -> int:
        self.next_id += 1
        self.session.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        return self.next_id

    def pump(self, deadline: float, until=lambda: False, fast=False) -> bool:
        while not until():
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return False
            try:
                stamp, line = self.session.inbox.get(timeout=min(remaining, 0.002 if fast else 0.05))
            except queue.Empty:
                if self.session.proc.poll() is not None and self.session.inbox.empty():
                    raise ProbeError("driver-exited", f"exit {self.session.proc.returncode}: {self.session.stderr_tail()}")
                if fast:
                    self.fixture.poll()
                continue
            if self.session.overflow:
                raise ProbeError("output-overflow", "driver output exceeded the probe's bounds")
            with self.session.lock:
                self.session.queued -= len(line)
            self.handle(stamp, line)
            if fast:
                self.fixture.poll()
        return True

    def call(self, method: str, params: dict, timeout: float) -> dict:
        wanted = self.request(method, params)
        if not self.pump(time.monotonic() + timeout, lambda: wanted in self.responses):
            raise ProbeError("timeout", f"no reply to {method} within {timeout:g}s")
        return self.responses.pop(wanted)

    def handle(self, stamp: int, line: bytes) -> None:
        try:
            message = json.loads(line)
            method = message.get("method")
        except (ValueError, AttributeError):
            self.note_invalid("unparseable line")
            return
        if method is None and "id" in message:
            if self.pending_read and message["id"] == self.pending_read["id"]:
                self.finish_read(stamp, message)
            else:
                self.responses[message["id"]] = message
            return
        self.methods[method] = self.methods.get(method, 0) + 1
        if method == "notifications/cua/frame":
            self.on_push(stamp, message.get("params"))
        elif method == "notifications/resources/updated":
            self.on_notice(stamp, message.get("params"))

    def validate(self, window, sequence, mime, b64, display_only, strict=True) -> tuple[dict, bytes | None]:
        problems = []
        if display_only is not True:
            problems.append("display_only is not true")
        if not isinstance(window, int) or window != self.window:
            problems.append("window is not the fixture's window")
        if not isinstance(sequence, int) or sequence < self.last_sequence + strict:
            problems.append("sequence went backwards" if not strict else "sequence did not increase")
        if mime not in ("image/png", "image/jpeg"):
            problems.append("unexpected mimeType")
        data = None
        if not isinstance(b64, str) or not 0 < len(b64) <= MAX_B64:
            problems.append("image size outside 1..3 MiB")
        else:
            try:
                data = base64.b64decode(b64, validate=True)
            except (binascii.Error, ValueError):
                problems.append("image data is not base64")
        if data is not None:
            magic = data[:8] == PNG_MAGIC if mime == "image/png" else data[:3] == b"\xff\xd8\xff"
            if not magic:
                problems.append("image bytes do not match mimeType")
        if isinstance(sequence, int):
            self.last_sequence = max(self.last_sequence, sequence)
        for problem in problems:
            self.note_invalid(problem)
        return {"valid": not problems, "mime": mime, "sequence": sequence,
                "bytes": len(data) if data else 0}, data

    def on_push(self, stamp: int, params) -> None:
        if not isinstance(params, dict) or set(params) != FRAME_KEYS or not isinstance(params["image"], dict) \
                or params["image"].get("type") != "image":
            self.note_invalid("push params have unexpected shape")
            return
        image = params["image"]
        self.take(stamp, "push", params["window"], params["sequence"], image.get("mimeType"),
                  image.get("data"), params["display_only"])

    def on_notice(self, stamp: int, params) -> None:
        self.last_activity = stamp
        if not isinstance(params, dict) or params.get("uri") != URI:
            self.note_invalid("resources/updated names another uri")
            return
        if self.mode == "notify-read" and not self.pending_read and not self.delivered:
            self.pending_read = {"id": self.request("resources/read", {"uri": URI}), "notice_ns": stamp}

    def finish_read(self, stamp: int, message: dict) -> None:
        pending, self.pending_read = self.pending_read, None
        self.last_activity = stamp
        content = ((message.get("result") or {}).get("contents") or [None])[0]
        if not isinstance(content, dict):
            return  # -32002 "No active preview" before the first frame
        meta = content.get("_meta") or {}
        if "view" in meta:
            self.note_invalid("preview read exposes a view")
        self.take(stamp, "read", meta.get("window"), meta.get("sequence"), content.get("mimeType"),
                  content.get("blob"), meta.get("display_only"), notice_ns=pending["notice_ns"])

    def take(self, stamp, source, window, sequence, mime, b64, display_only, notice_ns=None) -> None:
        self.last_activity = stamp
        meta, data = self.validate(window, sequence, mime, b64, display_only, strict=source == "push")
        entry = {"source": source, "valid": meta["valid"], "mime": mime, "sequence": sequence, "bytes": meta["bytes"]}
        if self.signal_ns is not None:
            entry["since_signal_ms"] = ms(stamp - self.signal_ns)
        if data is not None:
            digest = hashlib.sha256(data).hexdigest()
            entry["hash"] = digest[:12]
            if self.signal_ns is None or stamp < self.signal_ns:
                self.baseline = digest
            elif meta["valid"] and digest != self.baseline and not self.delivered:
                found, skipped = None, False
                if mime == "image/png":
                    skipped = self.decodes <= 0
                    if not skipped:
                        self.decodes -= 1
                        found = png_magenta(data)
                if found:
                    entry["pixels"] = f"{found[0]}x{found[1]}"
                    entry["magenta_px"] = found[2]
                matched = not skipped and (found[2] >= self.cfg.min_pixels if found else True)
                if matched:
                    self.delivered = {"recv_ns": stamp, "sequence": sequence, "source": source, "notice_ns": notice_ns,
                                      "basis": "magenta-pixels" if found else "hash-change-only"}
        if len(self.frames) < 200:
            self.frames.append(entry)
        del data

    def manifest(self, fixture: Fixture) -> Path:
        path = self.directory / "manifest.json"
        body = {"version": 1, "mode": "bounded", "expires_after": "10m", "idle_timeout": "5m",
                "resources": {"desktop": {"applications": [fixture.pid], "display": False,
                                          "windows": [{"pid": fixture.pid, "window_id": fixture.window}]}},
                "allow": {"tools": OBSERVATION_TOOLS}}
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w") as handle:
            json.dump(body, handle, indent=1, sort_keys=True)
        self.record["manifest_sha256"] = sha256_file(path)
        return path

    def environment(self, manifest: Path) -> dict:
        keep = {k: os.environ[k] for k in ("HOME", "USER", "LOGNAME", "TMPDIR", "LANG") if k in os.environ}
        return {**keep, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
                "CUA_DRIVER_PERMISSION_MODE": "bounded",
                "CUA_DRIVER_CAPABILITY_MANIFEST_FILE": str(manifest),
                "CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED": "1",
                "CUA_DRIVER_RS_UPDATE_CHECK": "0", "CUA_DRIVER_RS_TELEMETRY_ENABLED": "0",
                "CUA_TELEMETRY_ENABLED": "0", "DO_NOT_TRACK": "1",
                "CUA_DRIVER_TELEMETRY_HOME": str(self.cfg.out / "telemetry")}

    def run(self) -> dict:
        cfg, record = self.cfg, self.record
        try:
            self.binary.verify()
            self.fixture = fixture = Fixture(cfg.fixture_exe, self.directory, cfg.seed + record["round"], cfg.startup)
            self.window = fixture.window
            record["fixture"] = {"pid": fixture.pid, "window": fixture.window, "scale": fixture.ready.get("scale")}
            manifest = self.manifest(fixture)
            self.session = Session([str(self.binary.path), "mcp", "--pid", str(fixture.pid)],
                                   self.environment(manifest), self.directory)
            self.drive(fixture)
        except ProbeError as error:
            record["status"], record["detail"] = error.status, error.detail
        except subprocess.TimeoutExpired as error:
            record["status"], record["detail"] = "timeout", str(error)[:240]
        finally:
            self.teardown()
        text = f'{record.get("detail", "")} {self.session.stderr_tail() if self.session else ""}'
        if record["status"] not in ("ok", "refused") and PERMISSION_HINT.search(text):
            record["hint"] = "possible macOS permission block; this probe never requests or changes grants"
        return record

    def drive(self, fixture: Fixture) -> None:
        cfg, record = self.cfg, self.record
        init = self.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "cua-push-probe", "version": "1"}}, cfg.startup)
        if "error" in init:
            raise ProbeError("initialize-failed", json.dumps(init["error"]))
        self.session.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        meta = {"_meta": {"ai.cua/push": True}} if self.mode == "push" else {}
        subscribed = self.call("resources/subscribe", {"uri": URI, **meta}, cfg.startup)
        if "error" in subscribed:
            record["status"] = "refused"
            record["refusal"] = {"code": subscribed["error"].get("code"), "message": str(subscribed["error"].get("message"))[:160]}
            return
        if self.binary.label == "stable" and self.mode == "push":
            raise ProbeError("push-unexpectedly-accepted", "stable accepted ai.cua/push")
        watch = self.call("tools/call", {"name": "computer", "arguments": {}}, cfg.startup)
        result = watch.get("result") or {}
        if "error" in watch or result.get("isError"):
            first = next((c.get("text", "") for c in result.get("content", []) if c.get("type") == "text"),
                         json.dumps(watch.get("error", "")))
            raise ProbeError("observe-failed", first)
        record["watch_images_discarded"] = sum(1 for c in result.get("content", []) if c.get("type") == "image")
        self.settle()
        record["baseline_frame"] = self.baseline is not None
        fixture.poll()
        self.signal_ns = fixture.raise_go()
        deadline = time.monotonic() + cfg.timeout
        self.pump(deadline, lambda: self.delivered is not None, fast=True)
        end = time.monotonic() + cfg.linger
        self.pump(end, lambda: False, fast=True)
        fixture.poll()
        self.score(fixture)

    def settle(self) -> None:
        quiet, deadline = self.cfg.quiet * 1e6, time.monotonic() + 8
        self.last_activity = now_ns()
        self.pump(deadline, lambda: now_ns() - self.last_activity >= quiet)
        if self.mode == "notify-read" and self.baseline is None and not self.pending_read:
            self.pending_read = {"id": self.request("resources/read", {"uri": URI}), "notice_ns": None}
            self.pump(time.monotonic() + 3, lambda: self.pending_read is None)

    def score(self, fixture: Fixture) -> None:
        record, shown = self.record, fixture.row("shown")
        present = fixture.row("presented")
        valid = [f for f in self.frames if f["valid"]]
        record["frames"] = {"count": len(self.frames), "valid": len(valid), "invalid_reasons": self.invalid,
                            "methods": self.methods, "distinct": len({f.get("hash") for f in self.frames}),
                            "max_bytes": max((f["bytes"] for f in self.frames), default=0)}
        record["frame_log"] = self.frames
        if not shown:
            raise ProbeError("fixture-silent", "the fixture never logged the target being drawn")
        record["event"] = {"drawn_to_signal_ms": ms(shown["drawn_ns"] - self.signal_ns)}
        if not self.delivered:
            raise ProbeError("no-delivery", f"no frame showing the event within {self.cfg.timeout:g}s")
        got = self.delivered
        record["delivery"] = {"source": got["source"], "basis": got["basis"], "sequence": got["sequence"],
                              "draw_to_delivery_ms": ms(got["recv_ns"] - shown["drawn_ns"]),
                              "signal_to_delivery_ms": ms(got["recv_ns"] - self.signal_ns)}
        if present:
            record["delivery"]["present_to_delivery_ms"] = ms(got["recv_ns"] - present["presented_ns"])
        if got["notice_ns"]:
            record["delivery"]["draw_to_notice_ms"] = ms(got["notice_ns"] - shown["drawn_ns"])
        if self.invalid:
            raise ProbeError("invalid-frames", "; ".join(sorted(set(self.invalid))))
        if self.mode == "push" and got["source"] != "push":
            raise ProbeError("no-push-frame", "delivered by another path")
        record["status"] = "ok"

    def teardown(self) -> None:
        for name, proc in (("driver", self.session.proc if self.session else None),
                           ("fixture", self.fixture.proc if self.fixture else None)):
            if proc:
                self.record[f"{name}_exit"] = stop_process(proc)
        if self.fixture:
            self.fixture.poll()


def build_fixture(stamp: str) -> Path:
    out = REPO_ROOT / "build/moving-target" / f"cua-push-{stamp}" / f"{FIXTURE_NAME}.app"
    code = subprocess.run([str(REPO_ROOT / "scripts/lab/moving-target-fixture/build.sh"), str(out)],
                          capture_output=True, text=True, timeout=300)
    if code.returncode:
        raise SystemExit(f"cua-push-probe: fixture build failed: {code.stderr[-300:]}")
    return out


def fixture_executable(app: Path) -> Path:
    exe = app / "Contents/MacOS" / FIXTURE_NAME
    if not exe.is_file() or not os.access(exe, os.X_OK):
        raise SystemExit(f"cua-push-probe: no fixture executable at {exe}")
    code, detail = run_quiet(["codesign", "--verify", "--strict", str(app)])
    if code:
        raise SystemExit(f"cua-push-probe: fixture signature invalid: {detail[:200]}")
    return exe


def on_mini() -> bool:
    if os.environ.get("CI"):
        return True
    return run_quiet(["scutil", "--get", "LocalHostName"])[1] == MINI_HOST


def parse() -> argparse.Namespace:
    ap = argparse.ArgumentParser(description="Validate experimental Cua realtime push on the Mac mini.")
    ap.add_argument("--driver", required=True, help="path to the local experimental cua-driver")
    ap.add_argument("--driver-sha256", required=True, help="expected SHA-256 of that exact file")
    ap.add_argument("--stable", help="optional stable cua-driver to compare against")
    ap.add_argument("--stable-sha256", help="expected SHA-256 of the stable binary")
    ap.add_argument("--modes", default="push", help="comma list of push, notify-read for the experimental binary")
    ap.add_argument("--fixture", help="a built PerryMovingTarget.app; built fresh with build.sh when omitted")
    ap.add_argument("--rounds", type=int, default=5, help="fresh fixture and driver per round (default 5)")
    ap.add_argument("--timeout", type=float, default=5.0, help="seconds to wait for the event to arrive (default 5)")
    ap.add_argument("--startup-timeout", dest="startup", type=float, default=20.0, help="seconds per startup step (default 20)")
    ap.add_argument("--quiet-ms", dest="quiet", type=float, default=700.0, help="frame silence before the event (default 700)")
    ap.add_argument("--linger-ms", dest="linger", type=float, default=400.0, help="listen after delivery (default 400)")
    ap.add_argument("--min-pixels", type=int, default=100, help="magenta pixels that count as the target (default 100)")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--gate-p95-ms", type=float, help="exit 1 when experimental push draw-to-delivery p95 exceeds this")
    args = ap.parse_args()
    if bool(args.stable) != bool(args.stable_sha256):
        ap.error("--stable and --stable-sha256 go together")
    modes = args.modes.split(",")
    if not modes or any(m not in ("push", "notify-read") for m in modes):
        ap.error("--modes takes push and/or notify-read")
    if not 1 <= args.rounds <= 50 or not 0 < args.timeout <= 60:
        ap.error("--rounds is 1..50 and --timeout is 0..60 seconds")
    args.modes = modes
    return args


def table(cells: dict) -> str:
    rows = [f'{"binary":<13}{"mode":<12}{"ok":>7}  {"draw->delivery ms (p50 / p95 / max)":<38}{"present->delivery p50":>22}']
    for (label, mode), cell in cells.items():
        draw, present = cell["draw_to_delivery_ms"], cell["present_to_delivery_ms"]
        stats = f'{draw["p50"]} / {draw["p95"]} / {draw["max"]}' if draw["n"] else "-"
        rows.append(f'{label:<13}{mode:<12}{cell["ok"]}/{cell["rounds"]:>3}  {stats:<38}{present.get("p50", "-"):>22}')
    return "\n".join(rows)


def main() -> int:
    cfg = parse()
    if not on_mini():
        print("cua-push-probe: run this on the Mac mini: scripts/test-on-mini.sh scripts/lab/cua-push-probe.py ...", file=sys.stderr)
        return 2
    atexit.register(reap_all)
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda *_: sys.exit(130))
    stamp = time.strftime("%Y%m%dT%H%M%S")
    cfg.out = REPO_ROOT / "build/evidence/cua-push" / stamp
    cfg.out.mkdir(parents=True, mode=0o700)
    binaries = [Binary("experimental", cfg.driver, cfg.driver_sha256)]
    if cfg.stable:
        binaries.append(Binary("stable", cfg.stable, cfg.stable_sha256))
    identities = [b.describe() for b in binaries]
    for info in identities:
        if not info["codesign_valid"]:
            raise SystemExit(f'cua-push-probe: {info["label"]} fails codesign --verify --strict; not running it')
    app = Path(cfg.fixture).resolve() if cfg.fixture else build_fixture(stamp)
    cfg.fixture_exe = fixture_executable(app)
    plan = [(b, m, cfg.rounds) for b in binaries[:1] for m in cfg.modes]
    if cfg.stable:
        plan += [(binaries[1], "notify-read", cfg.rounds), (binaries[1], "push", 1)]
    started, records = time.time(), []
    for binary, mode, rounds in plan:
        for index in range(rounds):
            directory = cfg.out / f"{binary.label}-{mode}-{index:02d}"
            directory.mkdir(mode=0o700)
            record = Round(cfg, binary, mode, index, directory).run()
            records.append(record)
            detail = record.get("delivery", {}).get("draw_to_delivery_ms", record.get("detail", record.get("refusal", "")))
            print(f'{binary.label} {mode} #{index}: {record["status"]} {detail}', flush=True)
    cells: dict = {}
    for record in records:
        key = (record["binary"], record["mode"])
        cell = cells.setdefault(key, {"rounds": 0, "ok": 0, "refused": 0, "failed": [], "draw_to_delivery_ms": [],
                                      "present_to_delivery_ms": [], "signal_to_delivery_ms": []})
        cell["rounds"] += 1
        cell["ok"] += record["status"] == "ok"
        cell["refused"] += record["status"] == "refused"
        if record["status"] not in ("ok", "refused"):
            cell["failed"].append({"round": record["round"], "status": record["status"], "detail": record.get("detail", "")})
        for field in ("draw_to_delivery_ms", "present_to_delivery_ms", "signal_to_delivery_ms"):
            if record["status"] == "ok" and field in record["delivery"]:
                cell[field].append(record["delivery"][field])
    for cell in cells.values():
        for field in ("draw_to_delivery_ms", "present_to_delivery_ms", "signal_to_delivery_ms"):
            cell[field] = summary(cell[field])
    after = [{"label": b.label, "sha256_unchanged": sha256_file(b.path) == b.expected} for b in binaries]
    report = {"started": stamp, "elapsed_s": round(time.time() - started, 1), "host": platform.node(),
              "macos": platform.mac_ver()[0], "python": platform.python_version(), "argv": sys.argv,
              "binaries": identities, "binaries_after": after, "fixture": str(app),
              "manifest_tools": OBSERVATION_TOOLS, "no_input_sent": True, "raw_frames_retained": False,
              "cells": {f"{k[0]}:{k[1]}": v for k, v in cells.items()}, "rounds": records}
    (cfg.out / "report.json").write_text(json.dumps(report, indent=1, sort_keys=True, default=str))
    print()
    print(table(cells))
    print(f"\nreport: {cfg.out / 'report.json'}")
    wanted = [c for (label, mode), c in cells.items() if not (label == "stable" and mode == "push")]
    stable_push = cells.get(("stable", "push"))
    failed = any(c["ok"] != c["rounds"] for c in wanted) or (stable_push is not None and stable_push["refused"] != 1)
    if cfg.gate_p95_ms is not None:
        pushed = cells.get(("experimental", "push"))
        failed = failed or not pushed or not pushed["draw_to_delivery_ms"]["n"] \
            or pushed["draw_to_delivery_ms"]["p95"] > cfg.gate_p95_ms
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
