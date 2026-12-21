#!/usr/bin/env python3
"""Join the experimental driver's route and primer marks with the fixture and harness logs.

Usage: cua-experimental-route-timing-report.py <data-route-timing dir> [--json out.json]

The dir is what MovingTargetBenchTests.testMovingTargetRouteTiming wrote: meta.json plus, per run,
run-NN.fixture.jsonl (CLOCK_UPTIME_RAW ns), run-NN.harness.jsonl (tool call start_ns/end_ns, same clock)
and run-NN.route-timing.jsonl (the driver's marks, Unix wall ns, one click id per pixel click). meta.json
carries each run's clock_offset_ns (wall minus uptime) to put them on one clock.

Per driver click id it reports, in ms: the tool call's start to click.pixel.begin, each stage's offset from
begin, prepare, the planned and slept waits before the target down, when the target down was posted, post to the
fixture's mouseDown, and post to the end of the tool call. Percentiles are nearest-rank. Marks are the driver's
view; the fixture row is the only proof the app received the click.
"""

import argparse
import json
import math
import sys
from pathlib import Path

STAGES = ["click.pixel.frame_and_gate", "click.pixel.guard_pixel", "click.pixel.cursor_glide.end", "click.pixel.ax_hit_test",
          "route.resolved", "click.pixel.route", "click.pixel.focus_guards", "prepare.focus_without_raise",
          "click.pixel.prologue_done", "click.pixel.dispatch.begin", "plan.begin", "click.pixel.dispatch.end",
          "click.pixel.restore_done", "click.pixel.observation_done"]


def rows(path):
    out = []
    try:
        for line in Path(path).read_text().splitlines():
            try:
                out.append(json.loads(line))
            except ValueError:
                pass
    except OSError:
        pass
    return out


def nearest(values, q):
    ordered = sorted(values)
    return ordered[max(0, math.ceil(q * len(ordered)) - 1)] if ordered else None


def stats(values):
    values = [v for v in values if v is not None]
    if not values:
        return {"n": 0}
    return {"n": len(values), "p50": round(nearest(values, 0.5), 3), "p95": round(nearest(values, 0.95), 3),
            "min": round(min(values), 3), "max": round(max(values), 3)}


def join_run(run, directory):
    offset = run.get("clock_offset_ns")
    marks = rows(directory / run["route_timing_log"])
    fixture = [r for r in rows(directory / run["fixture_log"]) if r.get("e") in ("hit", "miss", "other")]
    harness = [r for r in rows(directory / run["harness_log"]) if r.get("e") == "click"]
    by_click = {}
    for row in marks:
        by_click.setdefault(row.get("click", 0), []).append(row)
    out = []
    for click_id, group in sorted(by_click.items()):
        if click_id == 0:
            continue
        group.sort(key=lambda r: r["seq"])
        first = {}
        for row in group:
            first.setdefault(row["stage"], row)
        begin = first.get("click.pixel.begin")
        if not begin:
            continue
        item = {"run": run["run"], "click": click_id, "marks": len(group)}
        to_up = lambda wall: (wall - offset) if offset is not None else None
        begin_up = to_up(begin["wall_ns"])
        call = next((h for h in harness if begin_up is not None and h["start_ns"] <= begin_up <= h["end_ns"]), None)
        item["stages_ms_from_begin"] = {s: round((first[s]["wall_ns"] - begin["wall_ns"]) / 1e6, 3) for s in STAGES if s in first}
        if call:
            item["call_start_to_begin_ms"] = round((begin_up - call["start_ns"]) / 1e6, 3)
            item["call_ms"] = round((call["end_ns"] - call["start_ns"]) / 1e6, 3)
        for key, label in (("route", "route"), ("toolkit", "toolkit")):
            if "route.resolved" in first:
                item[label] = first["route.resolved"].get(key)
        if "click.pixel.route" in first:
            item["activation_policy"] = first["click.pixel.route"].get("activation_policy")
        if "click.pixel.ax_hit_test" in first:
            item["ax_hit_test"] = first["click.pixel.ax_hit_test"].get("outcome")
        prepare = first.get("prepare.focus_without_raise")
        if prepare:
            item["prepare_ms"] = round(prepare["total_ns"] / 1e6, 3)
        plan = first.get("plan.begin")
        if plan:
            item["plan_kind"] = plan.get("kind")
            item["planned_delay_before_target_down_ms"] = plan.get("planned_delay_before_target_down_ms")
        steps = [r for r in group if r["stage"] == "plan.step"]
        item["steps"] = [{k: s[k] for k in ("label", "phase", "post_ns", "planned_delay_ms", "slept_ns")} for s in steps]
        target = next((s for s in steps if s["label"] == "target down"), None)
        posted = target["wall_ns"] - target["slept_ns"] if target else None
        if posted is not None:
            item["begin_to_target_down_posted_ms"] = round((posted - begin["wall_ns"]) / 1e6, 3)
            if plan:
                item["plan_to_target_down_posted_ms"] = round((posted - plan["wall_ns"]) / 1e6, 3)
            if offset is not None:
                posted_up = posted - offset
                receipt = next((f for f in fixture if f["t_ns"] >= posted_up - 50_000_000), None)
                if receipt:
                    item["target_post_to_fixture_receipt_ms"] = round((receipt["t_ns"] - posted_up) / 1e6, 3)
                    item["fixture_row"] = receipt["e"]
                    if call:
                        item["target_post_to_call_end_ms"] = round((call["end_ns"] - posted_up) / 1e6, 3)
        end_dispatch, restore = first.get("click.pixel.dispatch.end"), first.get("click.pixel.restore_done")
        if end_dispatch and restore:
            item["restore_ms"] = round((restore["wall_ns"] - end_dispatch["wall_ns"]) / 1e6, 3)
        out.append(item)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("directory")
    ap.add_argument("--json")
    args = ap.parse_args()
    directory = Path(args.directory)
    meta = json.loads((directory / "meta.json").read_text())
    clicks = []
    for run in meta.get("runs", []):
        if run.get("route_timing_log"):
            clicks.extend(join_run(run, directory))
    fields = ["call_start_to_begin_ms", "prepare_ms", "plan_to_target_down_posted_ms", "begin_to_target_down_posted_ms",
              "target_post_to_fixture_receipt_ms", "target_post_to_call_end_ms", "restore_ms", "call_ms"]
    summary = {f: stats([c.get(f) for c in clicks]) for f in fields}
    routes = {}
    for c in clicks:
        key = f'{c.get("route")}/{c.get("ax_hit_test") or "-"}/{c.get("plan_kind") or "-"}'
        routes[key] = routes.get(key, 0) + 1
    print(f'{len(clicks)} driver clicks in {len(meta.get("runs", []))} runs; route/ax/plan: {routes}')
    for f in fields:
        s = summary[f]
        print(f'  {f:<38}' + (f'p50 {s["p50"]:>8}  p95 {s["p95"]:>8}  max {s["max"]:>8}  n {s["n"]}' if s["n"] else "-"))
    if args.json:
        Path(args.json).write_text(json.dumps({"routes": routes, "summary": summary, "clicks": clicks}, indent=1))
    return 0 if clicks else 1


if __name__ == "__main__":
    sys.exit(main())
