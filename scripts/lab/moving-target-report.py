#!/usr/bin/env python3
"""Score a moving-target bench directory from the fixture's own log.

Usage: moving-target-report.py <results-dir> [--json out.json] [--gate | --reaction-gate]
                               [--baseline-json report.json [--baseline-key label:config]]

<results-dir> is what AppTests/MovingTargetBenchTests wrote: meta.json plus, per run,
run-NN.fixture.jsonl (ground truth, CLOCK_UPTIME_RAW ns) and run-NN.harness.jsonl
(tool timings). Latency is the fixture's accepted-hit time minus the time the target
was visible: the display-link target after its draw when logged, else the draw itself.
That moment is only known to about one display refresh, which the report prints.

Each shown target scores as one of:
  ok         hit within the timeout
  late       hit after the timeout; scored at the timeout
  timeout    never hit, and at least the timeout elapsed before the run ended
  unfinished the run ended inside the timeout; left out
Extra inputs score as miss (outside the target), duplicate (inside the previous
target's square: a stale view clicked again) or blank (no target on screen).
accuracy = ok / (ok + late + timeout + miss + duplicate + blank).
Percentiles are nearest-rank. The first target of every run is cold and reported
apart. Late and timed-out targets count as the timeout in every latency summary.
--gate exits 1 unless each configuration has p50 <= 50 ms, p95 <= 100 ms, accuracy >= 99.5%.
--baseline-json compares against an earlier report: the 10x engine goal needs both
the p50 and p95 ratios to reach 10 at equal or better accuracy.

--reaction-gate is the stricter local-reaction gate of docs/plans/2026-12-21-sub-50ms-design.md,
scored apart from --gate (which stays as the baseline). Per configuration it fails unless:
  runs        >= 10 listed, every one with usable, fully parseable logs, status "ok", a go and an
              end row, >= 60 s of wall time, every target stamped with a presented time and a
              sane refresh_ms, zero dropped clicks and zero tool errors. Any bad run fails the
              configuration; nothing is dropped quietly.
  latency     every sample, cold first target included, has the run's largest refresh_ms added
              (the visible time is only known to one refresh): p50 <= 30 ms and p95 < 50 ms.
              Late and timed-out targets score the timeout. A hit stamped before its target
              was visible (negative raw latency) is a clock fault, not a fast hit: it scores the
              timeout and counts as wrong, never as 0 ms.
  accuracy    >= 99.5% over every target, cold included, with late, timeout, negative, miss,
              duplicate, blank and stray all counting as wrong.
  rate        >= 600 correct hits per wall minute, cold target included, pooled over the runs.
Ratios whose denominator is near zero or not finite yield None, which fails the check.
"""

import argparse
import json
import math
import statistics
import sys
from collections import defaultdict
from pathlib import Path

GATE_P50_MS = 50.0
GATE_P95_MS = 100.0
GATE_ACCURACY = 0.995
GOAL_RATIO = 10.0
DISPATCH_SLACK_NS = 300_000_000
REACTION_P50_MS = 30.0
REACTION_P95_MS = 50.0
REACTION_ACCURACY = 0.995
REACTION_PER_MINUTE = 600.0
REACTION_MIN_RUNS = 10
REACTION_MIN_SECONDS = 60.0
REFRESH_BOUNDS_MS = (1.0, 100.0)
NEAR_ZERO = 1e-9


def read_rows(path, strict=False):
    rows = []
    for line in Path(path).read_text().splitlines():
        line = line.strip()
        if line:
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                if strict:
                    raise
    return rows


