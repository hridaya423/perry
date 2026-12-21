#!/usr/bin/env python3
"""Stdlib unittest for latency-report.py pairing and percentile math."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import importlib.util
import unittest
import tempfile
import json
from datetime import datetime, timedelta, timezone
from pathlib import Path


def _load_module():
    spec = importlib.util.spec_from_file_location(
        "latency_report",
        Path(__file__).with_name("latency-report.py"),
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


REPORT = _load_module()


def ts(offset_ms: int) -> str:
    base = datetime(2026, 1, 1, tzinfo=timezone.utc)
    return (base + timedelta(milliseconds=offset_ms)).isoformat()


def markers(*entries):
    return [(REPORT.parse_timestamp(ts(t)), name) for name, t in entries]


class PairingTests(unittest.TestCase):
    def test_uptime_preserves_submillisecond_latency_when_wall_clock_reverses(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "events"
            path.write_text("\n".join(json.dumps(dict(name=name, captured_at=ts(t), uptime_ns=ns))
                                      for name, t, ns in [("start", 5, 10000), ("end", 0, 135000)]))
            self.assertEqual(REPORT.durations_ms(REPORT.load_markers(path)[0], "start", "end"), [0.125])

    def test_overlapping_runs_and_out_of_order_writes(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "events"
            path.write_text("\n".join(json.dumps(dict(run_id=run, name=name, captured_at=ts(t)))
                                      for run, name, t in [("a", "end", 30), ("b", "start", 20), ("a", "start", 0)]))
            groups = REPORT.load_markers(path)
            self.assertEqual([d for group in groups for d in REPORT.durations_ms(group, "start", "end")], [30])

    def test_prediction_before_release_cannot_pair_with_the_previous_turn(self):
        events = markers(("release", 10), ("hold", 90), ("flush", 110), ("release", 140))
        self.assertEqual(REPORT.durations_ms(events, "release", "flush", reset="hold"), [])

    def test_end_pairs_with_most_recent_start(self):
        marks = markers(
            ("invoke.keydown", 0),
            ("invoke.keydown", 100),
            ("panel.visible", 150),
        )
        self.assertEqual(
            REPORT.durations_ms(marks, "invoke.keydown", "panel.visible"), [50.0]
        )

    def test_start_is_consumed_by_first_end(self):
        marks = markers(
            ("invoke.keydown", 0),
            ("panel.visible", 50),
            ("panel.visible", 90),
        )
        self.assertEqual(
            REPORT.durations_ms(marks, "invoke.keydown", "panel.visible"), [50.0]
        )

    def test_end_without_start_is_ignored(self):
        marks = markers(("panel.visible", 10), ("invoke.keydown", 20))
        self.assertEqual(
            REPORT.durations_ms(marks, "invoke.keydown", "panel.visible"), []
        )

    def test_multiple_pairs(self):
        marks = markers(
            ("a", 0), ("b", 40), ("a", 100), ("b", 300),
        )
        self.assertEqual(REPORT.durations_ms(marks, "a", "b"), [40.0, 200.0])


class PercentileTests(unittest.TestCase):
    def test_empty(self):
        self.assertIsNone(REPORT.percentile([], 50))

    def test_single(self):
        self.assertEqual(REPORT.percentile([7.0], 95), 7.0)

    def test_interpolated(self):
        values = [float(v) for v in range(10, 110, 10)]
        self.assertAlmostEqual(REPORT.percentile(values, 50), 55.0)
        self.assertAlmostEqual(REPORT.percentile(values, 95), 95.5)
        self.assertAlmostEqual(REPORT.percentile(values, 0), 10.0)
        self.assertAlmostEqual(REPORT.percentile(values, 100), 100.0)


class SummarizeTests(unittest.TestCase):
    def test_gate_requires_one_complete_pair_per_run_and_strict_p95(self):
        with tempfile.TemporaryDirectory() as directory, redirect_stderr(StringIO()), redirect_stdout(StringIO()):
            path = Path(directory) / "markers"
            args = [str(path), "--pair", "text:verified", "--under-ms", "50", "--gate-p95", "text:verified"]

            def run(*durations):
                rows = []
                for index, ms in enumerate(durations):
                    rows.append(dict(run_id=index, name="text", captured_at=ts(0)))
                    if ms is not None:
                        rows.append(dict(run_id=index, name="verified", captured_at=ts(ms)))
                path.write_text("\n".join(map(json.dumps, rows)))
                return REPORT.main(args)

            self.assertEqual(run(42, 49), 0)
            self.assertEqual(run(50), 1)
            self.assertEqual(run(30, None), 1)
            self.assertEqual(run(), 1)

    def test_budget_uses_unrounded_samples_and_excludes_the_boundary(self):
        self.assertEqual(REPORT.summarize([49.999, 50, 50.001], 50)["under_count"], 1)

    def test_fields(self):
        stats = REPORT.summarize([10.0, 20.0, 30.0])
        self.assertEqual(stats["n"], 3)
        self.assertAlmostEqual(stats["p50_ms"], 20.0)
        self.assertAlmostEqual(stats["p95_ms"], 29.0)
        self.assertEqual(stats["max_ms"], 30.0)


if __name__ == "__main__":
    unittest.main()
