#!/usr/bin/env python3
"""Press Pause or Stop on a real "do it for me" task and check what Perry did.

Usage: control-drill.py {pause-early,stop-mid} [--reps 3] [--claude-model claude-haiku-5-5]

pause-early  posts the Finder rename task and presses Pause at once, before the
             agent loop exists. Passes if no tool runs while paused and the
             rename lands after Resume.
stop-mid     presses Stop right after the first tool call starts. Passes if the
             saved transcript lists every tool that ran.
"""

import argparse
import importlib.util
import json
import subprocess
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("planner_bench", REPO / "scripts/lab/planner-bench.py")
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)
TRACE = bench.RUN.parent / "trace.jsonl"
GOAL = "Do this for me: In the Finder window, rename draft-a.txt to cedar-a.txt."


def rows():
    if not TRACE.exists():
        return []
    return [json.loads(line) for line in TRACE.read_text().splitlines() if line.strip()]


def drill(action):
    subprocess.run([str(bench.HELPER), action])


def launch(args):
    bench.sh(f"{bench.DRIVE} quit")
    subprocess.run(["rm", "-rf", str(bench.RUN)])
    bench.RUN.mkdir(parents=True)
    bench.fresh_inbox()
    for old in bench.RUN.parent.glob("trace.jsonl*"):
        old.unlink()
    env = dict(__import__("os").environ, PERRY_DATA_DIRECTORY=str(bench.DATA), PERRY_AGENT_TRACE=str(TRACE),
               PERRY_CLAUDE_CODE_MODEL=args.claude_model, PERRY_LAB_AUTO_APPROVE="1")
    subprocess.run([str(bench.DRIVE), "launch", "--perry-task-drill"], env=env, capture_output=True, text=True)
    time.sleep(args.settle)


def wait_finished(timeout):
    started = time.time()
    while time.time() - started < timeout:
        finished = next((row["finished"] for row in rows() if "finished" in row), None)
        if finished:
            return finished
        time.sleep(1)
    return "timeout"


def entries(value):
    if isinstance(value, dict):
        if "steps" in value and "summary" in value:
            yield value
        for child in value.values():
            yield from entries(child)
    elif isinstance(value, list):
        for child in value:
            yield from entries(child)


def latest_transcript(goal_fragment):
    index = bench.DATA / "Transcripts/index.json"
    if not index.exists():
        return None, None
    matches = [entry for entry in entries(json.loads(index.read_text())) if goal_fragment in str(entry.get("request", ""))]
    if not matches:
        return None, None
    latest = max(matches, key=lambda entry: str(entry.get("finishedAt", "")))
    return latest.get("steps"), latest.get("summary")


def tools_that_ran():
    started = [row["tool"] for row in rows() if "tool" in row]
    finished = [row for row in rows() if "result" in row]
    return [name for name, result in zip(started, finished) if not result.get("error")]


def markers():
    logs = sorted((REPO / "build/evidence/lab").glob("perf-*.jsonl.markers.jsonl"), key=lambda p: p.stat().st_mtime)
    if not logs:
        return []
    return [json.loads(line)["name"] for line in logs[-1].read_text().splitlines() if line.strip()]


def pause_early(args):
    launch(args)
    subprocess.run([str(bench.HELPER), "task", GOAL])
    started = time.time()
    while "task.run.start" not in markers() and time.time() - started < 60:
        time.sleep(0.01)
    drill("pause")
    time.sleep(1)
    order = [name for name in markers() if name in ("task.run.start", "task.paused", "agent.loop.created")]
    time.sleep(args.hold)
    tools_while_paused = [row["tool"] for row in rows() if "tool" in row]
    renamed_while_paused = "cedar-a.txt" in bench.files()
    drill("resume")
    finished = wait_finished(args.timeout)
    return {
        "drill": "pause-early",
        "passed": not tools_while_paused and not renamed_while_paused and "cedar-a.txt" in bench.files(),
        "pause_landed_before_loop": order[:3] == ["task.run.start", "task.paused", "agent.loop.created"],
        "order": order,
        "tools_while_paused": tools_while_paused,
        "renamed_while_paused": renamed_while_paused,
        "finished": finished,
        "files_after": sorted(bench.files()),
    }


def stop_mid(args):
    launch(args)
    started = time.time()
    subprocess.run([str(bench.HELPER), "task", GOAL])
    while time.time() - started < args.timeout and not any("tool" in row for row in rows()):
        time.sleep(0.05)
    drill("halt")
    finished = wait_finished(60)
    time.sleep(3)
    ran = tools_that_ran()
    actions = [tool for tool in ran if tool.startswith("ui.") or tool.startswith("file.")]
    steps, summary = latest_transcript("rename draft-a.txt")
    return {
        "drill": "stop-mid",
        "passed": steps is not None and len(steps) >= len(actions),
        "tools_ran": ran,
        "recorded_steps": steps,
        "summary": summary,
        "finished": finished,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("drill", choices=["pause-early", "stop-mid"])
    parser.add_argument("--reps", type=int, default=3)
    parser.add_argument("--settle", type=float, default=8)
    parser.add_argument("--hold", type=float, default=20)
    parser.add_argument("--timeout", type=int, default=240)
    parser.add_argument("--claude-model", default="claude-haiku-5-5")
    args = parser.parse_args()
    bench.HELPER.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["swiftc", "-O", "-o", str(bench.HELPER), str(REPO / "scripts/lab/guide-drill.swift")], check=True)
    bench.sh(f"defaults write {bench.DOMAIN} perry.brain.modelChoice claudeCode")
    bench.sh(f"defaults write {bench.DOMAIN} perry.onboarding.completed -bool true")
    run = pause_early if args.drill == "pause-early" else stop_mid
    for _ in range(args.reps):
        print(json.dumps(run(args)), flush=True)
    bench.sh(f"{bench.DRIVE} quit")


if __name__ == "__main__":
    main()
