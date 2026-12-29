#!/usr/bin/env python3
"""Summarize Perry lab latency marks.

Reads a markers JSONL (PerformanceSampleLog's ``*.markers.jsonl`` rows:
``{"name": ..., "captured_at": <ISO8601>}``), pairs each ``end`` marker with the
most recent preceding unconsumed ``start`` marker, and prints n/p50/p95/max in
milliseconds per pair.

With --attempts, join an independent fixture ledger to the monotonic markers.
Write one JSON object per attempt, including attempts that never reach Perry.
For example
  {"run_id":"A","route":"voice","condition":"dense-warm","expected":1,
   "observed":1,"correct":true,"frame_ns":123456789,"provider_calls":0}
Counts refer to effects in the target app. For a cancelled attempt set
expected to zero. frame_ns is the first independently matched result, in
the same uptime clock as Perry. Omit it when no result was witnessed.
A generic screen change is never evidence of the intended result.

Usage: latency-report.py <markers.jsonl> [--pair start:end ...] [--json]
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter, defaultdict
from math import ceil, isfinite
from datetime import datetime
from pathlib import Path

DEFAULT_PAIRS = [
    ("launch.delegate_begin", "launch.hotkey_installed"),
    ("agent.first_evidence.begin", "agent.first_evidence.end"),
    ("editor.insert.begin", "editor.insert.dispatch"),
    ("editor.insert.dispatch", "editor.insert.verified"),
    ("editor.save.begin", "editor.save.dispatch"),
    ("editor.save.dispatch", "editor.save.verified"),
    ("prepared.act.typed", "prepared.act.ready"),
    ("prepared.act.ready", "prepared.act.verified.accessibility"),
    ("prepared.act.ready", "prepared.act.verified.driver"),
    ("agent.prepare", "agent.run"),
    ("agent.run", "agent.first_call"),
    ("agent.run", "agent.first_success"),
    ("agent.prepare", "agent.completed"),
    ("agent.run", "agent.stopped"),
    ("invoke.keydown", "panel.visible"),
    ("talk.keyup", "answer.first_text"),
    ("talk.keyup", "ink.first_draw"),
    ("capture.done", "answer.first_text"),
    ("talk.keyup", "talk.stt.final"),
    ("talk.stt.final", "answer.first_text"),
    ("voice.key_down", "voice.hold"),
    ("voice.hold", "voice.first_input"),
    ("voice.released", "answer.first_text"),
    ("answer.first_text", "speech.requested"),
    ("speech.requested", "speech.system_started"),
    ("speech.requested", "speech.packet"),
    ("speech.packet", "speech.scheduled"),
    ("speech.scheduled", "speech.rendered"),
    ("speech.requested", "speech.rendered"),
    ("talk.bargein", "bargein.stop_returned"),
    ("voice.last_buffer", "voice.released"),
    ("voice.released", "voice.audio_end"),
    ("voice.audio_end", "voice.transcript"),
    ("voice.released", "voice.transcript"),
    ("voice.last_buffer", "voice.transcript"),
    ("voice.transcript", "voice.context"),
    ("voice.context", "voice.routed"),
    ("voice.routed", "plan.begin"),
    ("plan.begin", "plan.dispatched"),
    ("plan.read", "plan.readback"),
    ("plan.input", "plan.frame"),
    ("plan.input", "plan.frame_received"),
    ("voice.released", "plan.input"),
    ("voice.released", "plan.frame"),
    ("plan.dispatched", "plan.verified"),
    ("browser.dispatch", "browser.verified"),
    ("browser.dispatch", "browser.unresolved"),
    ("surface.wait", "surface.event"),
    ("surface.wait", "surface.fallback"),
    ("voice.released", "plan.verified"),
    ("voice.last_buffer", "plan.verified"),
]


def parse_timestamp(raw: str) -> datetime:
    return datetime.fromisoformat(raw.strip().replace("Z", "+00:00"))


def load_markers(path: Path) -> dict[str | None, list[tuple[datetime | int, str]]]:
    runs = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line:
            continue
        row = json.loads(line)
        markers = runs.setdefault(row.get("run_id"), [])
        markers.append(row)
    groups = {}
    for run_id, rows in runs.items():
        monotonic = all("uptime_ns" in row for row in rows)
        entries = [(row["uptime_ns"] if monotonic else parse_timestamp(row["captured_at"]), str(row["name"]))
                   for row in rows]
        groups[run_id] = sorted(entries, key=lambda entry: entry[0])
    return groups


def durations_ms(
    markers: list[tuple[datetime | int, str]], start: str, end: str, reset: str | None = None
) -> list[float]:
    durations = []
    pending_start = None
    for timestamp, name in markers:
        if name == reset:
            pending_start = None
        if name == start:
            pending_start = timestamp
        elif name == end and pending_start is not None:
            elapsed = timestamp - pending_start
            durations.append(elapsed / 1_000_000 if isinstance(elapsed, int) else elapsed.total_seconds() * 1000.0)
            pending_start = None
    return durations


def percentile(values: list[float], pct: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    if pct == 95:
        # Nearest rank keeps a slow outlier visible in a small cohort.
        return ordered[ceil(0.95 * len(ordered)) - 1]
    rank = pct / 100.0 * (len(ordered) - 1)
    low = int(rank)
    high = min(low + 1, len(ordered) - 1)
    return ordered[low] + (ordered[high] - ordered[low]) * (rank - low)


def summarize(durations: list[float], under_ms: float | None = None) -> dict:
    stats = {
        "n": len(durations),
        "p50_ms": percentile(durations, 50),
        "p95_ms": percentile(durations, 95),
        "max_ms": max(durations) if durations else None,
    }
    if under_ms is not None:
        stats["under_ms"] = under_ms
        stats["under_count"] = sum(ms < under_ms for ms in durations)
    return stats


OUTCOMES = ("withheld", "missed", "wrong", "extra", "untracked", "unverified", "unseen", "fallback")


def score_attempts(path: Path, runs: dict, budget: float | None) -> list[dict]:
    groups = defaultdict(list)
    seen = set()
    for line in path.read_text().splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        key = row["run_id"]
        if not all(isinstance(row[k], str) and row[k].strip() for k in ("run_id", "route", "condition")) or key in seen:
            raise ValueError("each attempt needs a unique run_id, a route and a condition")
        if not all(type(row[k]) is int and row[k] >= 0 for k in ("expected", "observed", "provider_calls")) or type(row["correct"]) is not bool:
            raise ValueError(f"invalid action or provider counts or missing verdict for {key}")
        frame = row.get("frame_ns")
        if frame is not None and (type(frame) is not int or frame <= 0):
            raise ValueError(f"invalid frame_ns for {key}")
        seen.add(key)
        groups[row["route"], row["condition"]].append(row)
    if not seen:
        raise ValueError("empty attempt ledger")
    if any(key not in seen and any(event == "voice.released" for _, event in entries)
           for key, entries in runs.items()):
        raise ValueError("attempt ledger omits a recorded release")
    summaries = []
    for (route, condition), attempts in sorted(groups.items()):
        counts = Counter()
        complete = []
        for row in attempts:
            events = defaultdict(list)
            for t, event in runs.get(row["run_id"], ()):
                events[event].append(t)
            counts["fallback"] += bool(row["provider_calls"] or events["agent.recover"] or events["agent.provided"])
            expected, observed = row["expected"], row["observed"]
            if observed < expected:
                counts["missed"] += 1
            elif observed > expected:
                counts["extra"] += 1
            elif not row["correct"]:
                counts["wrong"] += 1
            elif expected == 0:
                counts["extra" if events["plan.dispatched"] or events["browser.dispatch"] else "withheld"] += 1
            else:
                start = events["voice.released"]
                proof = events["plan.verified"] + events["browser.verified"]
                frame = row.get("frame_ns")
                if len(start) != 1 or type(start[0]) is not int or start[0] <= 0:
                    counts["untracked"] += 1
                elif not proof or min(proof) < start[0] or events["browser.unresolved"]:
                    counts["unverified"] += 1
                elif frame is None or frame < start[0]:
                    counts["unseen"] += 1
                else:
                    complete.append((max(frame, max(proof)) - start[0]) / 1e6)
        summaries.append(dict(route=route, condition=condition, attempts=len(attempts),
                              **{key: counts[key] for key in OUTCOMES}, **summarize(complete, budget)))
    return summaries


def parse_pair(raw: str) -> tuple[str, str]:
    start, sep, end = raw.partition(":")
    if not sep or not start or not end:
        raise argparse.ArgumentTypeError(f"bad --pair {raw!r}; expected start:end")
    return start, end


def fmt_ms(value: float | None) -> str:
    return "-" if value is None else f"{value:.1f}"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("markers", type=Path, help="markers JSONL file")
    parser.add_argument(
        "--pair",
        action="append",
        type=parse_pair,
        default=None,
        metavar="START:END",
        help="marker pair to measure (repeatable); defaults to the lab set",
    )
    parser.add_argument("--reset-at", help="discard unpaired starts at this turn boundary")
    parser.add_argument("--require-marker", help="include only runs with this marker")
    parser.add_argument("--under-ms", type=float, help="count samples strictly below this latency")
    parser.add_argument("--gate-p95", type=parse_pair, help="require one sample per run and p95 below --under-ms for this pair")
    parser.add_argument("--attempts", type=Path, help="group independent action witnesses by route and condition")
    parser.add_argument("--gate-attempts", action="store_true", help="require every expected outcome and each group's p95 below --under-ms")
    parser.add_argument("--json", action="store_true", help="emit JSON")
    options = parser.parse_args(argv)

    if not options.markers.is_file():
        print(f"latency-report: no such file: {options.markers}", file=sys.stderr)
        return 2
    pairs = options.pair or DEFAULT_PAIRS
    if options.gate_p95 and (options.under_ms is None or options.gate_p95 not in pairs):
        parser.error("--gate-p95 needs --under-ms and a measured pair")
    if options.under_ms is not None and (not isfinite(options.under_ms) or options.under_ms <= 0):
        parser.error("--under-ms must be positive and finite")
    if options.gate_attempts and (not options.attempts or options.under_ms is None):
        parser.error("--gate-attempts needs --attempts and --under-ms")
    try:
        indexed = load_markers(options.markers)
        groups = score_attempts(options.attempts, indexed, options.under_ms) if options.attempts else []
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))
    runs = list(indexed.values())
    if options.require_marker:
        runs = [group for group in runs if any(name == options.require_marker for _, name in group)]
    results = {
        f"{start} -> {end}": summarize([ms for group in runs for ms in durations_ms(group, start, end, options.reset_at)], options.under_ms)
        for start, end in pairs
    }

    if options.json:
        print(json.dumps({"attempts": groups, "pairs": results} if groups else results, indent=2, sort_keys=True))
    else:
        budget = options.under_ms
        print("| pair | n | p50 ms | p95 ms | max ms |" + (f" <{budget:g} ms |" if budget is not None else ""))
        print("|---|---|---|---|---|" + ("---|" if budget is not None else ""))
        for pair, stats in results.items():
            print(
                f"| {pair} | {stats['n']} | {fmt_ms(stats['p50_ms'])}"
                f" | {fmt_ms(stats['p95_ms'])} | {fmt_ms(stats['max_ms'])} |"
                + (f" {stats['under_count']} |" if budget is not None else "")
            )
        if groups:
            columns = ("route", "condition", "attempts", "n", *OUTCOMES, "p50_ms", "p95_ms", "max_ms")
            print("\n" + " | ".join(columns))
            for group in groups:
                print(" | ".join(fmt_ms(group[k]) if k.endswith("_ms") else str(group.get(k, 0)) for k in columns))
    if options.gate_attempts:
        for g in groups:
            if g["n"] + g.get("withheld", 0) != g["attempts"] or (g["n"] and g["p95_ms"] >= options.under_ms):
                print(f"Missed the outcome or latency target for {g['route']} / {g['condition']}", file=sys.stderr)
                return 1
    if options.gate_p95:
        start, end = options.gate_p95
        key = f"{start} -> {end}"
        if not runs or any(len(durations_ms(group, start, end, options.reset_at)) != 1 for group in runs):
            print(f"Expected one {key} sample per run", file=sys.stderr)
            return 1
        if not results[key]["p95_ms"] < options.under_ms:
            print(f"{key} p95 missed the {options.under_ms:g} ms target", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
