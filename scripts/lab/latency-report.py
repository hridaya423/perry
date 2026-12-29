#!/usr/bin/env python3
"""Summarize Perry lab latency marks.

Reads a markers JSONL (PerformanceSampleLog's ``*.markers.jsonl`` rows:
``{"name": ..., "captured_at": <ISO8601>}``), pairs each ``end`` marker with the
most recent preceding unconsumed ``start`` marker, and prints n/p50/p95/max in
milliseconds per pair.

Usage: latency-report.py <markers.jsonl> [--pair start:end ...] [--json]
"""

from __future__ import annotations

import argparse
import json
import sys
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
    ("talk.keyup", "talk.speak.audible"),
    ("voice.last_buffer", "voice.released"),
    ("voice.released", "voice.audio_end"),
    ("voice.audio_end", "voice.transcript"),
    ("voice.released", "voice.transcript"),
    ("voice.last_buffer", "voice.transcript"),
    ("voice.transcript", "voice.context"),
    ("voice.context", "voice.routed"),
    ("voice.routed", "plan.begin"),
    ("plan.begin", "plan.dispatched"),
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


def load_markers(path: Path) -> list[list[tuple[datetime | int, str]]]:
    runs = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line:
            continue
        row = json.loads(line)
        markers = runs.setdefault(row.get("run_id"), [])
        markers.append(row)
    groups = []
    for rows in runs.values():
        monotonic = all("uptime_ns" in row for row in rows)
        entries = [(row["uptime_ns"] if monotonic else parse_timestamp(row["captured_at"]), str(row["name"]))
                   for row in rows]
        groups.append(sorted(entries, key=lambda entry: entry[0]))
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
    if len(ordered) == 1:
        return ordered[0]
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
    parser.add_argument("--json", action="store_true", help="emit JSON")
    options = parser.parse_args(argv)

    if not options.markers.is_file():
        print(f"latency-report: no such file: {options.markers}", file=sys.stderr)
        return 2
    pairs = options.pair or DEFAULT_PAIRS
    if options.gate_p95 and (options.under_ms is None or options.gate_p95 not in pairs):
        parser.error("--gate-p95 needs --under-ms and a measured pair")
    runs = load_markers(options.markers)
    if options.require_marker:
        runs = [group for group in runs if any(name == options.require_marker for _, name in group)]
    results = {
        f"{start} -> {end}": summarize([ms for group in runs for ms in durations_ms(group, start, end, options.reset_at)], options.under_ms)
        for start, end in pairs
    }

    if options.json:
        print(json.dumps(results, indent=2, sort_keys=True))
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
    if options.gate_p95:
        start, end = options.gate_p95
        key = f"{start} -> {end}"
        if not runs or any(len(durations_ms(group, start, end)) != 1 for group in runs):
            print(f"Expected one {key} sample per run", file=sys.stderr)
            return 1
        if not results[key]["p95_ms"] < options.under_ms:
            print(f"{key} p95 missed the {options.under_ms:g} ms target", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
