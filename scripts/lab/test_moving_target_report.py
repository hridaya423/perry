#!/usr/bin/env python3
"""Stdlib unittest for moving-target-report.py scoring on a hand-built log."""

import contextlib
import importlib.util
import io
import json
import math
import tempfile
import unittest
from pathlib import Path

MS = 1_000_000


def _load():
    spec = importlib.util.spec_from_file_location("moving_target_report", Path(__file__).with_name("moving-target-report.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


REPORT = _load()


def shown(target_id, drawn, presented, x=100, y=100, side=50, refresh=8.3):
    rows = [{"e": "shown", "id": target_id, "x": x, "y": y, "s": side, "drawn_ns": drawn * MS}]
    if presented is not None:
        mark = {"e": "presented", "id": target_id, "presented_ns": presented * MS}
        if refresh is not None:
            mark["refresh_ms"] = refresh
        rows.append(mark)
    return rows


def hit(target_id, at, posted):
    return {"e": "hit", "id": target_id, "x": 120, "y": 120, "t_ns": at * MS, "event_ns": posted * MS}


def write(path, rows):
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))


class ScoreTests(unittest.TestCase):
    def build(self, directory, fixture, harness, label="base", config="attended-overlay"):
        write(directory / "run-00.fixture.jsonl", fixture)
        write(directory / "run-00.harness.jsonl", harness)
        (directory / "meta.json").write_text(json.dumps({
            "label": label, "loop": "chain", "seconds": 5, "timeout_ms": 2000, "side": 50, "decoys": 0, "pause": "0-0",
            "runs": [{"run": 0, "config": config, "fixture_log": "run-00.fixture.jsonl", "harness_log": "run-00.harness.jsonl"}],
        }))

    def scenario(self):
        fixture = [{"e": "go", "t_ns": 0}]
        fixture += shown(1, 0, 5) + [hit(1, 905, 890)]
        fixture += shown(2, 910, 915) + [hit(2, 1415, 1400)]
        fixture += shown(3, 1420, 1425, x=400, y=300)
        fixture += [{"e": "miss", "id": 3, "x": 120, "y": 120, "t_ns": 1500 * MS, "event_ns": 1499 * MS, "blank": False}]
        fixture += [{"e": "miss", "id": 3, "x": 700, "y": 500, "t_ns": 1600 * MS, "event_ns": 1599 * MS, "blank": False}]
        fixture += [hit(3, 2025, 2010)]
        fixture += shown(4, 2030, 2035)
        harness = [
            {"e": "observe", "start_ns": 0, "end_ns": 300 * MS, "error": False, "image": True},
            {"e": "detect", "start_ns": 300 * MS, "end_ns": 310 * MS, "found": True},
            {"e": "click", "start_ns": 1000 * MS, "end_ns": 1500 * MS, "x": 1, "y": 1, "error": False},
            {"e": "click", "start_ns": 3000 * MS, "end_ns": 3500 * MS, "x": 1, "y": 1, "error": False},
            {"e": "end", "t_ns": 5000 * MS},
        ]
        return fixture, harness

    def test_scores_hits_errors_timeouts_and_cold_apart(self):
        with tempfile.TemporaryDirectory() as raw:
            directory = Path(raw)
            fixture, harness = self.scenario()
            self.build(directory, fixture, harness)
            _, results, skipped = REPORT.load(directory)
            self.assertEqual(skipped, [])
            runs, summary = results["base:attended-overlay"]
            self.assertEqual(summary["counts"], {"ok": 2, "late": 0, "timeout": 1})
            self.assertEqual(summary["errors"], {"miss": 1, "duplicate": 1, "blank": 0, "stray": 0})
            self.assertEqual(summary["latency_ms"]["n"], 3)
            self.assertEqual(summary["latency_ms"]["p50"], 600)
            self.assertEqual(summary["latency_ms"]["p95"], 2000)
            self.assertAlmostEqual(summary["accuracy"], 2 / 5)
            self.assertEqual(summary["cold_ms"], [900])
            self.assertEqual(summary["dropped"], 1)
            second = next(t for t in runs[0]["targets"] if t["id"] == 2)
            self.assertEqual(second["ms"], 500)
            self.assertEqual(second["before_dispatch_ms"], 85)
            self.assertEqual(second["tool_to_accept_ms"], 415)
            self.assertEqual(second["after_accept_ms"], 85)
            self.assertEqual(second["post_to_accept_ms"], 15)

    def test_target_inside_the_timeout_when_the_run_ends_is_left_out(self):
        with tempfile.TemporaryDirectory() as raw:
            directory = Path(raw)
            fixture = [{"e": "go", "t_ns": 0}] + shown(1, 0, 5) + [hit(1, 100, 90)] + shown(2, 110, 115)
            harness = [{"e": "end", "t_ns": 1500 * MS}]
            self.build(directory, fixture, harness)
            _, results, _ = REPORT.load(directory)
            _, summary = results["base:attended-overlay"]
            self.assertEqual(summary["targets"], 0)
            self.assertEqual(summary["counts"]["timeout"], 0)

    def test_late_hit_is_scored_at_the_timeout(self):
        with tempfile.TemporaryDirectory() as raw:
            directory = Path(raw)
            fixture = [{"e": "go", "t_ns": 0}] + shown(1, 0, 0) + [hit(1, 50, 40)] + shown(2, 60, None) + [hit(2, 2560, 2550)]
            self.build(directory, fixture, [{"e": "end", "t_ns": 4000 * MS}])
            _, results, _ = REPORT.load(directory)
            _, summary = results["base:attended-overlay"]
            self.assertEqual(summary["counts"], {"ok": 0, "late": 1, "timeout": 0})
            self.assertEqual(summary["latency_ms"]["p50"], 2000)
            self.assertEqual(summary["visible_from_drawn"], 1)

    def test_missing_or_implausible_post_stamp_is_left_out_not_scored_as_uptime(self):
        with tempfile.TemporaryDirectory() as raw:
            directory = Path(raw)
            fixture = [{"e": "go", "t_ns": 0}] + shown(1, 0, 5) + [hit(1, 100, 90)]
            fixture += shown(2, 110, 115) + [hit(2, 500, 0)]
            fixture += shown(3, 510, 515) + [{"e": "hit", "id": 3, "x": 120, "y": 120, "t_ns": 900 * MS}]
            fixture += shown(4, 910, 915) + [hit(4, 1300, 1400)]
            fixture += shown(5, 1310, 1315) + [hit(5, 1700, 1690)]
            fixture += shown(6, 1710, 1715) + [hit(6, 44_000_000 * 1000, 44_000_000 * 1000 - 5000)]
            self.build(directory, fixture, [{"e": "end", "t_ns": 44_100_000 * 1000 * MS}])
            _, results, _ = REPORT.load(directory)
            runs, summary = results["base:attended-overlay"]
            by_id = {t["id"]: t for t in runs[0]["targets"]}
            for target_id in (2, 3, 4):
                self.assertNotIn("post_to_accept_ms", by_id[target_id])
                self.assertTrue(by_id[target_id]["no_post_stamp"])
            self.assertEqual(by_id[5]["post_to_accept_ms"], 10)
            self.assertNotIn("post_to_accept_ms", by_id[6])
            self.assertEqual(summary["segments"]["post_to_accept_ms"]["n"], 1)
            self.assertEqual(summary["segments"]["post_to_accept_ms"]["p50"], 10)
            self.assertEqual(summary["no_post_stamp"], 4)

    def test_report_says_so_when_no_hit_has_a_post_stamp(self):
        with tempfile.TemporaryDirectory() as raw:
            directory = Path(raw)
            fixture = [{"e": "go", "t_ns": 0}] + shown(1, 0, 5) + [hit(1, 100, 90)]
            fixture += shown(2, 110, 115) + [hit(2, 500, 0)]
            self.build(directory, fixture, [{"e": "end", "t_ns": 4000 * MS}])
            meta, results, skipped = REPORT.load(directory)
            text = REPORT.render(meta, results, skipped)
            self.assertNotIn("p50=44", text)
            self.assertRegex(text, r"event posted -> accepted\s+unavailable: no usable event timestamp on 1 of 1 hits")

    def test_gate_and_ten_x_goal(self):
        fast = {"latency_ms": {"n": 5, "p50": 40.0, "p95": 90.0}, "accuracy": 1.0}
        slow = {"latency_ms": {"n": 5, "p50": 800.0, "p95": 1200.0}, "accuracy": 0.99}
        self.assertTrue(REPORT.gate(fast))
        self.assertFalse(REPORT.gate(slow))
        verdict = REPORT.goal(fast, slow)
        self.assertEqual(verdict["p50_ratio"], 20)
        self.assertFalse(REPORT.goal(fast, {"latency_ms": {"n": 5, "p50": 300.0, "p95": 900.0}, "accuracy": 1.0})["met"])
        self.assertTrue(verdict["met"])

    def test_nearest_rank_percentile(self):
        self.assertEqual(REPORT.percentile(list(range(1, 101)), 0.95), 95)
        self.assertEqual(REPORT.percentile([7], 0.95), 7)