def finite(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def safe_ratio(numerator, denominator):
    """numerator / denominator, or None when either is not finite or the denominator is near zero."""
    if not (finite(numerator) and finite(denominator)) or abs(denominator) < NEAR_ZERO:
        return None
    return numerator / denominator


def percentile(samples, fraction):
    ordered = sorted(samples)
    return ordered[max(0, math.ceil(fraction * len(ordered)) - 1)]


def summarize(samples):
    if not samples:
        return {"n": 0}
    return {
        "n": len(samples),
        "mean": statistics.fmean(samples),
        "p50": percentile(samples, 0.5),
        "p95": percentile(samples, 0.95),
        "max": max(samples),
    }


def posted_before_accept(hit, timeout_ns):
    """Nanoseconds from the event's own creation stamp to the fixture accepting it, or None.

    Events posted without a timestamp read as 0, which would score a whole boot's uptime as
    latency. A stamp counts only when it is positive, not after the accept, and within the timeout.
    """
    posted = hit.get("event_ns")
    if not isinstance(posted, (int, float)) or posted <= 0:
        return None
    gap = hit["t_ns"] - posted
    return gap if 0 <= gap <= timeout_ns else None


def inside(row, shown):
    side = shown["s"]
    return shown["x"] <= row["x"] <= shown["x"] + side and shown["y"] <= row["y"] <= shown["y"] + side


def score_run(fixture, harness, timeout_ms):
    timeout_ns = timeout_ms * 1_000_000
    shown = {r["id"]: r for r in fixture if r["e"] == "shown"}
    presented = {r["id"]: r for r in fixture if r["e"] == "presented"}
    hits = {}
    for row in fixture:
        if row["e"] == "hit":
            hits.setdefault(row["id"], row)
    go = next((r["t_ns"] for r in fixture if r["e"] == "go"), None)
    ends = [r["t_ns"] for r in harness if r["e"] == "end"]
    stamps = [r.get("t_ns") or r.get("drawn_ns") for r in fixture if r.get("t_ns") or r.get("drawn_ns")]
    end_ns = ends[-1] if ends else (max(stamps) if stamps else 0)
    clicks = [r for r in harness if r["e"] == "click"]
    inputs = [r for r in fixture if r["e"] in ("hit", "miss", "other")]

    targets = []
    for target_id in sorted(shown):
        row = shown[target_id]
        mark = presented.get(target_id)
        visible = mark["presented_ns"] if mark else row["drawn_ns"]
        hit = hits.get(target_id)
        entry = {"id": target_id, "cold": target_id == 1, "visible_from": "presented" if mark else "drawn"}
        if mark and mark["presented_ns"] < row["drawn_ns"]:
            entry["presented_before_drawn"] = True
        if hit:
            entry["drawn_raw_ms"] = (hit["t_ns"] - row["drawn_ns"]) / 1e6
            latency = (hit["t_ns"] - visible) / 1e6
            entry["raw_ms"] = latency
            entry["anomaly"] = latency < 0
            entry["outcome"] = "ok" if latency <= timeout_ms else "late"
            entry["ms"] = min(max(latency, 0.0), float(timeout_ms))
            click = next((c for c in clicks if c["start_ns"] <= hit["t_ns"] <= c["end_ns"]), None)
            if click:
                entry["before_dispatch_ms"] = (click["start_ns"] - visible) / 1e6
                entry["tool_to_accept_ms"] = (hit["t_ns"] - click["start_ns"]) / 1e6
                entry["after_accept_ms"] = (click["end_ns"] - hit["t_ns"]) / 1e6
            posted = posted_before_accept(hit, timeout_ns)
            if posted is None:
                entry["no_post_stamp"] = True
            else:
                entry["post_to_accept_ms"] = posted / 1e6
            follow = shown.get(target_id + 1)
            if follow:
                entry["fixture_turnaround_ms"] = (follow["drawn_ns"] - hit["t_ns"]) / 1e6
        elif end_ns - visible >= timeout_ns:
            entry.update(outcome="timeout", ms=float(timeout_ms))
        else:
            entry["outcome"] = "unfinished"
        targets.append(entry)

    errors = {"miss": 0, "duplicate": 0, "blank": 0, "stray": 0}
    for row in fixture:
        if row["e"] == "other":
            errors["stray"] += 1
        elif row["e"] == "miss":
            previous = shown.get(row["id"] - 1)
            if row.get("blank"):
                errors["blank"] += 1
            elif previous and inside(row, previous):
                errors["duplicate"] += 1
            else:
                errors["miss"] += 1

    dropped = 0
    for click in clicks:
        if click.get("error"):
            continue
        window = (click["start_ns"], click["end_ns"] + DISPATCH_SLACK_NS)
        if not any(window[0] <= r["t_ns"] <= window[1] for r in inputs):
            dropped += 1

    scored = [t for t in targets if t["outcome"] != "unfinished"]
    seconds = (end_ns - go) / 1e9 if go is not None and end_ns > go else None
    ok = sum(1 for t in scored if t["outcome"] == "ok")
    return {
        "targets": targets,
        "errors": errors,
        "dropped": dropped,
        "clicks": len(clicks),
        "tool_errors": sum(1 for r in harness if r["e"] in ("click", "observe") and r.get("error")),
        "detect_empty": sum(1 for r in harness if r["e"] == "detect" and not r["found"]),
        "seconds": seconds,
        "started": go is not None,
        "ended": bool(ends),
        "hits_per_minute": ok / seconds * 60 if seconds else None,
        "refresh_ms": [r["refresh_ms"] for r in presented.values() if r.get("refresh_ms")],
        "observe_ms": [(r["end_ns"] - r["start_ns"]) / 1e6 for r in harness if r["e"] == "observe"],
        "click_ms": [(c["end_ns"] - c["start_ns"]) / 1e6 for c in clicks],
        "detect_ms": [(r["end_ns"] - r["start_ns"]) / 1e6 for r in harness if r["e"] == "detect"],
    }


def aggregate(runs, timeout_ms):
    warm = [t for run in runs for t in run["targets"] if not t["cold"] and t["outcome"] != "unfinished"]
    counts = {name: sum(1 for t in warm if t["outcome"] == name) for name in ("ok", "late", "timeout")}
    errors = {name: sum(run["errors"][name] for run in runs) for name in ("miss", "duplicate", "blank", "stray")}
    wrong = counts["late"] + counts["timeout"] + errors["miss"] + errors["duplicate"] + errors["blank"]
    total = counts["ok"] + wrong
    segments = {}
    for key in ("before_dispatch_ms", "tool_to_accept_ms", "after_accept_ms", "post_to_accept_ms", "fixture_turnaround_ms"):
        values = [t[key] for t in warm if key in t]
        if values:
            segments[key] = summarize(values)
    refresh = [r for run in runs for r in run["refresh_ms"]]
    return {
        "runs": len(runs),
        "targets": len(warm),
        "counts": counts,
        "errors": errors,
        "dropped": sum(run["dropped"] for run in runs),
        "tool_errors": sum(run["tool_errors"] for run in runs),
        "detect_empty": sum(run["detect_empty"] for run in runs),
        "anomalies": sum(1 for t in warm if t.get("anomaly")),
        "no_post_stamp": sum(1 for t in warm if t.get("no_post_stamp")),
        "hits": sum(1 for t in warm if "raw_ms" in t),
        "accuracy": counts["ok"] / total if total else None,
        "latency_ms": summarize([t["ms"] for t in warm]),
        "run_p50_ms": [percentile([t["ms"] for t in run["targets"] if not t["cold"] and "ms" in t], 0.5)
                       for run in runs if any(not t["cold"] and "ms" in t for t in run["targets"])],
        "cold_ms": [t.get("ms") for run in runs for t in run["targets"] if t["cold"]],
        "hits_per_minute": summarize([run["hits_per_minute"] for run in runs if run["hits_per_minute"]]),
        "segments": segments,
        "tool": {name: summarize([v for run in runs for v in run[name]]) for name in ("observe_ms", "click_ms", "detect_ms")},
        "refresh_ms": statistics.median(refresh) if refresh else None,
        "visible_from_drawn": sum(1 for t in warm if t["visible_from"] == "drawn"),
        "timeout_ms": timeout_ms,
    }


def load(directory, strict=False):
    """strict: a log with an unparseable line or malformed row skips that run, with the reason, instead of raising."""
    directory = Path(directory)
    meta = json.loads((directory / "meta.json").read_text())
    timeout_ms = meta.get("timeout_ms", 2000)
    groups = defaultdict(list)
    skipped = []
    for run in meta["runs"]:
        try:
            fixture_path = directory / run["fixture_log"]
            harness_path = directory / run["harness_log"]
            if not fixture_path.exists() or not harness_path.exists():
                skipped.append((run["run"], run.get("status", "no log")))
                continue
            scored = score_run(read_rows(fixture_path, strict), read_rows(harness_path, strict), timeout_ms)
            scored["run"] = run["run"]
            scored["status"] = run.get("status")
            groups[f"{meta['label']}:{run['config']}"].append(scored)
        except (KeyError, TypeError, ValueError, AttributeError, OSError) as error:
            if not strict:
                raise
            skipped.append((run.get("run") if isinstance(run, dict) else None, f"invalid log: {error!r}"))
    return meta, {key: (runs, aggregate(runs, timeout_ms)) for key, runs in groups.items()}, skipped


def fmt(value, digits=1):
    return "-" if value is None else f"{value:.{digits}f}"


def gate(summary):
    latency = summary["latency_ms"]
    if not latency["n"] or summary["accuracy"] is None:
        return False
    return latency["p50"] <= GATE_P50_MS and latency["p95"] <= GATE_P95_MS and summary["accuracy"] >= GATE_ACCURACY


def goal(summary, baseline):
    if not summary["latency_ms"]["n"] or not baseline["latency_ms"]["n"]:
        return None
    p50 = safe_ratio(baseline["latency_ms"]["p50"], summary["latency_ms"]["p50"])
    p95 = safe_ratio(baseline["latency_ms"]["p95"], summary["latency_ms"]["p95"])
    better = summary["accuracy"] is not None and baseline["accuracy"] is not None and summary["accuracy"] >= baseline["accuracy"]
    return {"p50_ratio": p50, "p95_ratio": p95, "accuracy_not_worse": better,
            "met": p50 is not None and p95 is not None and p50 >= GOAL_RATIO and p95 >= GOAL_RATIO and better}


def reaction_run_problems(run):
    problems = []
    if run.get("status") != "ok":
        problems.append(f"status is {run.get('status')!r}, not 'ok'")
    if not run["started"] or not run["ended"]:
        problems.append("fixture go row or harness end row missing")
    elif not finite(run["seconds"]) or run["seconds"] < REACTION_MIN_SECONDS:
        problems.append(f"wall time {fmt(run['seconds'])} s is under {REACTION_MIN_SECONDS:g} s")
    if run["dropped"]:
        problems.append(f"{run['dropped']} dropped click(s)")
    if run["tool_errors"]:
        problems.append(f"{run['tool_errors']} tool error(s)")
    low, high = REFRESH_BOUNDS_MS
    if not run["refresh_ms"] or not all(finite(v) and low <= v <= high for v in run["refresh_ms"]):
        problems.append(f"refresh_ms missing or outside {low:g}-{high:g} ms")
    scored = [t for t in run["targets"] if t["outcome"] != "unfinished"]
    if not scored:
        problems.append("no scored targets")
    if len(run["targets"]) - len(scored) > 1:
        problems.append("more than one target unfinished")
    unstamped = sum(1 for t in scored if t["visible_from"] != "presented")
    if unstamped:
        problems.append(f"{unstamped} target(s) have no presented timestamp")
    if any(not finite(t[key]) for t in run["targets"] for key in ("raw_ms", "drawn_raw_ms") if key in t):
        problems.append("non-finite latency")
    early = sum(1 for t in run["targets"] if t.get("presented_before_drawn"))
    if early:
        problems.append(f"{early} target(s) have presented_ns earlier than drawn_ns")
    return problems


def reaction_run(run, timeout_ms):
    """Conservative measured latencies (before the refresh bound) and correct/wrong counts for one valid run."""
    samples, cold, drawn, correct, anomalies = [], [], [], 0, 0
    for target in run["targets"]:
        if target["outcome"] == "unfinished":
            continue
        since_draw = target.get("drawn_raw_ms")
        drawn.append(min(since_draw, float(timeout_ms)) if since_draw is not None and since_draw >= 0 else float(timeout_ms))
        raw = target.get("raw_ms")
        if target["outcome"] == "ok" and raw >= 0:
            sample = raw
            correct += 1
        else:
            sample = float(timeout_ms)
            anomalies += target["outcome"] == "ok"
        samples.append(sample)
        if target["cold"]:
            cold.append(sample)
    late = sum(1 for t in run["targets"] if t["outcome"] in ("late", "timeout"))
    return {
        "samples": samples, "cold": cold, "drawn": drawn, "correct": correct, "anomalies": anomalies,
        "wrong": late + anomalies + sum(run["errors"].values()),
        "refresh": max(run["refresh_ms"]), "seconds": run["seconds"],
    }


def reaction_gate(meta, results):
    """Verdict per configuration listed in meta, scored independently of gate()."""
    label = meta["label"]
    timeout_ms = meta.get("timeout_ms", 2000)
    timeout_ok = finite(timeout_ms) and timeout_ms > 0
    listed = defaultdict(int)
    for entry in meta["runs"]:
        listed[f"{label}:{entry['config']}"] += 1
    for config in meta.get("configs") or []:
        listed.setdefault(f"{label}:{config}", 0)
    verdicts = {}
    for key, count in listed.items():
        runs = results[key][0] if key in results else []
        reasons = []
        if not timeout_ok:
            reasons.append("meta timeout_ms is not a positive number")
        if count < REACTION_MIN_RUNS:
            reasons.append(f"{count} run(s) listed, need at least {REACTION_MIN_RUNS}")
        if len(runs) < count:
            reasons.append(f"{count - len(runs)} listed run(s) have no usable logs")
        valid = []
        for run in runs:
            problems = reaction_run_problems(run)
            reasons += [f"run {run['run']}: {problem}" for problem in problems]
            if not problems and timeout_ok:
                valid.append(reaction_run(run, timeout_ms))
        metrics = {}
        if valid:
            measured = [s for run in valid for s in run["samples"]]
            adjusted = [min(s + run["refresh"], timeout_ms) for run in valid for s in run["samples"]]
            correct = sum(run["correct"] for run in valid)
            wrong = sum(run["wrong"] for run in valid)
            metrics = {
                "p50_ms": percentile(adjusted, 0.5), "p95_ms": percentile(adjusted, 0.95), "max_ms": max(adjusted),
                "measured_p50_ms": percentile(measured, 0.5), "measured_p95_ms": percentile(measured, 0.95),
                "refresh_bound_ms": max(run["refresh"] for run in valid),
                "correct": correct, "wrong": wrong, "anomalies": sum(run["anomalies"] for run in valid),
                "accuracy": safe_ratio(correct, correct + wrong),
                "per_minute": safe_ratio(correct * 60, sum(run["seconds"] for run in valid)),
                "cold_ms": [v for run in valid for v in run["cold"]],
                "drawn_to_accepted_ms": summarize([v for run in valid for v in run["drawn"]]),
            }
            if metrics["p50_ms"] > REACTION_P50_MS:
                reasons.append(f"p50 {metrics['p50_ms']:.1f} ms with refresh bound exceeds {REACTION_P50_MS:g} ms")
            if metrics["p95_ms"] >= REACTION_P95_MS:
                reasons.append(f"p95 {metrics['p95_ms']:.1f} ms with refresh bound is not under {REACTION_P95_MS:g} ms")
            if metrics["accuracy"] is None or metrics["accuracy"] < REACTION_ACCURACY:
                reasons.append(f"accuracy {fmt(None if metrics['accuracy'] is None else metrics['accuracy'] * 100, 2)}% "
                               f"is under {REACTION_ACCURACY * 100:g}%")
            if metrics["per_minute"] is None or metrics["per_minute"] < REACTION_PER_MINUTE:
                reasons.append(f"{fmt(metrics['per_minute'])} correct/min is under {REACTION_PER_MINUTE:g}")
        elif not reasons:
            reasons.append("no valid runs")
        verdicts[key] = {"pass": not reasons, "reasons": reasons, "runs_listed": count,
                         "runs_valid": len(valid), "metrics": metrics}
    return verdicts


def render_reaction(verdicts):
    lines = ["", f"reaction gate (p50<={REACTION_P50_MS:g}, p95<{REACTION_P95_MS:g} ms with one refresh added; "
                 f"accuracy>={REACTION_ACCURACY * 100:g}%; >={REACTION_PER_MINUTE:g} correct/min incl. cold; "
                 f">={REACTION_MIN_RUNS} runs of >={REACTION_MIN_SECONDS:g} s)"]
    for key, verdict in verdicts.items():
        lines.append(f"== {key}: {'PASS' if verdict['pass'] else 'FAIL'}  ({verdict['runs_valid']}/{verdict['runs_listed']} runs valid)")
        m = verdict["metrics"]
        if m:
            lines.append(f"  bounded p50={fmt(m['p50_ms'])}  p95={fmt(m['p95_ms'])}  max={fmt(m['max_ms'])} ms  "
                         f"(measured p50={fmt(m['measured_p50_ms'])}  p95={fmt(m['measured_p95_ms'])}; refresh bound {fmt(m['refresh_bound_ms'])} ms)")
            lines.append(f"  accuracy={fmt(None if m['accuracy'] is None else m['accuracy'] * 100, 2)}%  correct={m['correct']} "
                         f"wrong={m['wrong']} negative-latency={m['anomalies']}  correct/min={fmt(m['per_minute'])}  "
                         f"cold first target ms={[round(v) for v in m['cold_ms']]}")
            d = m["drawn_to_accepted_ms"]
            lines.append(f"  drawn -> accepted (fixture timestamps, cold included, not gated)  n={d['n']}  mean={fmt(d['mean'])}  "
                         f"p50={fmt(d['p50'])}  p95={fmt(d['p95'])}  max={fmt(d['max'])} ms")
        lines += [f"  - {reason}" for reason in verdict["reasons"]]
    return "\n".join(lines)


def render(meta, results, skipped, baseline=None):
    lines = [
        f"moving-target  loop={meta.get('loop')}  seconds/run={meta.get('seconds')}  timeout={meta.get('timeout_ms')} ms  "
        f"side={meta.get('side')}  decoys={meta.get('decoys')}  pause={meta.get('pause')}",
        f"{meta.get('os')}  {meta.get('host')}  low-power={meta.get('low_power_mode')}",
    ]
    for key, (runs, summary) in results.items():
        latency = summary["latency_ms"]
        counts, errors = summary["counts"], summary["errors"]
        lines += [
            "",
            f"== {key}  ({summary['runs']} runs, {summary['targets']} warm targets) ==",
            f"visible -> accepted  n={latency['n']}  mean={fmt(latency.get('mean'))}  p50={fmt(latency.get('p50'))}  "
            f"p95={fmt(latency.get('p95'))}  max={fmt(latency.get('max'))} ms",
            f"accuracy={fmt(None if summary['accuracy'] is None else summary['accuracy'] * 100, 2)}%  "
            f"ok={counts['ok']} late={counts['late']} timeout={counts['timeout']}  "
            f"miss={errors['miss']} duplicate={errors['duplicate']} blank={errors['blank']} stray={errors['stray']}  "
            f"dropped={summary['dropped']} tool-errors={summary['tool_errors']} detector-empty={summary['detect_empty']} "
            f"clock-anomalies={summary['anomalies']}",
            f"hits/minute  p50={fmt(summary['hits_per_minute'].get('p50'))}  per-run p50 ms={[round(v) for v in summary['run_p50_ms']]}",
            f"cold first target ms={[None if v is None else round(v) for v in summary['cold_ms']]}  "
            f"display refresh ~{fmt(summary['refresh_ms'])} ms (visible time is good to about one refresh"
            f"{'; ' + str(summary['visible_from_drawn']) + ' targets used the draw time' if summary['visible_from_drawn'] else ''})",
        ]
        for name, label in (("before_dispatch_ms", "visible -> tool called"), ("tool_to_accept_ms", "tool called -> accepted"),
                            ("after_accept_ms", "accepted -> tool returned"), ("post_to_accept_ms", "event posted -> accepted"),
                            ("fixture_turnaround_ms", "fixture hit -> next draw")):
            if name in summary["segments"]:
                seg = summary["segments"][name]
                lines.append(f"  {label:<28} n={seg['n']}  p50={fmt(seg['p50'])}  p95={fmt(seg['p95'])} ms")
        if summary.get("no_post_stamp") and "post_to_accept_ms" not in summary["segments"]:
            lines.append(f"  {'event posted -> accepted':<28} unavailable: no usable event timestamp on "
                         f"{summary['no_post_stamp']} of {summary['hits']} hits")
        elif summary.get("no_post_stamp"):
            lines.append(f"  {'':<28} (event timestamp unusable on {summary['no_post_stamp']} of {summary['hits']} hits, left out)")
        for name, label in (("observe_ms", "screen.observe"), ("click_ms", "ui.click"), ("detect_ms", "detector")):
            tool = summary["tool"][name]
            if tool["n"]:
                lines.append(f"  {label:<28} n={tool['n']}  p50={fmt(tool['p50'])}  p95={fmt(tool['p95'])} ms")
        lines.append(f"engine gate (p50<=50, p95<=100, accuracy>=99.5%): {'PASS' if gate(summary) else 'FAIL'}")
        if baseline:
            verdict = goal(summary, baseline)
            if verdict:
                lines.append(
                    f"10x goal vs baseline: p50 x{fmt(verdict['p50_ratio'])}  p95 x{fmt(verdict['p95_ratio'])}  "
                    f"accuracy {'not worse' if verdict['accuracy_not_worse'] else 'WORSE'}  -> {'MET' if verdict['met'] else 'not met'}")
    for run, status in skipped:
        lines.append(f"run {run}: no logs ({status})")
    return "\n".join(lines)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("directory")
    parser.add_argument("--json")
    parser.add_argument("--gate", action="store_true")
    parser.add_argument("--reaction-gate", action="store_true")
    parser.add_argument("--baseline-json")
    parser.add_argument("--baseline-key")
    args = parser.parse_args(argv)
    verdicts = None
    if args.reaction_gate:
        try:
            meta, results, skipped = load(args.directory, strict=True)
            verdicts = reaction_gate(meta, results)
        except (OSError, KeyError, TypeError, ValueError, AttributeError) as error:
            print(f"moving-target-report: reaction gate FAIL, results unreadable: {error!r}")
            return 1
    else:
        meta, results, skipped = load(args.directory)
    baseline = None
    if args.baseline_json:
        stored = json.loads(Path(args.baseline_json).read_text())["summaries"]
        baseline = stored[args.baseline_key] if args.baseline_key else next(iter(stored.values()))
    if not results and verdicts is None:
        print("moving-target-report: no scorable runs", file=sys.stderr)
        return 2
    print(render(meta, results, skipped, baseline))
    if verdicts is not None:
        print(render_reaction(verdicts))
    if args.json:
        payload = {
            "meta": meta,
            "summaries": {key: summary for key, (_, summary) in results.items()},
            "runs": {key: runs for key, (runs, _) in results.items()},
        }
        if verdicts is not None:
            payload["reaction_gate"] = verdicts
        Path(args.json).write_text(json.dumps(payload, indent=1))
    if args.gate and not all(gate(summary) for _, summary in results.values()):
        return 1
    if verdicts is not None and not (verdicts and all(v["pass"] for v in verdicts.values())):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
