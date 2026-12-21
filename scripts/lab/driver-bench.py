#!/usr/bin/env python3
"""Time Cua driver (cua-driver 0.82.1) operations the way Perry runs them.

Usage: driver-bench.py --label <name> --out <json> [--repeats 20] [--ops cold,warm,click,type]

cold starts a fresh driver process, initializes MCP and lists windows, so every sample pays
process start. warm reads the TextEdit bench window's element tree from the live driver.
click presses a Calculator button by element token. type types into a TextEdit document the bench creates
and closes unsaved; it refuses to run if that document cannot be found by name.
"""

import argparse
import json
import os
import platform
import statistics
import subprocess
import sys
import time
import uuid

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cua_driver as cua


def osa(script):
    return subprocess.run(["osascript", "-e", script], capture_output=True, text=True).stdout.strip()


def stats(samples):
    if not samples:
        return {"n": 0}
    ordered = sorted(samples)

    def pct(p):
        return ordered[min(len(ordered) - 1, round(p * (len(ordered) - 1)))]

    return {"n": len(ordered), "p50": pct(0.5), "p95": pct(0.95), "max": ordered[-1],
            "min": ordered[0], "mean": statistics.fmean(ordered), "samples": samples}


def timed(tool, **arguments):
    started = time.perf_counter()
    cua.call(tool, **arguments)
    return (time.perf_counter() - started) * 1000


def timed_cold():
    started = time.perf_counter()
    fresh = cua.Client()
    try:
        fresh.call("list_windows", {"on_screen_only": False})
    finally:
        fresh.close()
    return (time.perf_counter() - started) * 1000


def bench_document():
    name = f"perry-driver-bench-{uuid.uuid4().hex[:8]}"
    osa(f'tell application "TextEdit" to make new document with properties {{name:"{name}"}}')
    osa('tell application "TextEdit" to activate')
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        for window in cua.windows(app_name="TextEdit"):
            if window.get("title", "").startswith(name):
                return name, window
        time.sleep(0.3)
    osa(f'tell application "TextEdit" to close (every document whose name is "{name}") saving no')
    raise SystemExit("driver-bench: the bench TextEdit document never appeared; refusing to type anywhere else")


def text_area(window):
    """A fresh token each time: a new snapshot of the window stales the old one."""
    return next((n["ref_id"] for n in cua.nodes(window["id"]) if n.get("role") in ("textfield", "textarea")), None)


def calculator_button():
    subprocess.run(["open", "-b", "com.apple.calculator"], check=False)
    time.sleep(1.5)
    window = next(iter(cua.windows(app_name="Calculator")), None)
    if not window:
        raise SystemExit("driver-bench: Calculator has no window")
    for wanted in ("5", "Five", "All Clear", "Clear"):
        node = cua.find(window["id"], wanted, "button")
        if node:
            return node["ref_id"]
    raise SystemExit("driver-bench: no Calculator button to click")


def run(args):
    ops = args.ops.split(",")
    report = {"label": args.label, "machine": platform.node(), "repeats": args.repeats,
              "driver": cua.DRIVER, "ops": {}, "errors": {}}
    report["driver_version"] = subprocess.run([cua.DRIVER, "--version"], capture_output=True, text=True).stdout.strip()

    def sample(measure, op):
        try:
            report["ops"].setdefault(op, []).append(measure())
        except cua.DriverError as error:
            report["errors"].setdefault(op, []).append(str(error))

    name = None
    try:
        if "warm" in ops or "type" in ops:
            name, window = bench_document()
            if not text_area(window):
                raise SystemExit("driver-bench: the bench document has no text area")
        for _ in range(args.repeats):
            if "cold" in ops:
                sample(timed_cold, "cold")
            if "warm" in ops:
                sample(lambda: timed("get_window_state", pid=window["pid"], window_id=window["id"], tree_format="elements",
                                     include_screenshot=False, max_elements=2000, timeout_ms=3000), "warm")
            if "type" in ops:
                field = text_area(window)
                sample(lambda: timed("type_text", element_token=field, text="perry ", delivery_mode="background",
                                     **cua.target_of(field)), "type")
        if "click" in ops:
            ref = calculator_button()
            for _ in range(args.repeats):
                sample(lambda: timed("click", element_token=ref, delivery_mode="background", **cua.target_of(ref)), "click")
    finally:
        cua.close()
        if name:
            osa(f'tell application "TextEdit" to close (every document whose name is "{name}") saving no')
    report["ops"] = {op: stats(samples) for op, samples in report["ops"].items()}
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--label", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--repeats", type=int, default=20)
    parser.add_argument("--ops", default="cold,warm,click,type")
    args = parser.parse_args()
    report = run(args)
    with open(args.out, "w") as handle:
        json.dump(report, handle, indent=2)
    print("| op | n | p50 ms | p95 ms | max ms | errors |")
    print("|---|---|---|---|---|---|")
    for op, row in report["ops"].items():
        if row["n"]:
            print(f"| {op} | {row['n']} | {row['p50']:.0f} | {row['p95']:.0f} | {row['max']:.0f} | {len(report['errors'].get(op, []))} |")


if __name__ == "__main__":
    main()
