"""Shared driver for Perry's lab drills: Linux inside session.sh, Windows in the desktop session
(win-session.sh), where perry-drive.ps1, notes.ps1 and win-input.ps1 stand in for the X11 tools."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import lab_state

WINDOWS = os.name == "nt"
HERE = Path(__file__).resolve().parent
ROOT = Path(os.environ.get("PERRY_LAB_ROOT", r"D:\perry-desktop\ui-lab" if WINDOWS else Path.home() / "perry-desktop/ui-lab"))
RUN = Path(os.environ.get("PERRY_LAB_RUN", ROOT / "run"))
STATE = RUN / "state.jsonl"
DEFAULTS = RUN / "roaming/Perry/defaults.json" if WINDOWS else RUN / "config/perry/defaults.json"
NOTES_TEXT = (720, 400)
NOTES_PASSWORD = (720, 605)
UNGUARDED_EVENTS = {"task_stop", "task_pause", "quit"}
if WINDOWS:
    os.environ["PERRY_LAB_DRIVER"] = str(os.getpid())
    sys.stdout.reconfigure(encoding="utf-8")
    os.environ["PYTHONUTF8"] = "1"


def powershell(script: Path, *args: str, env: dict | None = None) -> subprocess.CompletedProcess:
    """Output goes through files: Perry inherits the handles of the shell that starts it, and a pipe
    it holds would never reach end of file."""
    with tempfile.TemporaryFile("w+", encoding="utf-8", errors="replace") as out, \
            tempfile.TemporaryFile("w+", encoding="utf-8", errors="replace") as err:
        done = subprocess.run(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(script), *args],
                              env=env, stdout=out, stderr=err, stdin=subprocess.DEVNULL)
        out.seek(0)
        err.seek(0)
        return subprocess.CompletedProcess(done.args, done.returncode, out.read(), err.read())


class Lab:
    def __init__(self, name: str):
        self.name = name
        self.evidence = ROOT / "evidence" / name
        self.evidence.mkdir(parents=True, exist_ok=True)
        self.env = dict(os.environ, PERRY_LAB_EVIDENCE=str(self.evidence))
        self.editor_process: subprocess.Popen | None = None
        self.editor_file: Path | None = None

    def drive(self, *args: str, env: dict | None = None, check: bool = True) -> str:
        if WINDOWS:
            result = powershell(HERE / "perry-drive.ps1", *args, env=env or self.env)
        else:
            result = subprocess.run(["bash", str(HERE / "perry-drive.sh"), *args], env=env or self.env, capture_output=True, text=True)
        if check and result.returncode != 0:
            raise RuntimeError(f"perry-drive {' '.join(args)}: {(result.stdout + result.stderr).strip()}")
        return result.stdout.strip()

    def guard(self) -> None:
        if WINDOWS:
            self.drive("guard-step")

    def register(self, process: subprocess.Popen, name: str) -> None:
        if WINDOWS:
            self.drive("register", str(process.pid), name)

    def reset(self, first_run: bool = False) -> None:
        env = dict(self.env)
        if first_run:
            env["PERRY_LAB_FIRST_RUN"] = "1"
        self.drive("reset", env=env)

    def launch(self, script: list[dict] | None = None, auto_approve: bool = False, reply: str | None = None, extra: dict | None = None) -> int:
        env = dict(self.env, PERRY_SCRIPTED_MODEL="1")
        env.pop("PERRY_LAB_AUTO_APPROVE", None)
        if script is not None:
            path = RUN / "script.json"
            path.write_text(json.dumps(script))
            env["PERRY_SCRIPTED_SCRIPT"] = str(path)
        if auto_approve:
            env["PERRY_LAB_AUTO_APPROVE"] = "1"
        if reply:
            env["PERRY_SCRIPTED_REPLY"] = reply
        env.update(extra or {})
        output = self.drive("launch", env=env)
        return int(output.split("pid=")[-1] or 0)

    def post(self, event: dict) -> float:
        if event.get("type") not in UNGUARDED_EVENTS:
            self.guard()
        with (RUN / "control.jsonl").open("a") as control:
            control.write(json.dumps(event) + "\n")
        return time.time()

    def open_notch(self) -> None:
        self.drive("open")

    def quit(self) -> None:
        self.drive("quit", check=False)

    def shot(self, name: str) -> str:
        return self.drive("shot", name)

    def state(self) -> dict:
        return lab_state.latest(STATE)

    def wait(self, condition, seconds: float = 30) -> dict | None:
        return lab_state.wait(STATE, condition, seconds)

    def history(self, slice_name: str) -> list[tuple[float, dict]]:
        return lab_state.history(STATE, slice_name)

    def task(self, goal: str) -> float:
        self.post({"type": "composer_mode", "mode": "task"})
        time.sleep(0.2)
        return self.post({"type": "start_conversation", "text": goal})

    def editor(self, text: str = "") -> Path:
        self.editor_file = RUN / "notes.txt"
        self.editor_file.write_text(text, encoding="utf-8")
        if WINDOWS:
            self.editor_process = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "notes.ps1"),
                                                    str(self.editor_file), "Lab Notes"])
            self.register(self.editor_process, "notes")
            time.sleep(3)
            self.focus_editor()
            return self.editor_file
        self.editor_process = subprocess.Popen(["mousepad", str(self.editor_file)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(60):
            if self.xdotool("search", "--onlyvisible", "--class", "mousepad", check=False):
                break
            time.sleep(0.25)
        self.focus_editor()
        return self.editor_file

    def password_window(self) -> Path:
        self.editor_file = RUN / "secret-notes.txt"
        self.editor_file.write_text("")
        if WINDOWS:
            self.editor_process = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "notes.ps1"),
                                                    str(self.editor_file), "Sign in", "-Password"])
            self.register(self.editor_process, "notes")
            time.sleep(3)
            self.input("click", *map(str, NOTES_PASSWORD))
            time.sleep(0.5)
            return Path(str(self.editor_file) + ".password")
        self.editor_process = subprocess.Popen(["python3", str(HERE / "notes.py"), str(self.editor_file), "Sign in", "--password"],
                                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(60):
            if self.xdotool("search", "--onlyvisible", "--name", "^Sign in$", check=False):
                break
            time.sleep(0.25)
        self.xdotool("search", "--onlyvisible", "--name", "^Sign in$", "windowactivate", "--sync", check=False)
        time.sleep(0.5)
        return Path(str(self.editor_file) + ".password")

    def canvas_window(self) -> Path:
        self.editor_file = RUN / "order-form.txt"
        self.editor_file.write_text("Order 1042\n", encoding="utf-8")
        target = Path(str(self.editor_file) + ".canvas")
        target.unlink(missing_ok=True)
        self.editor_process = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "notes.ps1"),
                                                str(self.editor_file), "Order form", "-Canvas"])
        self.register(self.editor_process, "notes")
        time.sleep(3)
        return target

    def focus_editor(self) -> None:
        if WINDOWS:
            self.input("click", *map(str, NOTES_TEXT))
            time.sleep(0.3)
            return
        self.xdotool("search", "--onlyvisible", "--class", "mousepad", "windowactivate", "--sync", check=False)
        time.sleep(0.3)

    def editor_text(self) -> str:
        if WINDOWS:
            time.sleep(0.5)
            return self.editor_file.read_text(encoding="utf-8") if self.editor_file and self.editor_file.exists() else ""
        self.focus_editor()
        self.xdotool("key", "--clearmodifiers", "ctrl+s", check=False)
        time.sleep(1)
        return self.editor_file.read_text(encoding="utf-8") if self.editor_file else ""

    def close_editor(self) -> None:
        if self.editor_process:
            self.editor_process.terminate()
            try:
                self.editor_process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.editor_process.kill()
                self.editor_process.wait()
            self.editor_process = None

    @staticmethod
    def input(*args: str) -> str:
        result = powershell(HERE / "win-input.ps1", *args)
        if result.returncode != 0:
            raise RuntimeError(f"win-input {' '.join(args)}: {(result.stdout + result.stderr).strip()}")
        return result.stdout.strip()

    @staticmethod
    def xdotool(*args: str, check: bool = True) -> str:
        if WINDOWS:
            if args[:1] == ("mousemove",):
                Lab.input("click", args[1], args[2])
            elif args[:1] == ("key",):
                Lab.input("keys", *[{"Escape": "esc", "Return": "enter"}.get(key, key) for key in args[-1].split("+")])
            elif args[:1] in (("keydown",), ("keyup",)):
                keys = [{"ctrl": "lctrl", "alt": "lalt", "super": "lwin", "shift": "lshift"}.get(key, key) for key in args[-1].split("+")]
                Lab.input("down" if args[0] == "keydown" else "up", *(keys if args[0] == "keydown" else reversed(keys)))
            return ""
        result = subprocess.run(["xdotool", *args], capture_output=True, text=True)
        if check and result.returncode != 0:
            raise RuntimeError(f"xdotool {' '.join(args)}: {result.stderr.strip()}")
        return result.stdout.strip()

    def record(self, result: dict) -> dict:
        path = self.evidence / "results.jsonl"
        with path.open("a") as out:
            out.write(json.dumps(result) + "\n")
        print(json.dumps(result), flush=True)
        return result


def guarded(body) -> int:
    """Runs body() as one guarded lab run on Windows: refused while an earlier run's processes are
    alive, and always ended by win-cleanup.ps1, which stops every process the run started."""
    if not WINDOWS:
        return body()
    try:
        print(Lab("guard").drive("guard-start"), flush=True)
    except RuntimeError as error:
        print(error, flush=True)
        return 5
    try:
        return body()
    finally:
        done = powershell(HERE / "win-cleanup.ps1")
        print(done.stdout.strip(), flush=True)