def stream(targets=667, spacing=90, latency=10, refresh=8.3, cold=None, negatives=(), misses=0, strays=0, presented=True):
    """One 60 s run: a target every `spacing` ms, each hit `latency` ms after it was presented."""
    fixture = [{"e": "go", "t_ns": 0}]
    for index in range(targets):
        target = index + 1
        visible = index * spacing + 2
        delay = cold if cold is not None and index == 0 else latency
        if target in negatives:
            delay = -5
        fixture += shown(target, index * spacing, visible if presented else None, refresh=refresh)
        fixture.append(hit(target, visible + delay, visible + delay - 1))
        if index < misses:
            fixture.append({"e": "miss", "id": target, "x": 700, "y": 500, "t_ns": (visible + 3) * MS, "blank": False})
        if index < strays:
            fixture.append({"e": "other", "kind": "right", "x": 1, "y": 1, "t_ns": (visible + 4) * MS})
    return fixture, [{"e": "end", "t_ns": 60_100 * MS}]


def runs_of(count=10, **kwargs):
    fixture, harness = stream(**kwargs)
    return [{"fixture": fixture, "harness": harness} for _ in range(count)]


class ReactionGateTests(unittest.TestCase):
    def bench(self, runs, config="reaction", timeout_ms=2000):
        self.directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        entries = []
        for number, spec in enumerate(runs):
            stem = f"run-{number:02d}"
            if not spec.get("missing"):
                write(self.directory / f"{stem}.fixture.jsonl", spec["fixture"])
                write(self.directory / f"{stem}.harness.jsonl", spec["harness"])
            entries.append({"run": number, "config": config, "status": spec.get("status", "ok"),
                            "fixture_log": f"{stem}.fixture.jsonl", "harness_log": f"{stem}.harness.jsonl"})
        (self.directory / "meta.json").write_text(json.dumps({
            "label": "rx", "loop": "chain", "seconds": 60, "timeout_ms": timeout_ms, "configs": [config], "runs": entries,
        }))
        return self.directory

    def verdict(self, runs, **kwargs):
        meta, results, _ = REPORT.load(self.bench(runs, **kwargs), strict=True)
        return REPORT.reaction_gate(meta, results)["rx:reaction"], results

    def run_cli(self, directory, *flags):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = REPORT.main([str(directory), *flags])
        return code, out.getvalue()

    def assertFails(self, runs, fragment, **kwargs):
        verdict, _ = self.verdict(runs, **kwargs)
        self.assertFalse(verdict["pass"], verdict["reasons"])
        self.assertTrue(any(fragment in reason for reason in verdict["reasons"]), verdict["reasons"])
        return verdict

    def test_ten_clean_minutes_pass_and_cold_counts_everywhere(self):
        verdict, _ = self.verdict(runs_of(cold=30))
        self.assertTrue(verdict["pass"], verdict["reasons"])
        m = verdict["metrics"]
        self.assertAlmostEqual(m["p50_ms"], 18.3)
        self.assertAlmostEqual(m["measured_p50_ms"], 10)
        self.assertEqual(m["correct"], 6670)
        self.assertEqual(m["cold_ms"], [30.0] * 10)
        self.assertAlmostEqual(m["per_minute"], 6670 * 60 / (10 * 60.1), places=3)

    def test_slow_cold_target_is_in_the_latency_samples_and_the_rate(self):
        verdict, _ = self.verdict(runs_of(cold=1500))
        self.assertAlmostEqual(verdict["metrics"]["max_ms"], 1508.3)
        self.assertEqual(verdict["metrics"]["correct"], 6670)

    def test_one_refresh_is_added_before_the_limits(self):
        slow_p95 = self.assertFails(runs_of(latency=45), "p95")
        self.assertAlmostEqual(slow_p95["metrics"]["measured_p95_ms"], 45)
        self.assertAlmostEqual(slow_p95["metrics"]["p95_ms"], 53.3)
        self.assertFails(runs_of(latency=25), "p50")
        verdict, results = self.verdict(runs_of(latency=45))
        self.assertTrue(REPORT.gate(REPORT.aggregate(results["rx:reaction"][0], 2000)))

    def test_negative_raw_latency_scores_the_timeout_not_zero(self):
        verdict, _ = self.verdict(runs_of(negatives={5}))
        self.assertTrue(verdict["pass"], verdict["reasons"])
        m = verdict["metrics"]
        self.assertEqual(m["anomalies"], 10)
        self.assertEqual(m["max_ms"], 2000)
        self.assertAlmostEqual(m["measured_p50_ms"], 10)
        _, results = self.verdict(runs_of(negatives=set(range(10, 677, 10))))
        clamped = REPORT.aggregate(results["rx:reaction"][0], 2000)
        self.assertTrue(REPORT.gate(clamped))
        self.assertEqual(clamped["latency_ms"]["p95"], 10)
        self.assertFails(runs_of(negatives=set(range(10, 677, 10))), "p95")

    def test_dropped_clicks_and_tool_errors_reject_the_run(self):
        runs = runs_of()
        runs[3]["harness"] = [{"e": "click", "start_ns": 61_000 * MS, "end_ns": 61_050 * MS, "error": False}] + runs[3]["harness"]
        verdict = self.assertFails(runs, "run 3: 1 dropped click(s)")
        self.assertEqual(verdict["runs_valid"], 9)
        runs = runs_of()
        runs[0]["harness"] = [{"e": "click", "start_ns": 1_000 * MS, "end_ns": 1_050 * MS, "error": True}] + runs[0]["harness"]
        self.assertFails(runs, "run 0: 1 tool error(s)")

    def test_wrong_inputs_count_against_accuracy(self):
        self.assertFails(runs_of(misses=10), "accuracy")
        self.assertFails(runs_of(strays=10), "accuracy")
        verdict, _ = self.verdict(runs_of(misses=2))
        self.assertTrue(verdict["pass"], verdict["reasons"])

    def test_rate_is_per_wall_minute(self):
        self.assertFails(runs_of(targets=400, spacing=150), "correct/min")

    def test_invalid_or_missing_runs_fail_the_configuration(self):
        runs = runs_of()
        runs[1]["status"] = "aborted: no window"
        runs[2]["missing"] = True
        runs[4]["harness"] = []
        runs[5] = {"fixture": stream(targets=300)[0], "harness": [{"e": "end", "t_ns": 27_100 * MS}]}
        verdict, _ = self.verdict(runs)
        text = " | ".join(verdict["reasons"])
        for expected in ("run 1: status is 'aborted: no window'", "1 listed run(s) have no usable logs",
                         "run 4: fixture go row or harness end row missing", "run 5: wall time 27.1 s is under 60 s"):
            self.assertIn(expected, text)
        self.assertFalse(verdict["pass"])
        self.assertFails(runs_of(count=9), "9 run(s) listed")

    def test_missing_or_absurd_refresh_and_presentation_stamps_reject(self):
        self.assertFails(runs_of(refresh=None), "refresh_ms missing")
        self.assertFails(runs_of(refresh=0.0001), "refresh_ms missing or outside")
        self.assertFails(runs_of(refresh=float("nan")), "refresh_ms missing or outside")
        self.assertFails(runs_of(presented=False), "no presented timestamp")

    def test_malformed_logs_and_meta_reject_instead_of_raising(self):
        runs = runs_of()
        runs[0]["fixture"] = runs[0]["fixture"][:-1] + [{"e": "hit", "id": 667}]
        self.assertFails(runs, "no usable logs")
        runs = runs_of()
        runs[0]["fixture"] = [r for r in runs[0]["fixture"] if r["e"] != "hit"] + [{"e": "hit", "id": 1, "t_ns": float("nan")}]
        self.assertFails(runs, "non-finite latency")
        directory = self.bench(runs_of())
        (directory / "run-00.harness.jsonl").write_text('{"e": "end", "t_ns": 6\n')
        code, output = self.run_cli(directory, "--reaction-gate")
        self.assertEqual(code, 1)
        self.assertIn("FAIL", output)
        (directory / "meta.json").write_text("{")
        code, output = self.run_cli(directory, "--reaction-gate")
        self.assertEqual(code, 1)
        self.assertIn("unreadable", output)

    def test_presented_before_drawn_rejects_and_drawn_distribution_is_reported(self):
        verdict, _ = self.verdict(runs_of(cold=30))
        d = verdict["metrics"]["drawn_to_accepted_ms"]
        self.assertEqual((d["n"], d["p50"], d["max"]), (6670, 12, 32))
        runs = runs_of()
        fixture = stream()[0]
        index = next(i for i, r in enumerate(fixture) if r["e"] == "presented" and r["id"] == 7)
        fixture[index] = dict(fixture[index], presented_ns=fixture[index - 1]["drawn_ns"] - MS)
        runs[2]["fixture"] = fixture
        verdict = self.assertFails(runs, "run 2: 1 target(s) have presented_ns earlier than drawn_ns")
        self.assertEqual(verdict["runs_valid"], 9)
        meta, results, skipped = REPORT.load(self.directory, strict=True)
        self.assertIn("drawn -> accepted", REPORT.render_reaction(REPORT.reaction_gate(meta, results)))

    def test_zero_denominators_return_none(self):
        self.assertIsNone(REPORT.safe_ratio(1, 0))
        self.assertIsNone(REPORT.safe_ratio(1, 1e-12))
        self.assertIsNone(REPORT.safe_ratio(1, math.nan))
        self.assertEqual(REPORT.safe_ratio(6, 3), 2)
        base = {"latency_ms": {"n": 1, "p50": 300.0, "p95": 400.0}, "accuracy": 1.0}
        instant = {"latency_ms": {"n": 1, "p50": 0.0, "p95": 0.0}, "accuracy": 1.0}
        self.assertFalse(REPORT.goal(instant, base)["met"])

    def test_cli_keeps_the_original_gate_and_adds_the_strict_one(self):
        directory = self.bench(runs_of(latency=45))
        self.assertEqual(self.run_cli(directory, "--gate")[0], 0)
        code, output = self.run_cli(directory, "--reaction-gate", "--json", str(directory / "out.json"))
        self.assertEqual(code, 1)
        self.assertRegex(output, r"== rx:reaction: FAIL")
        self.assertFalse(json.loads((directory / "out.json").read_text())["reaction_gate"]["rx:reaction"]["pass"])
        directory = self.bench(runs_of())
        self.assertEqual(self.run_cli(directory, "--reaction-gate")[0], 0)


if __name__ == "__main__":
    unittest.main()
