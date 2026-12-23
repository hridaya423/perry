"""Reads the state log a debug Perry writes to PERRY_LAB_STATE_LOG.

Each line is {"t": seconds, "update": {"revision", "slice", "value"}}. `latest` folds them
into the newest value per slice; `wait` polls until an expression over that dict is true.
Usage: lab_state.py wait <state.jsonl> <python expression over s> [seconds]
"""

from __future__ import annotations

import json
import sys
import time
from pathlib import Path


def rows(path: Path) -> list[dict]:
    if not path.exists():
        return []
    out = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        try:
            out.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    return out


def latest(path: Path) -> dict:
    state: dict = {}
    for row in rows(path):
        update = row["update"]
        state[update["slice"]] = update["value"]
    return state


def history(path: Path, slice_name: str) -> list[tuple[float, dict]]:
    return [(row["t"], row["update"]["value"]) for row in rows(path) if row["update"]["slice"] == slice_name]


def session_kind(state: dict) -> str | None:
    return (state.get("session") or {}).get("state", {}).get("kind")


def execution_phase(state: dict) -> str | None:
    view = (state.get("session") or {}).get("state", {})
    return view.get("phase") if view.get("kind") == "executing" else None


def cards(state: dict, kind: str) -> list[dict]:
    return [entry for entry in (state.get("notch") or {}).get("entries", []) if entry.get("card", {}).get("kind") == kind]


def wait(path: Path, condition, seconds: float = 30, interval: float = 0.05) -> dict | None:
    deadline = time.time() + seconds
    while time.time() < deadline:
        state = latest(path)
        try:
            if condition(state):
                return state
        except (KeyError, TypeError, IndexError, AttributeError):
            pass
        time.sleep(interval)
    return None


def main() -> int:
    if len(sys.argv) < 4 or sys.argv[1] != "wait":
        print(__doc__, file=sys.stderr)
        return 2
    path, expression = Path(sys.argv[2]), sys.argv[3]
    seconds = float(sys.argv[4]) if len(sys.argv) > 4 else 30
    names = {"session_kind": session_kind, "execution_phase": execution_phase, "cards": cards}
    state = wait(path, lambda s: eval(expression, names, {"s": s}), seconds)
    if state is None:
        print(f"timed out after {seconds:.0f} s waiting for {expression}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
