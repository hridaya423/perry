#!/usr/bin/env python3
"""Port of scripts/lab/control-drill.py: press Pause or Stop on a real run and check what Perry did.

Usage (inside session.sh): control-drill.py {pause-early,stop-mid} {foreground,routine} [--reps 3]

Both paths type three words into a mousepad document, one action each, so the file shows which
actions really ran. The foreground path is the agent loop driven by the scripted model's ui.type
calls; the routine path runs a saved routine through the routine supervisor.

pause-early  presses Pause as soon as the run is visible, before any action. Passes if nothing is
             typed and no step is recorded while paused, and every word lands after Resume.
stop-mid     presses Stop right after the first action. Passes if the report says stopped, nothing
             is typed after the Stop, and every typed word has a recorded step.
"""

from __future__ import annotations

import argparse
import json
import time
import uuid

from lablib import RUN, Lab, guarded
from lab_state import execution_phase, session_kind

WORDS = ["cedar", "pine", "oak"]
GOAL = "Do this for me: type cedar, pine and oak into the notes, one word at a time."


def foreground_script(delay_ms: int) -> list[dict]:
    script = [{"tool": "ui.type", "input": {"text": f"{word} "}, "delay_ms": delay_ms} for word in WORDS]
    return script + [{"text": "Typed cedar, pine and oak."}]


def seed_routine() -> str:
    routine_id = str(uuid.uuid4()).upper()
    steps = []
    for index, word in enumerate(WORDS):
        if index:
            steps.append({"requiresHuman": False, "summary": "Wait", "action": {"wait": {"milliseconds": 1500}}})
        steps.append({"requiresHuman": False, "summary": f"Type {word}", "action": {"typeText": {"_0": {"literal": {"_0": f"{word} "}}}}})
    routine = {"schemaVersion": 1, "id": routine_id, "name": "Type three trees", "appBundleIDs": ["org.xfce.mousepad"],
               "steps": steps, "revision": 1, "provenance": "tested", "verifiedRuns": 1, "createdAt": time.time() - 978307200, "parameters": []}
    folder = RUN / "data/Perry/Routines"
    folder.mkdir(parents=True, exist_ok=True)
    (folder / f"{routine_id}.json").write_text(json.dumps(routine))
    return routine_id


def typed(text: str) -> list[str]:
    return [word for word in text.split() if word in WORDS]


def steps(state: dict) -> list[dict]:
    return (state.get("activity") or {}).get("steps", [])


def report(state: dict) -> dict | None:
    view = (state.get("session") or {}).get("state", {})
    return view if view.get("kind") == "reporting" else None


def start(lab: Lab, path: str, delay_ms: int) -> float:
    lab.reset()
    if path == "foreground":
        lab.launch(script=foreground_script(delay_ms), auto_approve=True)
    else:
        routine_id = seed_routine()
        lab.launch(auto_approve=True)
    lab.editor()
    time.sleep(1)
    if path == "foreground":
        return lab.task(GOAL)
    return lab.post({"type": "routine_run_library", "id": routine_id})


def running(state: dict) -> bool:
    return session_kind(state) == "executing" or (state.get("activity") or {}).get("phase") in ("starting", "working")


def pause_early(lab: Lab, path: str, args) -> dict:
    posted = start(lab, path, args.delay_ms)
    visible = lab.wait(running, 60)
    pressed = lab.post({"type": "task_pause"})
    paused = lab.wait(lambda s: execution_phase(s) == "paused" or (s.get("activity") or {}).get("phase") == "paused", 10)
    paused_at = time.time()
    lab.shot(f"{path}-pause-early-paused")
    time.sleep(args.hold)
    held = lab.state()
    text_while_paused = lab.editor_text()
    lab.focus_editor()
    lab.post({"type": "task_resume"})
    done = lab.wait(lambda s: report(s) is not None or session_kind(s) in ("idle", "failed"), args.timeout)
    lab.shot(f"{path}-pause-early-done")
    text_after = lab.editor_text()
    result = {
        "drill": "pause-early",
        "path": path,
        "run_visible": visible is not None,
        "pause_to_paused_s": round(paused_at - pressed, 2),
        "post_to_pause_s": round(pressed - posted, 2),
        "reached_paused": paused is not None,
        "typed_while_paused": typed(text_while_paused),
        "steps_while_paused": len(steps(held)),
        "typed_after_resume": typed(text_after),
        "report": (report(done or {}) or {}).get("outcome"),
        "summary": (report(done or {}) or {}).get("summary"),
    }
    result["passed"] = (paused is not None and not result["typed_while_paused"] and result["steps_while_paused"] == 0
                        and result["typed_after_resume"] == WORDS and result["report"] == "completed")
    lab.close_editor()
    lab.quit()
    return result


def stop_mid(lab: Lab, path: str, args) -> dict:
    start(lab, path, args.delay_ms)
    first = None
    deadline = time.time() + args.timeout
    while time.time() < deadline:
        state = lab.state()
        if steps(state):
            first = state
            break
        time.sleep(0.05)
    pressed = lab.post({"type": "task_stop"})
    done = lab.wait(lambda s: report(s) is not None or session_kind(s) in ("idle", "failed"), 60)
    stopped_at = time.time()
    lab.shot(f"{path}-stop-mid-report")
    time.sleep(args.delay_ms / 1000 * 2 + 1)
    final = lab.state()
    text = lab.editor_text()
    recorded = steps(final) or steps(done or {})
    result = {
        "drill": "stop-mid",
        "path": path,
        "first_step_seen": first is not None,
        "stop_to_report_s": round(stopped_at - pressed, 2),
        "typed": typed(text),
        "recorded_steps": [step["summary"] for step in recorded],
        "report": (report(done or {}) or {}).get("outcome"),
        "summary": (report(done or {}) or {}).get("summary"),
    }
    result["passed"] = (first is not None and result["report"] == "stopped" and len(result["typed"]) < len(WORDS)
                        and len(result["recorded_steps"]) >= len(result["typed"]))
    lab.close_editor()
    lab.quit()
    return result


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("drill", choices=["pause-early", "stop-mid"])
    parser.add_argument("path", choices=["foreground", "routine"])
    parser.add_argument("--reps", type=int, default=3)
    parser.add_argument("--hold", type=float, default=6)
    parser.add_argument("--delay-ms", type=int, default=1500)
    parser.add_argument("--timeout", type=int, default=90)
    args = parser.parse_args()
    lab = Lab(f"control-{args.drill}-{args.path}")
    run = pause_early if args.drill == "pause-early" else stop_mid
    def drill() -> int:
        for _ in range(args.reps):
            lab.record(run(lab, args.path, args))
        return 0

    guarded(drill)


if __name__ == "__main__":
    main()
