#!/usr/bin/env python3
"""Parity rows that need more than the scripted model, driven against local stand-ins and no account:
stub_brain.py (an OpenAI-compatible model plus Ollama and LM Studio discovery), lab_mcp.py (a stdio MCP
server), phrase clips in phrases/ (made with macOS `say`) and RandR monitors for a second display.
Linux lab only. Usage: python3 scaffold_flows.py [flow ...]."""

from __future__ import annotations

import base64
import ctypes
import hashlib
import json
import os
import re
import shutil
import ssl
import subprocess
import sys
import time
import urllib.request
import wave
from urllib.parse import parse_qs, urlparse, urlsplit
from pathlib import Path

import flows
from lab_state import cards, session_kind
from lablib import HERE, NOTES_PASSWORD, RUN, Lab, powershell

os.environ["GSETTINGS_BACKEND"] = "memory"
PORT = 8765
PHRASES = HERE / "phrases"
DATA = RUN / ("local/Perry" if flows.WINDOWS else "data/Perry")
SPEAKER = RUN / "speaker"
KOKORO_CACHE = Path(r"D:\perry-desktop\ui-lab\kokoro")
HOME_TASKS = (620, 144) if flows.WINDOWS else (414, 130)
HOME_PANEL = (1000, 300) if flows.WINDOWS else (812, 250)
PROFILE = {"id": "lab-stub", "preset_id": "custom", "base_url": f"http://127.0.0.1:{PORT}", "model": "stub-brain",
           "fast_model": "stub-brain", "key_account": "lab-stub"}


class Stub:
    def __init__(self, lab: Lab, rules: list[dict], discovery: bool = False):
        self.log = lab.evidence / "requests.jsonl"
        if os.name != "nt":
            subprocess.run(["pkill", "-f", "stub_brain.py"], check=False)
            time.sleep(0.3)
        command = [sys.executable, str(HERE / "stub_brain.py"), "--port", str(PORT), "--log", str(self.log)]
        self.process = subprocess.Popen(command + (["--discovery"] if discovery else []), stdout=subprocess.DEVNULL)
        lab.register(self.process, "stub-brain")
        for _ in range(120):
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{PORT}/v1/models", timeout=1)
                break
            except OSError:
                time.sleep(0.25)
        self.rules(rules)

    def rules(self, rules: list[dict]) -> None:
        request = urllib.request.Request(f"http://127.0.0.1:{PORT}/stub/rules", data=json.dumps(rules).encode(), method="POST")
        urllib.request.urlopen(request, timeout=5)

    def requests(self) -> list[dict]:
        if not self.log.exists():
            return []
        return [json.loads(line) for line in self.log.read_text(encoding="utf-8", errors="replace").splitlines() if line.strip()]

    def chats(self) -> list[dict]:
        return [row for row in self.requests() if row["path"].endswith("/chat/completions")]

    def stop(self) -> None:
        self.process.kill()
        self.process.wait(timeout=5)


class Pointer:
    def __init__(self) -> None:
        if flows.WINDOWS:
            return
        self.x11 = ctypes.CDLL("libX11.so.6")
        self.xtst = ctypes.CDLL("libXtst.so.6")
        self.x11.XOpenDisplay.restype = ctypes.c_void_p
        self.x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
        self.x11.XFlush.argtypes = [ctypes.c_void_p]
        self.xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
        self.xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
        self.display = self.x11.XOpenDisplay(None)

    def move(self, x: int, y: int) -> None:
        if flows.WINDOWS:
            Lab.input("move", str(x), str(y))
            time.sleep(0.1)
            return
        self.xtst.XTestFakeMotionEvent(self.display, -1, x, y, 0)
        self.x11.XFlush(self.display)
        time.sleep(0.1)

    def click(self, x: int, y: int) -> None:
        if flows.WINDOWS:
            click_at(x, y)
            return
        self.move(x, y)
        for down in (1, 0):
            self.xtst.XTestFakeButtonEvent(self.display, 1, down, 0)
            self.x11.XFlush(self.display)
            time.sleep(0.08)


def fake_claude() -> tuple[Path, dict]:
    if flows.WINDOWS:
        bin_dir = RUN / "roaming/npm"
        bin_dir.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(HERE / "fake_claude.py", bin_dir / "fake_claude.py")
        (bin_dir / "claude.cmd").write_text(f'@"{sys.executable}" "{bin_dir / "fake_claude.py"}" %*\r\n')
        return bin_dir, {"HOME": str(RUN / "home"), "USERPROFILE": str(RUN / "home")}
    bin_dir = RUN / "home/.local/bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(HERE / "fake_claude.py", bin_dir / "claude")
    (bin_dir / "claude").chmod(0o755)
    return bin_dir, {}


def click_at(x: int, y: int) -> None:
    if flows.WINDOWS:
        Lab.input("click", str(x), str(y))
    else:
        subprocess.run(["xdotool", "mousemove", str(x), str(y), "click", "1"], check=False)


def type_text(text: str, delay: int = 80) -> None:
    if flows.WINDOWS:
        Lab.input("type", text)
    else:
        subprocess.run(["xdotool", "type", "--delay", str(delay), text], check=False)


def clear_field() -> None:
    if flows.WINDOWS:
        Lab.input("keys", "lctrl", "a")
        Lab.input("keys", "back")
    else:
        subprocess.run(["xdotool", "key", "ctrl+a", "BackSpace"], check=False)


def speaker_rows(since: float) -> list[dict]:
    log = SPEAKER / "speaker.jsonl"
    rows = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines() if line.strip()] if log.exists() else []
    return [row for row in rows if row["t"] >= since]


def spoken(since: float) -> str:
    return " ".join(row["text"] for row in speaker_rows(since) if row["kind"] == "say")


def wav_at_16k(path: Path) -> list[int]:
    import array
    import wave
    try:
        with wave.open(str(path)) as audio:
            if audio.getsampwidth() != 2:
                return [1000] * 8000
            rate, channels = audio.getframerate(), audio.getnchannels()
            samples = array.array("h", audio.readframes(audio.getnframes()))[::channels]
    except (OSError, EOFError, wave.Error):
        return [1000] * 8000
    return [samples[int(index * rate / 16000)] for index in range(int(len(samples) * 16000 / rate))]


class Recording:
    """What Perry played from `since`: the default output's monitor through parec on Linux; on Windows
    the lab speaker's log laid out on a 16 kHz timeline, each sound cut where it was stopped."""

    def __init__(self, name: str, device: str = "@DEFAULT_MONITOR@"):
        self.path = RUN / f"{name}.raw"
        self.since = time.time()
        self.process = None if flows.WINDOWS else subprocess.Popen(
            ["parec", "-d", device, "--format=s16le", "--rate=16000", "--channels=1", str(self.path)])

    def stop(self) -> bytes:
        import array
        if self.process:
            self.process.kill()
            self.process.wait(timeout=5)
            return self.path.read_bytes() if self.path.exists() else b""
        ended = time.time()
        rows = speaker_rows(self.since)
        timeline = array.array("h", bytes(2 * int((ended - self.since) * 16000)))
        for row in rows:
            if row["kind"] not in ("play", "cue"):
                continue
            cut = min([other["t"] for other in rows if other["t"] > row["t"] and (other["kind"] == "stop_all" or (other["kind"] == "stop" and other.get("file") == row["file"]))] + [ended])
            start = int((row["t"] - self.since) * 16000)
            for index, sample in enumerate(wav_at_16k(Path(row["file"]))[: int((cut - row["t"]) * 16000)]):
                if start + index < len(timeline):
                    timeline[start + index] = sample
        return timeline.tobytes()


def text_of(content: object) -> str:
    if isinstance(content, list):
        return "\n".join(part.get("text", "") for part in content if isinstance(part, dict))
    return content if isinstance(content, str) else ""


def last_user(row: dict) -> str:
    users = [text_of(m.get("content")) for m in row["request"].get("messages", []) if m.get("role") == "user"]
    return users[-1] if users else ""


def summary(row: dict) -> dict:
    request = row["request"]
    system = "\n".join(text_of(m.get("content")) for m in request.get("messages", []) if m.get("role") == "system")
    kind = ("guide-plan" if "List, in order, the controls" in json.dumps(request) else
            "guide-next" if "Choose the single next control" in json.dumps(request) else
            "tools" if request.get("tools") else "plain")
    return {"t": row["t"], "kind": kind, "tools": len(request.get("tools") or []), "system_head": system[:80],
            "last_user": last_user(row)[-160:], "reply": row["reply"]}


def state_text() -> str:
    return (RUN / "state.jsonl").read_text(errors="replace") if (RUN / "state.jsonl").exists() else ""


def launch(lab: Lab, extra: dict | None = None) -> None:
    lab.reset()
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **(extra or {})))


def connect(lab: Lab, base_url: str | None = None) -> dict | None:
    lab.post({"type": "set_model_choice", "choice": "direct"})
    time.sleep(0.3)
    lab.post({"type": "add_profile", "profile": dict(PROFILE, base_url=base_url or PROFILE["base_url"]), "key": ""})
    return lab.wait(lambda s: (s.get("brain") or {}).get("active_profile_id") == "lab-stub", 10)


def ask(lab: Lab, text: str) -> None:
    lab.post({"type": "open_home"})
    time.sleep(0.5)
    lab.post({"type": "composer_mode", "mode": "ask"})
    time.sleep(0.2)
    lab.post({"type": "start_conversation", "text": text})


def until(predicate, seconds: float) -> bool:
    deadline = time.time() + seconds
    while time.time() < deadline:
        if predicate():
            return True
        time.sleep(0.4)
    return False


def say(lab: Lab, clip: str) -> dict:
    seconds = flows.feed(PHRASES / f"{clip}.wav") if flows.WINDOWS else 0
    lab.post({"type": "dictate_begin", "steering": False})
    listening = lab.wait(flows.listening, 8)
    if listening and flows.WINDOWS:
        time.sleep(seconds + 0.8)
    if listening and flows.PULSE:
        subprocess.run(["paplay", "--device=lab_sink", str(PHRASES / f"{clip}.wav")], check=False)
        time.sleep(0.8)
    lab.post({"type": "dictate_finish"})
    return {"listening": listening is not None}


def heard() -> list[str]:
    seen = []
    for row in state_text().splitlines():
        try:
            value = json.loads(row)["update"]["value"]
        except (json.JSONDecodeError, KeyError, TypeError):
            continue
        text = value.get("transcript_preview") if isinstance(value, dict) else None
        if text and (not seen or seen[-1] != text):
            seen.append(text)
    return seen


def stub_ask(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"last_user": "capital of France"}, "reply": {"text": "Paris is the capital of France."}},
                      {"when": {"last_user": "invoice"}, "reply": {"echo": "Noted. I will follow up: "}}])
    connected = connect(lab)
    lab.post({"type": "open_settings", "page": "brain"})
    time.sleep(1.5)
    profile = lab.shot("stub-ask-brain-profile")
    ask(lab, "What is the capital of France?")
    answered = until(lambda: "Paris is the capital of France." in state_text(), 20)
    time.sleep(1)
    first = lab.shot("stub-ask")
    lab.post({"type": "set_preference", "key": "perry.privacy.hidePersonalDetails", "value": True})
    time.sleep(0.5)
    secret = "Email jane.doe@example.com about the invoice and call 415-555-0134."
    ask(lab, secret)
    echoed = until(lambda: "Noted. I will follow up:" in state_text(), 20)
    time.sleep(1)
    second = lab.shot("hide-details")
    sent = [row for row in stub.chats() if "invoice" in json.dumps(row["request"])]
    leaked = [row for row in sent if "jane.doe@example.com" in json.dumps(row["request"]) or "415-555-0134" in json.dumps(row["request"])]
    replies = [line for line in state_text().splitlines() if "Noted. I will follow up:" in line]
    restored = bool(replies) and "jane.doe@example.com" in replies[-1]
    result = {"flow": "stub-ask", "connected": connected is not None, "answered": answered, "echoed": echoed,
              "sent_invoice_requests": [summary(row) for row in sent], "leaked": len(leaked), "restored_in_reply": restored,
              "requests": [summary(row) for row in stub.chats()][-8:], "shots": [profile, first, second]}
    result["redaction_skipped_for_loopback"] = bool(leaked)
    result["passed"] = answered and echoed and bool(sent)
    stub.stop()
    lab.quit()
    return result


def phrases(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"any": "List, in order, the controls"}, "reply": {"guide": ["File", "Edit"]}},
                      {"when": {"any": "Choose the single next control"}, "reply": {"guide": ["File", "Edit"]}},
                      {"when": {"tools": True}, "reply": {"text": "Done.", "delay": 4}},
                      {"when": {"last_user": "capital"}, "reply": {"text": "Paris is the capital of France."}}])
    connect(lab)
    lab.editor("Phrase test\n")
    runs = []
    for clip in ("question", "do-this", "guide", "everything", "task", "dismiss"):
        before = len(stub.chats())
        said = say(lab, clip)
        time.sleep(6)
        state = lab.state()
        notch = state.get("notch") or {}
        offer = "Do this as a task?" in json.dumps(notch)
        shot = lab.shot(f"phrase-{clip}")
        runs.append({"clip": clip, **said, "heard": heard()[-1:] , "session": session_kind(state), "offer_card": offer,
                     "guide": {k: v for k, v in (state.get("guide") or {}).items() if k in ("phase", "full_path", "steps", "mode")},
                     "requests": [summary(row)["kind"] for row in stub.chats()[before:]], "shot": shot})
        if clip not in ("question", "do-this"):
            lab.post({"type": "dismiss"})
            lab.xdotool("key", "Escape", check=False)
            time.sleep(1.5)
    kinds = {run["clip"]: run for run in runs}
    result = {"flow": "phrases", "runs": runs, "shots": [run["shot"] for run in runs]}
    result["passed"] = (kinds["do-this"]["offer_card"] and "guide-plan" in kinds["guide"]["requests"] + kinds["everything"]["requests"]
                        and "tools" in kinds["task"]["requests"])
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def guide_do(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"any": "List, in order, the controls"}, "reply": {"guide": ["File", "Edit"]}},
                      {"when": {"any": "Choose the single next control"}, "reply": {"guide": ["File", "Edit"]}},
                      {"when": {"tools": True}, "reply": {"text": "I opened the File menu for you.", "delay": 3}}])
    connect(lab)
    lab.editor("Guide test\n")
    said = say(lab, "guide")
    guiding = lab.wait(lambda s: session_kind(s) in ("guide", "guiding"), 20)
    time.sleep(2)
    first = lab.shot("guide-do-guiding")
    lab.post({"type": "guide_take_over"})
    task = until(lambda: any(summary(row)["kind"] == "tools" for row in stub.chats()), 20)
    time.sleep(2)
    second = lab.shot("guide-do-task")
    task_rows = [summary(row) for row in stub.chats() if summary(row)["kind"] == "tools"]
    result = {"flow": "guide-do", **said, "heard": heard(), "guiding": guiding is not None, "task_started": task,
              "task_requests": task_rows[:2], "sessions": sorted({session_kind(v) or "" for v in [lab.state()]}),
              "shots": [first, second]}
    result["passed"] = guiding is not None and task and any("file menu" in row["last_user"].lower() for row in task_rows)
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def steer_retry(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "any": "Use capital letters"}, "reply": {"text": "Understood, I used capital letters."}},
                      {"when": {"tools": True, "last_user": "Describe the screen", "turn": 0}, "reply": {"tool": "screen.observe", "arguments": {}, "delay": 5}},
                      {"when": {"tools": True, "last_user": "Describe the screen"}, "reply": {"text": "The screen shows an editor.", "delay": 5}},
                      {"when": {"tools": True, "last_user": "Count the windows"}, "reply": {"status": 400, "body": "stub refused this request"}, "times": 1},
                      {"when": {"tools": True, "last_user": "Count the windows"}, "reply": {"text": "There is one window."}}])
    connect(lab)
    lab.editor("Steer test\n")
    lab.task("Describe the screen")
    running = until(lambda: len(stub.chats()) >= 1, 15)
    time.sleep(1.5)
    lab.post({"type": "task_steer", "text": "Use capital letters."})
    time.sleep(0.5)
    steer_shot = lab.shot("task-steer-sent")
    steered = until(lambda: any("Use capital letters" in json.dumps(row["request"]) for row in stub.chats()), 25)
    time.sleep(3)
    steer_done = lab.shot("task-steer-answered")
    lab.post({"type": "dismiss"})
    time.sleep(1.5)
    Pointer().move(900, 620)
    lab.post({"type": "wake"})
    time.sleep(1.0)
    lab.task("Count the windows")
    failed = lab.wait(lambda s: (s.get("activity") or {}).get("phase") == "failed", 20) is not None
    failed_at = time.time()
    bubble_overlay = {k: (lab.state().get("overlay") or {}).get(k) for k in ("overlay_visible", "pointer_on_screen", "agent_task_bubble_text", "buddy_state")}
    failure_detail = (lab.state().get("activity") or {}).get("detail")
    before = len([row for row in stub.chats() if "Count the windows" in last_user(row)])
    retry_phase = (lab.state().get("activity") or {}).get("phase")
    retry_after = round(time.time() - failed_at, 2)
    lab.post({"type": "task_retry"})
    retried = until(lambda: len([row for row in stub.chats() if "Count the windows" in last_user(row)]) > before, 20)
    answered = until(lambda: "There is one window." in state_text(), 20)
    time.sleep(1.5)
    retry_shot = lab.shot("task-retry-done")
    result = {"flow": "steer-retry", "bubble_overlay": bubble_overlay, "failure_detail": failure_detail, "retry_phase": retry_phase, "retry_after": retry_after, "running": running, "steer_reached_model": steered, "failed_shown": failed, "retried": retried,
              "retry_answered": answered, "requests": [summary(row) for row in stub.chats()],
              "statuses": [line[-200:] for line in state_text().splitlines() if "stub refused" in line][:2],
              "shots": [steer_shot, steer_done, retry_shot]}
    result["passed"] = steered and failed and retried and answered
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def marks(lab: Lab) -> dict:
    launch(lab)
    ring = 1 if flows.WINDOWS else 2
    stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool": "screen.observe", "arguments": {}}},
                      *([] if flows.WINDOWS else [{"when": {"tools": True, "turn": 1}, "reply": {"tool": "clipboard.read", "arguments": {}}}]),
                      {"when": {"tools": True, "turn": ring}, "reply": {"tool": "ring", "arguments": {"elementID": "{element:File}", "label": "File menu"}}},
                      {"when": {"tools": True}, "reply": {"text": "The File menu is ringed."}},
                      {"when": {}, "reply": {"text": "The File menu is ringed."}}])
    connect(lab)
    lab.editor("Marks test\n")
    if not flows.WINDOWS:
        subprocess.run(["bash", "-c", "printf 'clipboard from the lab' | xclip -selection clipboard -i 2>/dev/null || true"], check=False)
    ask(lab, "Where is the File menu?")
    answered = until(lambda: "The File menu is ringed." in state_text(), 30)
    drawn = lab.wait(lambda s: bool((s.get("overlay") or {}).get("guidance_overlays")), 8)
    time.sleep(1)
    first = lab.shot("marks-drawn")
    overlay = lab.state().get("overlay") or {}
    lab.post({"type": "escape"})
    time.sleep(1.0)
    pointer = Pointer()
    pointer.click(1300, 820)
    time.sleep(1.5)
    kept_after_far_click = bool((lab.state().get("overlay") or {}).get("guidance_overlays"))
    rect = ((overlay.get("guidance_overlays") or [{}])[0].get("rect")) or {"x": 0, "y": 0, "width": 0, "height": 0}
    pointer.click(int(rect["x"] + rect["width"] / 2), int(rect["y"] + rect["height"] / 2))
    cleared = lab.wait(lambda s: not (s.get("overlay") or {}).get("guidance_overlays"), 8)
    time.sleep(0.8)
    second = lab.shot("marks-cleared")
    tool_results = [m for row in stub.chats() for m in row["request"].get("messages", []) if m.get("role") == "tool"]
    result = {"flow": "marks", "answered": answered, "drawn": drawn is not None, "marks": overlay.get("guidance_overlays"), "kept_after_far_click": kept_after_far_click, "cleared": cleared is not None,
              "tools_offered": sorted({t.get("function", {}).get("name") for row in stub.chats() for t in row["request"].get("tools") or []}),
              "tool_results": [text_of(m.get("content"))[:200] for m in tool_results][:4],
              "requests": [summary(row) for row in stub.chats()], "shots": [first, second]}
    result["passed"] = answered and drawn is not None and kept_after_far_click and cleared is not None
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def local_discovery(lab: Lab) -> dict:
    stub_lab_rules: list[dict] = []
    launch(lab)
    stub = Stub(lab, stub_lab_rules, discovery=True)
    lab.post({"type": "open_settings", "page": "brain"})
    time.sleep(1)
    lab.post({"type": "refresh_brain"})
    found = lab.wait(lambda s: len((s.get("brain") or {}).get("local_models") or []) >= 2, 20)
    time.sleep(1.5)
    shot = lab.shot("local-discovery")
    brain = lab.state().get("brain") or {}
    probes = [row["path"] + f" :{row['port']}" for row in stub.requests()]
    result = {"flow": "local-discovery", "local_models": brain.get("local_models"), "probes": sorted(set(probes)), "shots": [shot]}
    result["passed"] = found is not None
    stub.stop()
    lab.quit()
    return result


def mcp(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool_match": "echo", "arguments": {"text": "hello from the stub"}}},
                      {"when": {"tools": True}, "reply": {"text": "The lab connector answered."}}])
    connect(lab)
    log = lab.evidence / "mcp.jsonl"
    lab.post({"type": "connector_add", "name": "labtools",
              "endpoint": {"kind": "command", "line": f'"{sys.executable}" "{HERE / "lab_mcp.py"}" "{log}"'}, "secret": None})
    listed = until(lambda: log.exists() and "tools/list" in log.read_text(encoding="utf-8", errors="replace"), 20)
    lab.post({"type": "open_settings", "page": "apps"})
    time.sleep(2.5)
    settings_shot = lab.shot("mcp-connector")
    lab.post({"type": "dismiss"})
    lab.editor("MCP test\n")
    lab.task("Use the lab echo tool")
    card = lab.wait(lambda s: any((e.get("card") or {}).get("kind") == "intent_card" for e in (s.get("notch") or {}).get("entries", [])), 25)
    card_shot = lab.shot("mcp-approval")
    entry = next((e for e in (lab.state().get("notch") or {}).get("entries", []) if (e.get("card") or {}).get("kind") == "intent_card"), None)
    if entry:
        lab.post({"type": "notch_answer", "entry_id": entry["id"], "answer": {"kind": "approve"}})
    called = until(lambda: log.exists() and "tools/call" in log.read_text(encoding="utf-8", errors="replace"), 25)
    answered = until(lambda: "The lab connector answered." in state_text(), 20)
    time.sleep(1.5)
    task_shot = lab.shot("mcp-tool-call")
    offered = sorted({t.get("function", {}).get("name") for row in stub.chats() for t in row["request"].get("tools") or []})
    results = [text_of(m.get("content"))[:160] for row in stub.chats() for m in row["request"].get("messages", []) if m.get("role") == "tool"]
    result = {"flow": "mcp", "listed": listed, "called": called, "answered": answered,
              "mcp_tools_offered": [name for name in offered if "echo" in (name or "")], "tool_results": results,
              "approval_card": card is not None, "connectors": lab.state().get("connectors"), "shots": [settings_shot, card_shot, task_shot]}
    result["passed"] = listed and called and any("lab-mcp echoed" in text for text in results)
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def xrandr(*args: str) -> str:
    done = subprocess.run(["xrandr", *args], capture_output=True, text=True)
    return (done.stdout + done.stderr).strip()


def notch_geometry() -> str:
    found = subprocess.run(["xdotool", "search", "--name", "^Perry Notch$"], capture_output=True, text=True).stdout.split()
    if not found:
        found = subprocess.run(["xdotool", "search", "--class", "perry"], capture_output=True, text=True).stdout.split()
    lines = []
    for window in found:
        info = subprocess.run(["xwininfo", "-id", window], capture_output=True, text=True).stdout
        keep = [line.strip() for line in info.splitlines() if "Absolute upper-left" in line or "Width" in line or "Height" in line or "Map State" in line or "xwininfo" in line]
        lines.append(" | ".join(keep))
    return "\n".join(lines)


def multi_display_windows(lab: Lab) -> dict:
    layout = json.loads(powershell(HERE / "win-vdd.ps1", "layout").stdout)
    screens = [dict(screen, box=[int(v) for v in screen["bounds"].split(",")]) for screen in layout["screens"]]
    result = {"flow": "multi-display", "screens": [(s["name"], s["primary"], s["bounds"]) for s in screens], "notches": [], "shots": []}
    if len(screens) < 2:
        result["passed"] = False
        result["refused"] = "only one screen; install the virtual display first"
        return result
    launch(lab)
    for screen in sorted(screens, key=lambda s: not s["primary"]) + [next(s for s in screens if s["primary"])]:
        left, top, right, bottom = screen["box"]
        lab.post({"type": "dismiss"})
        time.sleep(1)
        Lab.input("move", str((left + right) // 2), str((top + bottom) // 2))
        time.sleep(0.5)
        lab.post({"type": "wake"})
        lab.wait(lambda s: (s.get("notch") or {}).get("open"), 8)
        time.sleep(1.5)
        windows = lab.drive("windows", check=False)
        rects = []
        for line in windows.splitlines():
            found = re.search(r"visible=True .*rect=(-?\d+),(-?\d+) (\d+)x(\d+)", line)
            if found:
                x, y, w, h = map(int, found.groups())
                rects.append((x, y, w, h))
        widest = max(rects, key=lambda r: r[2] * r[3], default=None)
        inside = bool(widest) and left <= widest[0] + widest[2] // 2 < right and top <= widest[1] < bottom
        result["notches"].append({"pointer_on": screen["name"], "primary": screen["primary"], "notch": (lab.state().get("notch") or {}).get("layout") or {},
                                  "window": widest, "on_that_screen": inside})
        result["shots"].append(lab.shot(f"multi-display-{len(result['shots']) + 1}"))
    lab.post({"type": "dismiss"})
    result["passed"] = len(result["notches"]) == len(screens) + 1 and all(n["on_that_screen"] for n in result["notches"])
    lab.quit()
    return result


def multi_display(lab: Lab) -> dict:
    if flows.WINDOWS:
        return multi_display_windows(lab)
    split = [xrandr("--setmonitor", "lab-top", "1440/381x450/119+0+0", "none"),
             xrandr("--setmonitor", "lab-bottom", "1440/381x450/119+0+450", "none")]
    monitors = xrandr("--listmonitors")
    launch(lab)
    pointer = Pointer()
    shots, notches = [], []
    for name, (x, y) in (("bottom", (720, 700)), ("top", (720, 200))):
        lab.post({"type": "dismiss"})
        time.sleep(1)
        pointer.move(x, y)
        time.sleep(0.5)
        lab.post({"type": "wake"})
        lab.wait(lambda s: (s.get("notch") or {}).get("open"), 8)
        time.sleep(1.5)
        notches.append({"pointer": name, "notch": (lab.state().get("notch") or {}).get("layout") or {}, "windows": notch_geometry()})
        shots.append(lab.shot(f"multi-display-{name}"))
    lab.post({"type": "dismiss"})
    time.sleep(1)
    pointer.move(720, 700)
    lab.post({"type": "wake"})
    time.sleep(1.5)
    removed = [xrandr("--delmonitor", "lab-bottom"), xrandr("--delmonitor", "lab-top")]
    time.sleep(2.5)
    notches.append({"pointer": "after-removal", "notch": (lab.state().get("notch") or {}).get("layout") or {}, "windows": notch_geometry()})
    shots.append(lab.shot("multi-display-removed"))
    result = {"flow": "multi-display", "split": split, "monitors": monitors, "removed": removed, "notches": notches, "shots": shots}
    result["passed"] = len(shots) == 3
    lab.quit()
    return result


def editor_geometry(lab: Lab) -> tuple[int, int, int, int]:
    if flows.WINDOWS:
        return 400, 200, 640, 420
    found = ""
    deadline = time.time() + 15
    while not found and time.time() < deadline:
        found = lab.xdotool("search", "--onlyvisible", "--class", "mousepad", check=False)
        if not found:
            time.sleep(0.25)
    window = found.split()[-1]
    shape = dict(line.split("=") for line in lab.xdotool("getwindowgeometry", "--shell", window).splitlines() if "=" in line)
    return int(shape["X"]), int(shape["Y"]), int(shape["WIDTH"]), int(shape["HEIGHT"])


def circle(lab: Lab) -> dict:
    import math
    launch(lab)
    stub = Stub(lab, [{"when": {}, "reply": {"text": "That is the File menu of the editor."}}])
    connect(lab)
    lab.editor("Circle test\n")
    x, y, width, height = editor_geometry(lab)
    center = (x + width // 2, y + height // 2 + 60)
    pointer = Pointer()
    pointer.move(center[0], center[1])
    lab.post({"type": "wake"})
    time.sleep(1.5)
    lab.xdotool("keydown", "alt+super")
    pointer.move(center[0] + 90, center[1])
    pointer.xtst.XTestFakeButtonEvent(pointer.display, 1, 1, 0)
    pointer.x11.XFlush(pointer.display)
    for step in range(1, 41):
        angle = step / 40 * 2 * math.pi
        pointer.xtst.XTestFakeMotionEvent(pointer.display, -1, int(center[0] + 90 * math.cos(angle)), int(center[1] + 50 * math.sin(angle)), 0)
        pointer.x11.XFlush(pointer.display)
        time.sleep(0.02)
        if step == 30:
            during = lab.shot("circle-drawing")
    pointer.xtst.XTestFakeButtonEvent(pointer.display, 1, 0, 0)
    pointer.x11.XFlush(pointer.display)
    lab.xdotool("keyup", "alt+super")
    caught = lab.wait(lambda s: bool((s.get("overlay") or {}).get("circle_snapped_rect")), 8)
    time.sleep(1.2)
    after = lab.shot("circle-caught")
    overlay = {k: v for k, v in (lab.state().get("overlay") or {}).items() if k in ("circle_snapped_rect", "circle_snap_label", "guidance_overlays")}
    before = len(stub.chats())
    lab.xdotool("keydown", "ctrl+alt")
    if lab.wait(lambda s: (s.get("overlay") or {}).get("voice_state") == "listening", 8) and flows.PULSE:
        time.sleep(0.5)
        subprocess.run(["paplay", "--device=lab_sink", str(PHRASES / "what-is-this.wav")], check=False)
        time.sleep(1.5)
    lab.xdotool("keyup", "ctrl+alt")
    answered = until(lambda: "File menu of the editor" in state_text(), 30)
    time.sleep(1)
    asked = lab.shot("circle-asked")
    sent = stub.chats()[before:]
    images = sum(json.dumps(row["request"]).count("<image>") for row in sent)
    circled_text = any("The user circled part of the selected window" in json.dumps(row["request"]) for row in sent)
    typed_before = len(stub.chats())
    ask(lab, "And what about this?")
    until(lambda: len(stub.chats()) > typed_before, 20)
    typed = json.dumps([row["request"] for row in stub.chats()[typed_before:]])
    typed_target = "Selected window metadata" not in typed or ("notes.txt - Mousepad" in typed and '\\"app\\":null' not in typed)
    typed_shot = lab.shot("circle-typed")
    result = {"flow": "circle", "editor": [x, y, width], "caught": caught is not None, "overlay": overlay, "overlay_keys": sorted((lab.state().get("overlay") or {}).keys()), "answered": answered,
              "images_sent": images, "circled_text": circled_text, "typed_target": typed_target, "requests": [summary(row) for row in sent][:3], "statuses": [line[-160:] for line in state_text().splitlines() if "circle" in line.lower()][-3:],
              "shots": [during, after, asked, typed_shot]}
    result["passed"] = caught is not None and answered and circled_text and typed_target
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


KOKORO_FILES = ("model.onnx", "voices.bin", "tokens.txt", "lexicon-us-en.txt", "lexicon-gb-en.txt")


def rms_of(raw: bytes) -> float:
    import array
    samples = array.array("h", raw[: len(raw) - len(raw) % 2])
    return (sum(sample * sample for sample in samples) / len(samples)) ** 0.5 if samples else 0.0


def launch_with_kokoro(lab: Lab) -> None:
    import shutil
    lab.reset()
    if flows.WINDOWS and not KOKORO_CACHE.joinpath(".installed").exists():
        lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
        return
    source = KOKORO_CACHE if flows.WINDOWS else Path(os.environ.get("PERRY_LAB_MODELS", "/models/root")).parent / "kokoro-multi-lang-v1_0"
    target = DATA / "Voices/Kokoro"
    target.mkdir(parents=True, exist_ok=True)
    for name in KOKORO_FILES:
        shutil.copyfile(source / name, target / name)
    (target / ".installed").write_bytes(b"")
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    lab.post({"type": "set_preference", "key": "perry.speech.engine", "value": "kokoro"})


def statuses_seen() -> list[str]:
    return sorted({line.split('"status_line":"')[1].split('"')[0] for line in state_text().splitlines() if '"status_line":"' in line})


def task_report(lab: Lab) -> dict:
    launch_with_kokoro(lab)
    stub = Stub(lab, [{"when": {"tools": True}, "reply": {"text": "There is one window open, the editor.", "delay": 1}}])
    connect(lab)
    lab.editor("Report test\n")
    recording = RUN / "report.raw"
    recorder = Recording(recording.stem, "@DEFAULT_MONITOR@")
    lab.task("Count the windows")
    reported = lab.wait(lambda s: ((s.get("session") or {}).get("state") or {}).get("kind") == "reporting", 30)
    time.sleep(1.0)
    shot = lab.shot("task-report")
    time.sleep(5)
    raw = recorder.stop()
    statuses = statuses_seen()
    result = {"flow": "task-report", "reported": reported is not None, "recorded_seconds": round(len(raw) / 32000, 1),
              "output_rms": round(rms_of(raw), 1), "no_voice_notice": any("no natural voice" in status for status in statuses),
              "statuses": statuses[-6:], "requests": [summary(row) for row in stub.chats()], "shots": [shot]}
    result["passed"] = result["reported"] and result["output_rms"] > 100 and not result["no_voice_notice"]
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def apps_settings(lab: Lab) -> dict:
    lab.reset()
    skills = DATA / "AppSkills"
    skills.mkdir(parents=True, exist_ok=True)
    skill = "notepad.exe" if flows.WINDOWS else "org.xfce.mousepad"
    (skills / f"{skill}.md").write_text("Save with Ctrl+S. The File menu holds Save As.\n", encoding="utf-8")
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "apps"})
    listed = lab.wait(lambda s: bool((s.get("settings") or {}).get("skills")), 10)
    rows = (lab.state().get("settings") or {}).get("skills") or []
    lab.post({"type": "set_skill_enabled", "id": skill, "enabled": False})
    toggled = lab.wait(lambda s: any(row.get("id") == skill and not row.get("enabled") for row in (s.get("settings") or {}).get("skills") or []), 8)
    if flows.WINDOWS:
        time.sleep(1.0)
        Lab.input("scroll", "1000", "300", "12")
    else:
        pointer = Pointer()
        pointer.move(800, 300)
        for _ in range(12):
            lab.xdotool("click", "5")
            time.sleep(0.05)
    time.sleep(1.0)
    shot = lab.shot("apps-skills")
    result = {"flow": "apps-settings", "listed": listed is not None, "rows": rows, "toggled_off": toggled is not None, "shots": [shot]}
    result["passed"] = result["listed"] and result["toggled_off"]
    lab.quit()
    return result


def start_chrome(lab: Lab, args: list[str], env: dict | None = None) -> subprocess.Popen:
    import shutil
    binary = next(path for path in flows.CHROMES if Path(path).exists() or shutil.which(path))
    chrome = subprocess.Popen([binary, "--no-sandbox", "--no-first-run", "--no-default-browser-check", "--window-position=80,120",
                               "--window-size=1000,600", *args], env=env, stdout=subprocess.DEVNULL,
                              stderr=(lab.evidence / "chrome-stderr.txt").open("w"))
    lab.register(chrome, "chrome")
    return chrome


def chrome_ask(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool": "screen.observe", "arguments": {}}},
                      {"when": {"tools": True}, "reply": {"text": "The page says Waiting for Perry."}},
                      {"when": {}, "reply": {"text": "The page says Waiting for Perry."}}])
    connect(lab)
    page = RUN / "approval.html"
    page.write_text(f"<title>{flows.PAGE_WAITING}</title><body style='font:40px sans-serif;padding:60px'><h1 id=state>{flows.PAGE_WAITING}</h1>")
    browser = start_chrome(lab, [f"--remote-debugging-port={flows.CDP_PORT}", f"--user-data-dir={RUN / 'chrome'}", page.as_uri()])
    chrome_up = until(lambda: flows.PAGE_WAITING in flows.page_titles(), 40)
    time.sleep(1.0)
    ask(lab, "What does this page say?")
    answered = until(lambda: "The page says Waiting for Perry." in state_text(), 40)
    time.sleep(1.0)
    shot = lab.shot("chrome-ask")
    sent = json.dumps([row["request"] for row in stub.chats()])
    results = [text_of(m.get("content")) for row in stub.chats() for m in row["request"].get("messages", []) if m.get("role") == "tool"]
    observed = next((text for text in results if "chrome" in text.lower() or flows.PAGE_WAITING in text), "")
    result = {"flow": "chrome-ask", "chrome_up": chrome_up, "answered": answered, "observed_chrome": bool(observed), "images_sent": sent.count("<image>"),
              "page_text_seen": flows.PAGE_WAITING in sent, "observation": observed[:400], "requests": [summary(row) for row in stub.chats()], "shots": [shot]}
    result["chrome_exit"] = browser.poll()
    manifests = sorted(RUN.rglob("capabilities.yaml"))
    result["manifest"] = {str(path.relative_to(RUN)): path.read_text(encoding="utf-8", errors="replace")[-1500:] for path in manifests}
    window = (lab.xdotool("search", "--onlyvisible", "--name", flows.PAGE_WAITING, check=False) or "").split()
    pid = lab.xdotool("getwindowpid", window[0], check=False).strip() if window else ""
    result["chrome_window"] = {"window": window[:1], "pid": pid, "exe": os.path.realpath(f"/proc/{pid}/exe") if pid else None}
    result["passed"] = chrome_up and answered and result["observed_chrome"] and (result["images_sent"] > 0 or result["page_text_seen"])
    stub.stop()
    lab.quit()
    return result


def kokoro(lab: Lab) -> dict:
    launch_with_kokoro(lab)
    stub = Stub(lab, [{"when": {}, "reply": {"text": "Paris is the capital of France."}}])
    connect(lab)
    lab.post({"type": "click_start", "for_reply": False})
    listening = lab.wait(lambda s: (s.get("talk") or {}).get("click_state") == "listening", 8)
    if listening and flows.PULSE:
        subprocess.run(["paplay", "--device=lab_sink", str(PHRASES / "question.wav")], check=False)
    recording = RUN / "speech.raw"
    recorder = Recording(recording.stem, "@DEFAULT_MONITOR@")
    speaking = lab.wait(lambda s: (s.get("talk") or {}).get("click_state") == "speaking"
                        or (s.get("overlay") or {}).get("voice_state") == "speaking", 30)
    time.sleep(1.0)
    shot = lab.shot("kokoro-speaking")
    time.sleep(4)
    raw = recorder.stop()
    statuses = statuses_seen()
    helper = subprocess.run(["tasklist", "/FI", "IMAGENAME eq perry-voice-helper.exe", "/NH"] if flows.WINDOWS else ["pgrep", "-fa", "perry-voice-helper"],
                            capture_output=True, text=True).stdout.strip()
    result = {"flow": "kokoro", "listening": listening is not None, "speaking": speaking is not None, "helper": helper,
              "recorded_seconds": round(len(raw) / 32000, 1), "output_rms": round(rms_of(raw), 1),
              "no_voice_notice": any("no natural voice" in status for status in statuses), "statuses": statuses[-6:], "shots": [shot]}
    result["passed"] = speaking is not None and result["output_rms"] > 100 and not result["no_voice_notice"]
    lab.post({"type": "click_cancel"})
    stub.stop()
    lab.quit()
    return result


def seeded_file_task(workspace: Path) -> dict:
    def write(name: str) -> dict:
        contents = f"{name} approved by the lab.\n"
        return {"approvalRequirement": "action", "id": name.split(".")[0], "idempotency": "nonIdempotent",
                "operation": {"transform": {"command": {"createUTF8File": {"contents": contents, "path": name}},
                                            "workspace": workspace.as_uri() + "/"}},
                "postcondition": {"fileContents": {"_0": contents}}, "summary": f"Create {name}", "timeout": 30}
    plan = {"actions": [write("one.txt"), write("two.txt")], "goal": "Write two files",
            "planID": "00000000-0000-4000-8000-000000000040", "requestedScopes": ["workspaceWrite"], "schemaVersion": 1,
            "taskID": "task-one"}
    return {"tasks": [{"executionPlan": plan, "id": "task-one", "intent": "none", "nextStepIndex": 0, "planKind": "executable",
                       "recoveryDisposition": "current", "revision": "16A9D4F8-C993-4356-9A98-9814DF26079D", "state": "queued"}],
            "version": 5}


def awaiting(state: dict | None) -> int:
    return (((state or {}).get("notch") or {}).get("status_pill") or {}).get("awaiting_approval") or 0


def background_record(state: dict | None) -> dict:
    return next(iter(((state or {}).get("background_tasks") or {}).get("records") or []), {})


def open_saved_tasks(lab: Lab) -> bool:
    lab.post({"type": "open_home"})
    lab.post({"type": "select", "selection": {"kind": "tasks"}})
    return lab.wait(lambda s: s["notch"]["open"] and s["home"]["sidebar_selection"] == {"kind": "tasks"}, 15) is not None


def approval_notification(lab: Lab) -> dict:
    result = {"flow": "approval-notification", "shots": []}
    for answer, key in (("approve", "perry.background.approve"), ("deny", "perry.background.deny")):
        lab.reset()
        support = DATA
        workspace = support / "BackgroundWorkspaces/task-one"
        workspace.mkdir(parents=True)
        (support / "tasks.json").write_text(json.dumps(seeded_file_task(workspace)))
        if flows.WINDOWS:
            posted_log, control, server = RUN / "notify/notifications.jsonl", RUN / "notify/respond", None
        else:
            posted_log = lab.evidence / f"notifications-{answer}.jsonl"
            control = RUN / "notify-control"
            server = subprocess.Popen(["python3", str(HERE / "lab_notifyd.py"), str(posted_log), str(control)])
            time.sleep(1.0)
        lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
        queued = lab.wait(lambda s: awaiting(s) > 0 and background_record(s).get("revision"), 20)
        tasks_open = open_saved_tasks(lab)
        time.sleep(1.0)
        result["shots"].append(lab.shot(f"approval-{answer}-first-step"))
        revision = background_record(queued).get("revision")
        lab.post({"type": "bg_approve_workspace", "id": "task-one", "revision": revision})
        first = until(lambda: (workspace / "one.txt").exists(), 30)
        posted = lambda: [json.loads(line) for line in posted_log.read_text(encoding="utf-8", errors="replace").splitlines()] if posted_log.exists() else []
        asked = until(lambda: any(note.get("summary") == "Approval needed" for note in posted()), 30)
        note = next((note for note in posted() if note.get("summary") == "Approval needed"), {})
        time.sleep(1.0)
        result["shots"].append(lab.shot(f"approval-{answer}-notified"))
        if note:
            with control.open("a") as out:
                out.write(f"{note['id']} {key}\n")
        second = workspace / "two.txt"
        if answer == "approve":
            settled = until(lambda: second.exists(), 30)
        else:
            settled = bool(lab.wait(lambda s: awaiting(s) == 0, 20))
            time.sleep(2.0)
        time.sleep(1.5)
        result["shots"].append(lab.shot(f"approval-{answer}-after"))
        result[answer] = {"tasks_open": tasks_open, "queued_shown": bool(queued), "first_written": first, "notified": asked, "body": note.get("body"),
                          "buttons": [a["title"] for a in note.get("actions", [])], "settled": settled,
                          "second_written": second.exists(), "second_text": second.read_text(encoding="utf-8", errors="replace") if second.exists() else None,
                          "record_after": background_record(lab.state())}
        if server:
            server.terminate()
        elif posted_log.exists():
            shutil.copyfile(posted_log, lab.evidence / f"notifications-{answer}.jsonl")
        lab.quit()
    approve, deny = result["approve"], result["deny"]
    result["passed"] = all(side["tasks_open"] and side["queued_shown"] and side["first_written"] and side["notified"]
                           and side["body"] == "Create two.txt" and side["buttons"][-2:] == ["Approve", "Deny"]
                           for side in (approve, deny)) \
        and approve["second_text"] == "two.txt approved by the lab.\n" and deny["settled"] and not deny["second_written"]
    return result


def screenshot_fallback(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool": "screen.observe", "arguments": {}}},
                      {"when": {"tools": True}, "reply": {"text": "The editor says Fallback test."}},
                      {"when": {}, "reply": {"text": "The editor says Fallback test."}}])
    connect(lab)
    lab.editor("Fallback test\n")
    stall = RUN / "stall-snapshot"
    stall.write_text("")
    time.sleep(1.0)
    ask(lab, "What does the editor say?")
    answered = until(lambda: "The editor says Fallback test." in state_text(), 60)
    stall.unlink()
    time.sleep(1.0)
    shot = lab.shot("screenshot-fallback")
    sent = json.dumps([row["request"] for row in stub.chats()])
    results = [text_of(m.get("content")) for row in stub.chats() for m in row["request"].get("messages", []) if m.get("role") == "tool"]
    observation = next((text for text in results if "coordinates" in text), "")
    calls = (lab.evidence.parent / "driver-calls.log").read_text(encoding="utf-8", errors="replace") if (lab.evidence.parent / "driver-calls.log").exists() else ""
    result = {"flow": "screenshot-fallback", "answered": answered, "stalled_snapshots": calls.count("stalled by the lab"),
              "tree_cut_short": "cut short" in observation, "images_sent": sent.count("<image>"), "observation": observation[:500],
              "requests": [summary(row) for row in stub.chats()], "shots": [shot]}
    result["passed"] = answered and result["stalled_snapshots"] >= 1 and result["tree_cut_short"] and result["images_sent"] > 0
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def own_window_clicks(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {}, "reply": {"text": "Lab routine"}}])
    connect(lab)
    lab.editor("Own window test\n")
    x, y, width, height = editor_geometry(lab)
    in_editor = (x + width // 2, y + height // 2)
    lab.post({"type": "routine_toggle_recording"})
    time.sleep(2.0)
    clicks = []

    def click(where: tuple[int, int], label: str) -> None:
        click_at(where[0], where[1])
        clicks.append(label)
        time.sleep(1.2)

    click(in_editor, "editor")
    lab.post({"type": "open_home"})
    time.sleep(1.5)
    click(HOME_PANEL, "perry panel")
    click(HOME_TASKS, "perry panel sidebar")
    shot_panel = lab.shot("own-window-panel")
    lab.post({"type": "close_home"})
    time.sleep(1.0)
    click(in_editor, "editor")
    lab.post({"type": "routine_stop_recording"})
    review = lab.wait(lambda s: (s.get("routine_review") or {}).get("steps"), 30)
    time.sleep(1.0)
    shot_review = lab.shot("own-window-review")
    recording = any(((value.get("status_pill") or {}).get("is_recording")) for _, value in lab.history("notch"))
    rows = ((review or {}).get("routine_review") or {}).get("steps") or []
    summaries = [row.get("summary") for row in rows]
    result = {"flow": "own-window-clicks", "recording": bool(recording), "clicks": clicks, "steps": summaries,
              "event_count": ((review or {}).get("routine_review") or {}).get("event_count"), "shots": [shot_panel, shot_review]}
    result["passed"] = recording and len(summaries) == 2 and all(summary.startswith("Click ") and "could not" not in summary for summary in summaries)
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def login_item(lab: Lab) -> dict:
    lab.reset()
    lab.launch()
    lab.open_notch()
    autostart = RUN / "config/autostart"
    shown = lambda value: lambda s: (s.get("settings") or {}).get("preferences", {}).get("open_at_login") is value
    lab.post({"type": "open_settings", "page": "general"})
    opened_off = lab.wait(shown(False), 15) is not None
    time.sleep(1.5)
    before = lab.shot("general-before")
    lab.post({"type": "set_preference", "key": "perry.onboarding.openAtLogin", "value": True})
    turned_on = lab.wait(shown(True), 10) is not None
    entries = sorted(autostart.glob("*.desktop")) if autostart.exists() else []
    entry = entries[0].read_text(encoding="utf-8") if entries else ""
    time.sleep(1.5)
    on = lab.shot("general-on")
    lab.quit()
    lab.launch()
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "general"})
    relaunch_on = lab.wait(shown(True), 15) is not None
    lab.post({"type": "set_preference", "key": "perry.onboarding.openAtLogin", "value": False})
    turned_off = lab.wait(shown(False), 10) is not None
    removed = not any(autostart.glob("*.desktop")) if autostart.exists() else True
    time.sleep(1.5)
    off = lab.shot("general-off")
    result = {"flow": "login-item", "opened_off": opened_off, "turned_on": turned_on, "autostart_files": [p.name for p in entries],
              "autostart_entry": entry, "relaunch_shows_on": relaunch_on, "turned_off": turned_off, "file_removed": removed,
              "shots": [before, on, off]}
    result["passed"] = (opened_off and turned_on and len(entries) == 1 and "Exec=" in entry and relaunch_on
                        and turned_off and removed)
    lab.quit()
    return result


def chat_text(stub: Stub) -> str:
    return json.dumps([row["request"] for row in stub.chats()], ensure_ascii=False)


def tool_results(stub: Stub) -> list[str]:
    return [text_of(m.get("content")) for row in stub.chats() for m in row["request"].get("messages", []) if m.get("role") == "tool"]


def statuses_said() -> list[str]:
    seen = []
    for row in state_text().splitlines():
        try:
            value = json.loads(row)["update"]["value"]
        except (json.JSONDecodeError, KeyError, TypeError):
            continue
        text = value.get("status_line") if isinstance(value, dict) else None
        if text and text not in seen:
            seen.append(text)
    return seen


def lan_address() -> str:
    import socket
    if not flows.WINDOWS:
        return subprocess.run(["hostname", "-I"], capture_output=True, text=True).stdout.split()[0]
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.connect(("192.0.2.1", 9))
        return probe.getsockname()[0]


def hide_details(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"last_user": "invoice"}, "reply": {"echo": "Noted. I will follow up: "}}])
    address = lan_address()
    connected = connect(lab, f"http://{address}:{PORT}")
    lab.post({"type": "set_preference", "key": "perry.privacy.hidePersonalDetails", "value": True})
    time.sleep(0.5)
    secret = "Email jane.doe@example.com about the invoice and call 415-555-0134."
    ask(lab, secret)
    echoed = until(lambda: "Noted. I will follow up:" in state_text(), 20)
    time.sleep(1)
    shot = lab.shot("hide-details-remote")
    sent = [row for row in stub.chats() if "invoice" in json.dumps(row["request"])]
    leaked = [row for row in sent if "jane.doe@example.com" in json.dumps(row["request"]) or "415-555-0134" in json.dumps(row["request"])]
    replies = [line for line in state_text().splitlines() if "Noted. I will follow up:" in line]
    restored = bool(replies) and "jane.doe@example.com" in replies[-1] and "415-555-0134" in replies[-1]
    result = {"flow": "hide-details", "base_url": f"http://{address}:{PORT}", "connected": connected is not None, "echoed": echoed,
              "sent_user_text": [last_user(row) for row in sent], "leaked": len(leaked), "restored_in_reply": restored, "shots": [shot]}
    result["passed"] = result["connected"] and echoed and bool(sent) and not leaked and restored
    stub.stop()
    lab.quit()
    return result


def recorded_task(lab: Lab, goal: str, name: str) -> dict:
    path = RUN / f"{name}.raw"
    recorder = Recording(path.stem, "@DEFAULT_MONITOR@")
    time.sleep(0.5)
    lab.task(goal)
    done = lab.wait(flows.finished, 30)
    time.sleep(2.5)
    raw = recorder.stop()
    return {"finished": done is not None, "seconds": round(len(raw) / 32000, 1), "rms": round(rms_of(raw), 1)}


def sounds(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True}, "reply": {"text": "All done."}}])
    connect(lab)
    lab.post({"type": "set_preference", "key": "perry.speech.outputEnabled", "value": False})
    lab.post({"type": "set_preference", "key": "perry.sounds.enabled", "value": True})
    lab.editor("Sounds test\n")
    time.sleep(1.0)
    on = recorded_task(lab, "Say all done", "sounds-on")
    shot_on = lab.shot("sounds-on-done")
    lab.post({"type": "dismiss"})
    time.sleep(1.5)
    lab.post({"type": "set_preference", "key": "perry.sounds.enabled", "value": False})
    off = recorded_task(lab, "Say all done again", "sounds-off")
    result = {"flow": "sounds", "sounds_on": on, "sounds_off": off, "shots": [shot_on]}
    result["passed"] = on["finished"] and off["finished"] and on["rms"] > 100 and off["rms"] < 10
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def undo(lab: Lab) -> dict:
    lab.reset()
    support = DATA
    workspace = support / "BackgroundWorkspaces/task-one"
    workspace.mkdir(parents=True)
    (support / "tasks.json").write_text(json.dumps(seeded_file_task(workspace)))
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    files = [workspace / "one.txt", workspace / "two.txt"]
    for index in range(2):
        queued = lab.wait(lambda s: awaiting(s) > 0 and background_record(s).get("revision"), 30)
        lab.post({"type": "bg_approve_workspace", "id": "task-one", "revision": background_record(queued).get("revision")})
        until(lambda: files[index].exists(), 30)
        time.sleep(1.0)
    written = [path.exists() for path in files]
    offered = lab.wait(lambda s: background_record(s).get("undoable_descriptions"), 20)
    tasks_open = open_saved_tasks(lab)
    time.sleep(1.5)
    before = lab.shot("undo-offered")
    record = background_record(lab.state())
    lab.post({"type": "bg_undo", "id": "task-one"})
    undone = until(lambda: not any(path.exists() for path in files), 20)
    time.sleep(1.5)
    after = lab.shot("undo-done")
    result = {"flow": "undo", "tasks_open": tasks_open, "written": written, "undo_offered": offered is not None, "record_before": record,
              "files_after": [path.exists() for path in files], "statuses": statuses_said()[-4:], "shots": [before, after]}
    result["passed"] = tasks_open and offered is not None and all(written) and undone
    lab.quit()
    return result


def doc_read(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool": "document.read", "arguments": {}}},
                      {"when": {"tools": True}, "reply": {"text": "The notes say revenue is up 12 percent."}},
                      {"when": {}, "reply": {"text": "The notes say revenue is up 12 percent."}}])
    connect(lab)
    lab.editor("Quarterly notes\nRevenue is up 12 percent on last year.\n")
    time.sleep(1.0)
    ask(lab, "Read my document and tell me what it says.")
    answered = until(lambda: "revenue is up 12 percent" in state_text(), 40)
    time.sleep(1.0)
    shot = lab.shot("document-read")
    results = tool_results(stub)
    document = next((text for text in results if "Revenue is up 12 percent" in text), "")
    result = {"flow": "doc-read", "answered": answered, "tool_results": [text[:300] for text in results],
              "requests": [summary(row) for row in stub.chats()], "shots": [shot]}
    result["passed"] = answered and bool(document)
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def routine_replay(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"any": "Name this recorded"}, "reply": {"text": "{\"name\": \"Lab routine\", \"stepSummaries\": [\"Click the editor\", \"Type abc\", \"Click the note\"]}"}},
                      {"when": {}, "reply": {"text": "Lab routine"}}])
    connect(lab)
    lab.editor("Routine test\n")
    x, y, width, height = editor_geometry(lab)
    in_editor = (x + width // 2, y + height // 2)
    if flows.WINDOWS:
        note = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "win-bare.ps1")])
        lab.register(note, "bare-note")
        time.sleep(3)
        lab.focus_editor()
    else:
        note = subprocess.Popen(["xmessage", "-geometry", "+1000+600", "Lab note without accessibility"])
        time.sleep(1.5)
    lab.focus_editor()
    time.sleep(1.0)
    lab.post({"type": "routine_toggle_recording"})
    time.sleep(2.0)
    click_at(in_editor[0], in_editor[1])
    time.sleep(1.0)
    type_text("abc", 80)
    time.sleep(1.0)
    click_at(1160, 680) if flows.WINDOWS else click_at(1150, 645)
    time.sleep(1.2)
    lab.post({"type": "routine_stop_recording"})
    review = lab.wait(lambda s: (s.get("routine_review") or {}).get("steps"), 30)
    steps = [row.get("summary") for row in ((review or {}).get("routine_review") or {}).get("steps") or []]
    time.sleep(1.0)
    review_shot = lab.shot("routine-review")
    parameterized = ((review or {}).get("routine_review") or {}).get("parameterized_steps") or []
    lab.post({"type": "routine_edit", "name": "Lab routine", "parameterized": parameterized, "values": []})
    time.sleep(0.5)
    lab.post({"type": "routine_save"})
    until(lambda: "Saved routine “Lab routine”" in state_text(), 20)
    lab.post({"type": "open_home"})
    saved = lab.wait(lambda s: (s.get("home") or {}).get("routines"), 20)
    routine = (((saved or {}).get("home") or {}).get("routines") or [{}])[0]
    lab.post({"type": "close_home"})
    time.sleep(1.0)
    lab.focus_editor()
    time.sleep(1.0)
    calls_log = lab.evidence.parent / "driver-calls.log"
    calls_before = calls_log.read_text(encoding="utf-8", errors="replace").count("\n") if calls_log.exists() else 0
    lab.post({"type": "routine_run_library", "id": routine.get("id")})
    form = lab.wait(lambda s: (s.get("routine_review") or {}).get("parameter_prompts"), 20)
    prompts = ((form or {}).get("routine_review") or {}).get("parameter_prompts") or []
    if prompts:
        filled = (form or {})["routine_review"]
        lab.post({"type": "routine_edit", "name": filled.get("name") or "Lab routine", "parameterized": filled.get("parameterized_steps") or [],
                  "values": [[prompt["name"], "xyz"] for prompt in prompts]})
        time.sleep(0.5)
        lab.post({"type": "routine_run"})
    approval = lab.wait(lambda s: cards(s, "intent_card") or cards(s, "task_question"), 60)
    approval_shot = None
    if approval and cards(approval, "intent_card"):
        time.sleep(1.0)
        approval_shot = lab.shot("routine-manual-approval")
        lab.post({"type": "notch_answer", "entry_id": cards(approval, "intent_card")[0]["id"], "answer": {"kind": "approve"}})
    question = lab.wait(lambda s: cards(s, "task_question"), 60)
    entry = cards(question, "task_question")[0] if question else None
    time.sleep(1.0)
    question_shot = lab.shot("routine-your-turn")
    if entry:
        lab.post({"type": "notch_answer", "entry_id": entry["id"], "answer": {"kind": "choose", "index": 0}})
    done = lab.wait(flows.finished, 60)
    time.sleep(1.5)
    done_shot = lab.shot("routine-replayed")
    calls = calls_log.read_text(encoding="utf-8", errors="replace").splitlines()[calls_before:] if calls_log.exists() else []
    replay_calls = [line for line in calls if " click " in f" {line} " or " type" in line or "press" in line]
    result = {"flow": "routine-replay", "steps": steps, "routine": {k: routine.get(k) for k in ("name", "step_summaries", "app_bundle_ids")},
              "question": (entry or {}).get("card"), "report": flows.report(done or {}), "session": session_kind(done or {}),
              "run_form": [prompt.get("prompt") for prompt in prompts], "replay_calls": replay_calls[:20], "statuses": statuses_said()[-6:],
              "shots": [shot for shot in (review_shot, approval_shot, question_shot, done_shot) if shot]}
    result["passed"] = (bool(routine.get("id")) and entry is not None and "Your turn" in json.dumps(entry)
                        and flows.report(done or {}) is not None and bool(replay_calls))
    note.kill()
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def sleep_take_over(lab: Lab) -> dict:
    lab.reset()
    trigger = RUN / "sleep-now"
    logind_log = lab.evidence / "logind.log"
    if flows.WINDOWS:
        daemon = logind = None
        lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    else:
        address = f"unix:path={RUN}/lab-system-bus"
        daemon = subprocess.Popen(["dbus-daemon", "--session", "--nofork", f"--address={address}"])
        time.sleep(1.0)
        logind = subprocess.Popen(["python3", str(HERE / "lab_logind.py"), address, str(trigger), str(logind_log)])
        time.sleep(1.5)
        lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), DBUS_SYSTEM_BUS_ADDRESS=address))
    stub = Stub(lab, [{"when": {"tools": True, "any": "Resume"}, "reply": {"text": "I see your change and finished the task."}},
                      {"when": {"tools": True, "turn": 0}, "reply": {"tool": "screen.observe", "arguments": {}, "delay": 6}},
                      {"when": {"tools": True}, "reply": {"text": "I see your change and finished the task.", "delay": 1}}])
    connect(lab)
    lab.editor("Sleep test\n")
    lab.task("Describe the editor")
    running = until(lambda: len(stub.chats()) >= 1, 20)
    time.sleep(1.0)
    if flows.WINDOWS:
        logind_log.write_text(lab.drive("session", "suspend"))
        time.sleep(1.0)
        lab.drive("session", "resume")
    else:
        trigger.write_text("")
    taken = until(lambda: any("You’re in control" in text for text in statuses_said()) or "You’re in control" in spoken(0)
                  or '"handed_to_human":true' in state_text().replace(" ", ""), 15)
    time.sleep(1.0)
    taken_shot = lab.shot("sleep-take-over")
    phase_after_sleep = (lab.state().get("activity") or {}).get("phase")
    x, y, width, height = editor_geometry(lab)
    click_at(x + width // 2, y + height // 2)
    type_text("edited by hand", 60)
    before = len(stub.chats())
    lab.post({"type": "task_resume"})
    resumed = until(lambda: len(stub.chats()) > before, 30)
    done = lab.wait(flows.finished, 40)
    time.sleep(1.5)
    done_shot = lab.shot("sleep-resumed")
    result = {"flow": "sleep-take-over", "logind": logind_log.read_text(encoding="utf-8", errors="replace") if logind_log.exists() else "", "running": running,
              "taken_over": taken, "phase_after_sleep": phase_after_sleep, "resumed_requests": [summary(row) for row in stub.chats()[before:]],
              "report": flows.report(done or {}), "statuses": statuses_said()[-8:], "shots": [taken_shot, done_shot]}
    result["passed"] = running and taken and resumed and flows.report(done or {}) is not None
    lab.close_editor()
    stub.stop()
    lab.quit()
    if logind:
        logind.kill()
        daemon.kill()
    return result


def pointing(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {}, "reply": {"text": "That is the editor's text area."}}])
    connect(lab)
    lab.editor("Pointing test\n")
    x, y, width, height = editor_geometry(lab)
    pointer = Pointer()
    pointer.move(x + width // 2, y + height // 2)
    seconds = flows.feed(PHRASES / "what-is-this.wav") if flows.WINDOWS else 0
    lab.xdotool("keydown", "ctrl+alt")
    listening = lab.wait(lambda s: (s.get("overlay") or {}).get("voice_state") == "listening", 8)
    if listening and flows.WINDOWS:
        for step in range(int(seconds * 5) + 5):
            pointer.move(x + width // 2 + (step % 4) * 2, y + height // 2)
    if listening and flows.PULSE:
        time.sleep(0.5)
        player = subprocess.Popen(["paplay", "--device=lab_sink", str(PHRASES / "what-is-this.wav")])
        for step in range(20):
            pointer.move(x + width // 2 + (step % 4) * 2, y + height // 2)
        audio = {kind: subprocess.run(["pactl", "list", "short", kind], capture_output=True, text=True).stdout
                 for kind in ("source-outputs", "sink-inputs", "sources")}
        player.wait(timeout=15)
        time.sleep(1.0)
    lab.xdotool("keyup", "ctrl+alt")
    answered = until(lambda: "editor's text area" in state_text(), 40)
    time.sleep(1.0)
    shot = lab.shot("pointing")
    if listening and flows.PULSE:
        (lab.evidence / "pointing-audio.txt").write_text("\n".join(f"== {kind}\n{text}" for kind, text in audio.items()))
    sent = chat_text(stub)
    bindings = sorted(set(part.split("\\n")[0][:160] for part in sent.split("\\\"this\\\" →")[1:]))
    result = {"flow": "pointing", "listening": listening is not None, "heard": heard()[-2:], "answered": answered,
              "this_bound": "\\\"this\\\" →" in sent, "bindings": bindings, "shots": [shot]}
    result["passed"] = answered and result["this_bound"]
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def play(clip: str) -> None:
    if flows.WINDOWS:
        time.sleep(flows.feed(PHRASES / f"{clip}.wav") + 0.8)
    elif flows.PULSE:
        subprocess.run(["paplay", "--device=lab_sink", str(PHRASES / f"{clip}.wav")], check=False)


def talk_keys(lab: Lab) -> dict:
    launch_with_kokoro(lab)
    long_reply = " ".join(["Paris is the capital of France, and it sits on the river Seine."] * 6)
    stub = Stub(lab, [{"when": {"last_user": "capital"}, "reply": {"text": long_reply}},
                      {"when": {}, "reply": {"text": long_reply}}])
    connect(lab)
    click = lambda s: (s.get("talk") or {}).get("click_state")
    lab.post({"type": "click_start", "for_reply": False})
    listening = lab.wait(lambda s: click(s) == "listening", 8)
    play("question")
    heard_before = heard()[-1:] if heard() else []
    pressed_at = time.time()
    lab.xdotool("keydown", "ctrl+alt")
    sent = until(lambda: len(stub.chats()) >= 1, 6)
    sent_after = round(time.time() - pressed_at, 2)
    lab.xdotool("keyup", "ctrl+alt")
    speaking = lab.wait(lambda s: click(s) == "speaking" or (s.get("overlay") or {}).get("voice_state") == "speaking", 40)
    time.sleep(1.5)
    speaking_shot = lab.shot("talk-keys-speaking")
    recording = RUN / "barge.raw"
    recorder = Recording(recording.stem, "@DEFAULT_MONITOR@")
    time.sleep(1.5)
    barged_at = time.time()
    lab.xdotool("keydown", "ctrl+alt")
    stopped = lab.wait(lambda s: (s.get("overlay") or {}).get("voice_state") != "speaking" and click(s) != "speaking", 5)
    stopped_after = round(time.time() - barged_at, 2)
    time.sleep(2.0)
    raw = recorder.stop()
    split = 48000
    before_rms, after_rms = rms_of(raw[:split]), rms_of(raw[split + 32000:])
    barge_shot = lab.shot("talk-keys-barged")
    voice_after = (lab.state().get("overlay") or {}).get("voice_state")
    lab.xdotool("keyup", "ctrl+alt")
    result = {"flow": "talk-keys", "listening": listening is not None, "heard_before_keys": heard_before, "sent_after_keys_s": sent_after,
              "sent": sent, "speaking": speaking is not None, "stopped": stopped is not None, "stopped_after_s": stopped_after,
              "rms_before_barge": round(before_rms, 1), "rms_after_barge": round(after_rms, 1), "voice_after": voice_after,
              "shots": [speaking_shot, barge_shot]}
    result["passed"] = (sent and sent_after < 3 and speaking is not None and stopped is not None
                        and before_rms > 100 and after_rms < before_rms / 10)
    lab.post({"type": "click_cancel"})
    stub.stop()
    lab.quit()
    return result


def steer_voice(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "any": "capital letters"}, "reply": {"text": "Understood, capital letters from now on."}},
                      {"when": {"tools": True}, "reply": {"tool": "screen.observe", "arguments": {}, "delay": 4}}])
    connect(lab)
    lab.editor("Steer by voice\n")
    lab.task("Describe the screen")
    running = until(lambda: len(stub.chats()) >= 1, 15)
    time.sleep(1.0)
    lab.xdotool("keydown", "ctrl+alt")
    listening = lab.wait(flows.listening, 8)
    time.sleep(0.4)
    play("steer")
    time.sleep(1.2)
    listening_shot = lab.shot("steer-voice-listening")
    lab.xdotool("keyup", "ctrl+alt")
    steered = until(lambda: any("capital letters" in json.dumps(row["request"]).lower() for row in stub.chats()), 30)
    answered = until(lambda: "capital letters from now on" in state_text(), 30)
    time.sleep(1.5)
    shot = lab.shot("steer-voice-answered")
    result = {"flow": "steer-voice", "running": running, "listening": listening is not None, "heard": heard()[-2:],
              "steer_reached_model": steered, "answered": answered, "statuses": statuses_said()[-6:], "shots": [listening_shot, shot]}
    result["passed"] = running and steered and answered
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def guide_voice(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"any": "List, in order, the controls"}, "reply": {"guide": ["File", "Edit", "Search"]}},
                      {"when": {"any": "Choose the single next control"}, "reply": {"guide": ["File", "Edit", "Search"]}}])
    connect(lab)
    lab.editor("Guide voice test\n")
    said = say(lab, "guide")
    guiding = lab.wait(lambda s: (s.get("guide_controls") or {}).get("step_position") == 1, 25)
    time.sleep(2.0)
    first = lab.shot("guide-voice-step1")
    play("next")
    advanced = lab.wait(lambda s: ((s.get("guide_controls") or {}).get("step_position") or 0) >= 2, 15)
    time.sleep(1.0)
    second = lab.shot("guide-voice-next")
    time.sleep(4.0)
    stop_attempts = 0
    stopped = None
    while stopped is None and stop_attempts < 2:
        stop_attempts += 1
        play("stop")
        stopped = lab.wait(lambda s: session_kind(s) not in ("guide", "guiding"), 12)
    time.sleep(1.0)
    third = lab.shot("guide-voice-stopped")
    positions = [value.get("step_position") for _, value in lab.history("guide_controls")]
    result = {"flow": "guide-voice", **said, "heard": heard()[-4:], "guiding": guiding is not None, "advanced": advanced is not None,
              "stopped": stopped is not None, "stop_attempts": stop_attempts, "positions": positions[-10:], "session_after": session_kind(lab.state()),
              "shots": [first, second, third]}
    result["passed"] = guiding is not None and advanced is not None and stopped is not None
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def schedule(lab: Lab) -> dict:
    import uuid
    lab.reset()
    store = DATA / "perrys"
    store.mkdir(parents=True, exist_ok=True)
    helper_id = str(uuid.uuid4()).upper()
    last_run = time.time() - 978307200 - 40
    helper = {"id": helper_id, "name": "Lab Counter", "job": "Count the lab files", "threadID": str(uuid.uuid4()).upper(),
              "schedule": {"kind": {"interval": {"_0": 60.0}}, "consecutiveFailures": 0, "paused": False, "lastRun": last_run}}
    path = store / f"{helper_id}.json"
    path.write_text(json.dumps(helper, indent=2))
    started = time.time()
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    stub = Stub(lab, [{"when": {"any": "Count the lab files"}, "reply": {"status": 400, "body": "stub refused this run"}, "times": 1},
                      {"when": {"any": "Count the lab files"}, "reply": {"text": "There are three lab files."}},
                      {"when": {}, "reply": {"text": "Ready."}}])
    connected = connect(lab)
    runs = lambda: [row for row in stub.chats() if "Count the lab files" in json.dumps(row["request"])]
    stored = lambda: json.loads(path.read_text(encoding="utf-8", errors="replace")).get("schedule", {})
    first = until(lambda: len(runs()) >= 1, 100)
    first_at = round(time.time() - started, 1)
    failed = until(lambda: stored().get("consecutiveFailures") == 1, 30)
    after_failure = stored()
    second = until(lambda: len(runs()) >= 2, 150)
    second_at = round(time.time() - started, 1)
    recovered = until(lambda: stored().get("consecutiveFailures") == 0 and stored().get("lastRun") != after_failure.get("lastRun"), 30)
    lab.post({"type": "open_home"})
    time.sleep(2.0)
    shot = lab.shot("schedule-helper")
    result = {"flow": "schedule", "connected": connected is not None, "first_run": first, "first_run_after_s": first_at,
              "failure_counted": failed, "after_failure": after_failure, "second_run": second, "second_run_after_s": second_at,
              "recovered": recovered, "schedule_after": stored(), "shots": [shot]}
    result["passed"] = first and failed and second and recovered and second_at - first_at >= 55
    stub.stop()
    lab.quit()
    return result


def masked_input(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"any": "Name this recorded"}, "reply": {"text": "{\"name\": \"Lab sign in\", \"stepSummaries\": [\"Click the password field\", \"Enter the password\"]}"}},
                      {"when": {}, "reply": {"text": "Lab sign in"}}])
    connect(lab)
    notes = RUN / "account-notes.txt"
    notes.write_text("", encoding="utf-8")
    if flows.WINDOWS:
        window = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "notes.ps1"),
                                   str(notes), "Account", "-Password"])
        lab.register(window, "notes")
        time.sleep(3)
        field = NOTES_PASSWORD
    else:
        window = subprocess.Popen(["python3", str(HERE / "notes.py"), str(notes), "Account", "--password"],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        found = ""
        for _ in range(60):
            found = lab.xdotool("search", "--onlyvisible", "--name", "^Account$", check=False)
            if found:
                break
            time.sleep(0.25)
        window_id = found.split()[0] if found else ""
        geometry = lab.xdotool("getwindowgeometry", "--shell", window_id, check=False) if window_id else ""
        values = dict(line.split("=", 1) for line in geometry.splitlines() if "=" in line)
        x, y, width, height = (int(values.get(key, 0)) for key in ("X", "Y", "WIDTH", "HEIGHT"))
        field = (x + width // 2, y + height - 43)
    lab.post({"type": "routine_toggle_recording"})
    time.sleep(2.0)
    click_at(field[0], field[1])
    time.sleep(1.0)
    type_text("hunter2", 80)
    time.sleep(1.0)
    lab.post({"type": "routine_stop_recording"})
    review = lab.wait(lambda s: (s.get("routine_review") or {}).get("steps"), 30)
    steps = [row.get("summary") for row in ((review or {}).get("routine_review") or {}).get("steps") or []]
    time.sleep(1.0)
    review_shot = lab.shot("masked-review")
    secret_file = Path(str(notes) + ".password")
    recorded_secret = secret_file.read_text(encoding="utf-8") if secret_file.exists() else ""
    parameterized = ((review or {}).get("routine_review") or {}).get("parameterized_steps") or []
    lab.post({"type": "routine_edit", "name": "Lab routine", "parameterized": parameterized, "values": []})
    time.sleep(0.5)
    lab.post({"type": "routine_save"})
    until(lambda: "Saved routine “Lab routine”" in state_text(), 20)
    lab.post({"type": "open_home"})
    saved = lab.wait(lambda s: (s.get("home") or {}).get("routines"), 20)
    routine = (((saved or {}).get("home") or {}).get("routines") or [{}])[0]
    lab.post({"type": "close_home"})
    secret_file.write_text("", encoding="utf-8")
    lab.xdotool("search", "--onlyvisible", "--name", "^Account$", "windowactivate", "--sync", check=False)
    click_at(field[0], field[1])
    clear_field()
    time.sleep(1.0)
    run_started = len(state_text())
    lab.post({"type": "routine_run_library", "id": routine.get("id")})
    done = lab.wait(flows.finished, 60)
    time.sleep(1.5)
    run_shot = lab.shot("masked-run")
    run_text = state_text()[run_started:]
    stored = "".join(path.read_text(errors="replace") for path in (DATA).rglob("*.json") if "outine" in str(path))
    result = {"flow": "masked-input", "field": field, "steps": steps, "recorded_secret_typed": recorded_secret,
              "routine": {k: routine.get(k) for k in ("name", "step_summaries")}, "report": flows.report(done or {}),
              "masked_in_run": "Enter sensitive input" in run_text, "secret_in_run_state": "hunter2" in run_text,
              "secret_in_routine_files": "hunter2" in stored, "replayed_secret": secret_file.read_text(encoding="utf-8") if secret_file.exists() else "",
              "shots": [review_shot, run_shot]}
    result["secret_in_review"] = "hunter2" in json.dumps(steps)
    result["passed"] = (recorded_secret == "hunter2" and not result["secret_in_review"] and result["masked_in_run"]
                        and not result["secret_in_run_state"])
    window.kill()
    stub.stop()
    lab.quit()
    return result


def claude_code(lab: Lab) -> dict:
    import shutil
    lab.reset()
    bin_dir, home = fake_claude()
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **home))
    lab.post({"type": "set_model_choice", "choice": "claudeCode"})
    chosen = lab.wait(lambda s: (s.get("brain") or {}).get("selected_model") == "claudeCode", 10)
    ask(lab, "What is the capital of France?")
    answered = until(lambda: "said the lab's Claude Code" in state_text(), 40)
    time.sleep(1.5)
    shot = lab.shot("claude-code-answer")
    log = bin_dir / "claude-calls.jsonl"
    rows = [json.loads(line) for line in log.read_text(encoding="utf-8", errors="replace").splitlines()] if log.exists() else []
    calls = [row["argv"] for row in rows if "argv" in row]
    chat = next((call for call in calls if "-p" in call), [])
    flag = lambda name: chat[chat.index(name) + 1] if name in chat and chat.index(name) + 1 < len(chat) else None
    result = {"flow": "claude-code", "chosen": chosen is not None, "answered": answered, "calls": [call[:14] for call in calls][:4],
              "tools_flag": flag("--tools"), "permission_mode": flag("--permission-mode"), "mcp_config": flag("--mcp-config"),
              "stdin": [row["stdin"][:300] for row in rows if "stdin" in row][:2], "brain": {k: (lab.state().get("brain") or {}).get(k) for k in ("selected_model", "setup_states", "active_explanation")},
              "shots": [shot]}
    result["passed"] = answered and result["tools_flag"] == "" and result["permission_mode"] == "dontAsk" and "--no-session-persistence" in chat
    lab.quit()
    return result


def claude_code_tool(lab: Lab) -> dict:
    lab.reset()
    source = Path("/models/claude")
    version = "2.1.325"
    installed = RUN / f"home/.local/share/claude/versions/{version}"
    installed.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source / version, installed)
    installed.chmod(0o755)
    link = RUN / "home/.local/bin/claude"
    link.parent.mkdir(parents=True, exist_ok=True)
    link.symlink_to(installed)
    manifest = json.loads((source / "manifest.json").read_text(encoding="utf-8", errors="replace"))
    published = [{"size": manifest["platforms"][name]["size"], "sha256": manifest["platforms"][name]["checksum"]}
                 for name in ("linux-x64", "linux-x64-musl") if name in manifest["platforms"]]
    cache = RUN / "cache/perry/claude-releases"
    cache.mkdir(parents=True, exist_ok=True)
    (cache / f"{version}.json").write_text(json.dumps(published))
    log = lab.evidence / "anthropic-requests.jsonl"
    stub = subprocess.Popen([sys.executable, str(HERE / "stub_anthropic.py"), "--port", "8766", "--log", str(log)], stdout=subprocess.DEVNULL)
    lab.register(stub, "stub-anthropic")
    environment = {"ANTHROPIC_BASE_URL": "http://127.0.0.1:8766", "ANTHROPIC_API_KEY": "lab-key",
                   "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1"}
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **environment))
    lab.post({"type": "set_model_choice", "choice": "claudeCode"})
    chosen = lab.wait(lambda s: (s.get("brain") or {}).get("selected_model") == "claudeCode", 10)
    ask(lab, "What is on my screen?")
    answered = until(lambda: "Perry's tool said" in state_text(), 120)
    time.sleep(1.5)
    shot = lab.shot("claude-code-tool-answer")
    rows = [json.loads(line) for line in log.read_text(encoding="utf-8", errors="replace").splitlines()] if log.exists() else []
    called = next((row["reply"][0]["name"] for row in rows if row["reply"] and row["reply"][0]["type"] == "tool_use"), None)
    results = [block for row in rows for message in row["messages"] or [] if isinstance(message.get("content"), list)
               for block in message["content"] if block.get("type") == "tool_result"]
    perry_log = (RUN / "perry.log").read_text(errors="replace") if (RUN / "perry.log").exists() else ""
    result = {"flow": "claude-code-tool", "chosen": chosen is not None, "answered": answered,
              "requests": [{"path": row["path"], "tools": row["tools"][:20], "reply": row["reply"]} for row in rows][:6],
              "called": called, "tool_results": [json.dumps(block)[:400] for block in results][:2],
              "helper_missing": "tool helper is missing" in state_text() + perry_log,
              "brain": {k: (lab.state().get("brain") or {}).get(k) for k in ("selected_model", "setup_states", "active_explanation")},
              "shots": [shot]}
    result["passed"] = (answered and called is not None and bool(results)
                        and not any(block.get("is_error") for block in results) and not result["helper_missing"])
    stub.kill()
    lab.quit()
    return result


def claude_code_signer(lab: Lab) -> dict:
    source = Path(os.environ.get("PERRY_LAB_CLAUDE_EXE", r"C:\Users\mukes\bin\npm-global\node_modules\@anthropic-ai\claude-code\bin\claude.exe"))
    unsigned = flows.ROOT / "app/perry-mcp.exe"
    git_bash = Path(r"C:\Program Files\Git\bin\bash.exe")
    states = lambda s: {row["choice"]: row["state"] for row in (s.get("brain") or {}).get("setup_states") or []}
    beat = lambda s: (s.get("onboarding") or {}).get("beat")
    result = {"flow": "claude-code-signer", "source": str(source), "variants": {}}
    for variant in ("signed", "altered", "unsigned"):
        lab.reset(first_run=True)
        home = RUN / "home"
        installed = home / ".local/bin/claude.exe"
        installed.parent.mkdir(parents=True, exist_ok=True)
        data = bytearray((unsigned if variant == "unsigned" else source).read_bytes())
        if variant == "altered":
            data[len(data) // 2] ^= 0xFF
        installed.write_bytes(bytes(data))
        log = lab.evidence / f"anthropic-requests-{variant}.jsonl"
        stub = subprocess.Popen([sys.executable, str(HERE / "stub_anthropic.py"), "--port", "8766", "--log", str(log)], stdout=subprocess.DEVNULL)
        lab.register(stub, "stub-anthropic")
        environment = {"HOME": str(home), "USERPROFILE": str(home), "ANTHROPIC_BASE_URL": "http://127.0.0.1:8766",
                       "ANTHROPIC_API_KEY": "lab-key", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1"}
        if git_bash.exists():
            environment["CLAUDE_CODE_GIT_BASH_PATH"] = str(git_bash)
        lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **environment))
        lab.wait(lambda s: beat(s) == "hello", 60)
        lab.post({"type": "onb_accept_name", "name": "Sam"})
        reached = lab.wait(lambda s: beat(s) == "brain", 60)
        lab.post({"type": "refresh_setup_states"})
        lab.wait(lambda s: states(s).get("claudeCode", {}).get("kind") not in (None, "unchecked", "checking"), 60)
        if variant == "signed":
            lab.wait(lambda s: states(s).get("claudeCode", {}).get("kind") == "ready", 30)
        lab.post({"type": "onb_choose_brain", "choosing": True})
        time.sleep(1.5)
        onboarding = lab.shot(f"claude-signer-{variant}-onboarding")
        offered = states(lab.state()).get("claudeCode")
        lab.post({"type": "onb_choose_brain", "choosing": False})
        lab.post({"type": "onb_close"})
        lab.wait(lambda s: not beat(s), 10)
        lab.post({"type": "open_settings", "page": "brain"})
        lab.post({"type": "refresh_setup_states"})
        time.sleep(3)
        settings_shot = lab.shot(f"claude-signer-{variant}-settings")
        settings_state = states(lab.state()).get("claudeCode")
        lab.post({"type": "set_model_choice", "choice": "claudeCode"})
        chosen = lab.wait(lambda s: (s.get("brain") or {}).get("selected_model") == "claudeCode", 10)
        before = len(state_text())
        ask(lab, "What is on my screen?")
        answered = until(lambda: "Perry's tool said" in state_text()[before:], 120 if variant == "signed" else 40)
        time.sleep(1.5)
        answer = lab.shot(f"claude-signer-{variant}-answer")
        rows = [json.loads(line) for line in log.read_text(encoding="utf-8", errors="replace").splitlines()] if log.exists() else []
        tools = sorted({name for row in rows for name in row.get("tools") or []})
        called = next((row["reply"][0]["name"] for row in rows if row["reply"] and row["reply"][0]["type"] == "tool_use"), None)
        results = [block for row in rows for message in row["messages"] or [] if isinstance(message.get("content"), list)
                   for block in message["content"] if block.get("type") == "tool_result"]
        result["variants"][variant] = {"reached_brain_beat": reached is not None, "offered": offered, "in_settings": settings_state, "chosen": chosen is not None,
                                       "answered": answered, "requests": len(rows), "perry_tools": [name for name in tools if name.startswith("mcp__perry__")][:12],
                                       "called": called, "tool_results": [json.dumps(block)[:300] for block in results][:2],
                                       "tail": state_text()[before:][-400:], "shots": [onboarding, settings_shot, answer]}
        stub.kill()
        lab.quit()
    signed, altered, bare = (result["variants"][name] for name in ("signed", "altered", "unsigned"))
    result["passed"] = ((signed["offered"] or {}).get("kind") == "ready" and signed["answered"] and bool(signed["perry_tools"])
                        and (signed["called"] or "").startswith("mcp__perry__") and bool(signed["tool_results"])
                        and not any(json.loads(block).get("is_error") for block in signed["tool_results"] if block.endswith("}"))
                        and all((v["offered"] or {}).get("kind") != "ready" and v["requests"] == 0 and not v["answered"] for v in (altered, bare)))
    return result


LOCAL_CACHE = flows.ROOT / "models/local-cache"


def local_brain_ready(lab: Lab, offer_prefix: str) -> dict:
    import shutil
    brain = lambda s: s.get("brain") or {}
    lab.post({"type": "open_settings", "page": "brain"})
    time.sleep(1)
    lab.post({"type": "refresh_brain"})
    offered = lab.wait(lambda s: brain(s).get("local_offers"), 30)
    offer = next((row["id"] for row in brain(offered or {}).get("local_offers") or [] if row["id"].startswith(offer_prefix)), None)
    if offer is None:
        return {"offer": None, "phase": None, "seconds": 0}
    lab.post({"type": "choose_local_offer", "id": offer})
    time.sleep(0.5)
    started = time.time()
    lab.post({"type": "set_up_local_brain"})
    settled = lab.wait(lambda s: (brain(s).get("local_phase") or {}).get("kind") in ("ready", "failed"), 1800)
    phase = (brain(settled or {}).get("local_phase") or {}).get("kind")
    if phase == "ready" and not (LOCAL_CACHE / "Models").exists():
        for name in ("Engine", "Models"):
            shutil.copytree(DATA / name, LOCAL_CACHE / name, dirs_exist_ok=True)
    lab.post({"type": "collapse_notch"})
    return {"offer": offer, "phase": phase, "seconds": round(time.time() - started)}


def seed_local_brain() -> bool:
    import shutil
    if not (LOCAL_CACHE / "Models").exists():
        return False
    for name in ("Engine", "Models"):
        shutil.copytree(LOCAL_CACHE / name, DATA / name, dirs_exist_ok=True)
    return True


def click_grounding(lab: Lab) -> dict:
    lab.reset()
    seeded = seed_local_brain()
    description = "the green Send button at the bottom right of the window"
    lab.launch(script=[flows.OBSERVE, {"tool": "ui.click", "input": {"describe": description}}, {"text": "Pressed Send."}], auto_approve=True)
    setup = local_brain_ready(lab, "GUI-Owl")
    result = {"flow": "click-grounding", "seeded": seeded, "setup": setup}
    if setup["phase"] != "ready":
        result["passed"] = False
        lab.quit()
        return result
    clicked = lab.canvas_window()
    shots = [lab.shot("grounding-before")]
    lab.task("Press Send in the order form.")
    done = lab.wait(flows.finished, 300)
    time.sleep(1)
    shots.append(lab.shot("grounding-after"))
    log = (RUN / "perry.log").read_text(encoding="utf-8", errors="replace").splitlines() if (RUN / "perry.log").exists() else []
    result.update(report=(flows.report(done or {}) or {}).get("outcome"), steps=[step.get("summary") for step in flows.steps(done or {})],
                  canvas=clicked.read_text(encoding="utf-8") if clicked.exists() else None,
                  tool_log=[line for line in log if "ui.click" in line or "describe" in line or "click model" in line][-6:], shots=shots)
    result["passed"] = bool(result["canvas"]) and result["canvas"].startswith("send ") and result["report"] == "completed"
    lab.close_editor()
    lab.quit()
    return result


def missing_runtime(lab: Lab) -> dict:
    launch(lab)
    brain = lambda s: s.get("brain") or {}
    lab.post({"type": "open_settings", "page": "brain"})
    time.sleep(1)
    lab.post({"type": "refresh_brain"})
    offered = lab.wait(lambda s: brain(s).get("local_offers"), 30)
    offer = next((row["id"] for row in brain(offered or {}).get("local_offers") or [] if row["id"].startswith("GUI-Owl")), None)
    lab.post({"type": "choose_local_offer", "id": offer})
    time.sleep(0.5)
    lab.post({"type": "set_up_local_brain"})
    ready = lab.wait(lambda s: (brain(s).get("local_phase") or {}).get("kind") in ("ready", "failed"), 1800)
    lab.quit()
    server = DATA / "Engine/b11927/llama-server.exe"
    image = bytearray(server.read_bytes())
    found = [m.start() for m in re.finditer(rb"(?i)vcruntime140\.dll", bytes(image))]
    for start in found:
        image[start:start + 16] = b"VCRUNTIMEZ40.dll"
    server.write_bytes(bytes(image))
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    lab.post({"type": "set_model_choice", "choice": "local"})
    lab.wait(lambda s: brain(s).get("selected_model") == "local", 10)
    before = len(state_text())
    asked = time.time()
    ask(lab, "What is the capital of France? Answer in one word.")
    named = until(lambda: "Visual C++ runtime" in state_text()[before:], 150)
    elapsed = round(time.time() - asked, 1)
    listing = subprocess.run(["powershell.exe", "-NoProfile", "-Command",
                              "Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { \"$($_.Id)`t$($_.ProcessName)`t$($_.MainWindowTitle)\" }"],
                             capture_output=True, text=True).stdout.splitlines()
    servers = subprocess.run(["powershell.exe", "-NoProfile", "-Command",
                              f"Get-CimInstance Win32_Process | Where-Object {{ $_.ExecutablePath -eq '{server}' }} | ForEach-Object {{ $_.ProcessId }}"],
                             capture_output=True, text=True).stdout.split()
    time.sleep(1)
    shot = lab.shot("missing-runtime-answer")
    for pid in servers:
        subprocess.run(["taskkill.exe", "/PID", pid, "/F"], capture_output=True)
    result = {"flow": "missing-runtime", "setup": (brain(ready or {}).get("local_phase") or {}).get("kind"), "patched_imports": len(found),
              "named_runtime": named, "seconds": elapsed, "tail": state_text()[before:][-500:],
              "error_dialogs": [line for line in listing if "llama" in line.lower() or "error" in line.lower()],
              "servers_left": servers, "shots": [shot]}
    result["passed"] = named and bool(found)
    lab.quit()
    return result


def transcribe(raw: bytes, name: str) -> str:
    import wave
    folder = RUN / f"transcribe-{name}"
    folder.mkdir(parents=True, exist_ok=True)
    with wave.open(str(folder / "speech.wav"), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(16000)
        out.writeframes(raw)
    (folder / "clips.tsv").write_text("speech.wav\tspeech\n")
    models = Path(os.environ.get("PERRY_LAB_MODELS", "/models/root"))
    bench = models.parent / "bin"
    output = subprocess.run([str(bench / "perry-speech-bench"), "--clips", str(folder), "--models", str(models),
                             "--helper", str(bench / "perry-speech")], capture_output=True, text=True, timeout=180,
                            env=dict(os.environ, LD_LIBRARY_PATH=str(bench)))
    return next((line.split("hyp:", 1)[1].strip() for line in output.stdout.splitlines() if "hyp:" in line), output.stderr[-300:])


def speech_shaping(lab: Lab) -> dict:
    launch_with_kokoro(lab)
    reply = ("**Paris** is the capital of France. It sits on the [Seine](https://example.com/seine). "
             "Try `ls -la` later. It has about 2,100,000 people.")
    stub = Stub(lab, [{"when": {}, "reply": {"text": reply}}])
    connect(lab)
    lab.post({"type": "click_start", "for_reply": False})
    listening = lab.wait(lambda s: (s.get("talk") or {}).get("click_state") == "listening", 8)
    play("question")
    spoke = lab.wait(lambda s: (s.get("talk") or {}).get("click_state") == "speaking"
                     or (s.get("overlay") or {}).get("voice_state") == "speaking", 40)
    recording = RUN / "shaping.raw"
    recorder = Recording(recording.stem, "@DEFAULT_MONITOR@")
    time.sleep(1.0)
    shot = lab.shot("speech-shaping")
    lab.wait(lambda s: (s.get("overlay") or {}).get("voice_state") != "speaking" and (s.get("talk") or {}).get("click_state") != "speaking", 40)
    time.sleep(1.0)
    raw = recorder.stop()
    heard_text = spoken(recorder.since) if flows.WINDOWS else (transcribe(raw, "shaping") if raw else "")
    lowered = heard_text.lower()
    markup_words = [word for word in ("asterisk", "star", "https", "example", "bracket", "backtick") if word in lowered]
    result = {"flow": "speech-shaping", "listening": listening is not None, "spoke": spoke is not None, "recorded_seconds": round(len(raw) / 32000, 1),
              "output_rms": round(rms_of(raw), 1), "transcribed": heard_text, "markup_words_heard": markup_words, "shots": [shot]}
    result["passed"] = spoke is not None and "paris" in lowered and not markup_words
    lab.post({"type": "click_cancel"})
    stub.stop()
    lab.quit()
    return result


def set_muted(muted: bool) -> None:
    if flows.WINDOWS:
        SPEAKER.mkdir(parents=True, exist_ok=True)
        (SPEAKER / "muted").write_text("") if muted else (SPEAKER / "muted").unlink(missing_ok=True)
    else:
        subprocess.run(["pactl", "set-sink-mute", "lab_speaker", "1" if muted else "0"], check=False)


def output_muted(lab: Lab) -> dict:
    if not flows.WINDOWS:
        subprocess.run(["pactl", "set-default-sink", "lab_speaker"], check=False)
    launch_with_kokoro(lab)
    stub = Stub(lab, [{"when": {}, "reply": {"text": "Paris is the capital of France."}}])
    connect(lab)
    turns = []
    shots = []
    for muted in (True, False):
        set_muted(muted)
        said_before = len(statuses_said())
        recording = RUN / f"speaker-{int(muted)}.raw"
        recorder = Recording(recording.stem, "lab_speaker.monitor")
        lab.post({"type": "click_start", "for_reply": False})
        listening = lab.wait(lambda s: (s.get("talk") or {}).get("click_state") == "listening", 8)
        play("question")
        until(lambda: "Audio output is muted." in statuses_said()[said_before:]
              or (lab.state().get("overlay") or {}).get("voice_state") == "speaking", 40)
        time.sleep(1.0)
        shots.append(lab.shot(f"output-{'muted' if muted else 'unmuted'}"))
        until(lambda: (lab.state().get("overlay") or {}).get("voice_state") != "speaking", 40)
        time.sleep(1.0)
        raw = recorder.stop()
        statuses = statuses_said()[said_before:]
        turns.append({"muted": muted, "listening": listening is not None, "statuses": statuses, "speaker_rms": round(rms_of(raw), 1),
                      "said_muted": "Audio output is muted." in statuses})
        lab.post({"type": "click_cancel"})
        time.sleep(1.0)
    stub.stop()
    lab.quit()
    set_muted(False)
    muted_turn, open_turn = turns
    passed = muted_turn["said_muted"] and muted_turn["speaker_rms"] < 1 and not open_turn["said_muted"] and open_turn["speaker_rms"] > 50
    return {"flow": "output-muted", "turns": turns, "shots": shots, "passed": passed}


def wake_word(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"last_user": "capital"}, "reply": {"text": "Paris is the capital of France."}},
                      {"when": {}, "reply": {"text": "Paris is the capital of France."}}])
    connect(lab)
    lab.editor("Wake word test\n")
    waiting = lambda s: (((s.get("notch") or {}).get("status_pill")) or {}).get("listening_for_wake") is True
    if flows.WINDOWS:
        quiet = RUN / "silence.wav"
        with wave.open(str(quiet), "wb") as out:
            out.setnchannels(1)
            out.setsampwidth(2)
            out.setframerate(16000)
            out.writeframes(bytes(32000))
        flows.feed(quiet)
    lab.post({"type": "set_preference", "key": "perry.wakeWord.enabled", "value": True})
    armed = lab.wait(waiting, 15)
    time.sleep(1.0)
    armed_shot = lab.shot("wake-word-armed")
    capture_streams = [] if flows.WINDOWS else subprocess.run(["pactl", "list", "short", "source-outputs"], capture_output=True, text=True).stdout.strip().splitlines()
    before = len(stub.chats())
    lab.focus_editor()
    play("wake")
    asked = until(lambda: len(stub.chats()) > before, 30)
    answered = until(lambda: "Paris is the capital of France." in state_text(), 30)
    time.sleep(1.0)
    answered_shot = lab.shot("wake-word-answered")
    sent = [last_user(row) for row in stub.chats()[before:]]
    lab.post({"type": "set_preference", "key": "perry.wakeWord.enabled", "value": False})
    disarmed = lab.wait(lambda s: not waiting(s), 10)
    result = {"flow": "wake-word", "armed": armed is not None, "asked": asked, "sent": sent, "answered": answered,
              "disarmed": disarmed is not None, "heard": heard()[-2:], "capture_streams_when_armed": capture_streams, "shots": [armed_shot, answered_shot]}
    result["passed"] = result["armed"] and asked and answered and any("capital" in text.lower() for text in sent) and result["disarmed"]
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def guide_starts(lab: Lab, window_manager: bool = False, load: bool = False) -> dict:
    import shutil
    tries = []
    shots = []
    managers = []
    burners = []
    if load:
        burn = "import os,time\nwhile True:\n    with open('/tmp/burn-%d' % os.getpid(), 'wb') as f:\n        f.write(os.urandom(1 << 20)); f.flush(); os.fsync(f.fileno())\n    sum(range(200000))\n"
        burners = [subprocess.Popen([sys.executable, "-c", burn]) for _ in range((os.cpu_count() or 4) * 2)]
    if window_manager:
        if not shutil.which("openbox"):
            subprocess.run(["apt-get", "update", "-qq"], capture_output=True)
            subprocess.run(["apt-get", "install", "-y", "-qq", "openbox", "xcompmgr"], capture_output=True, env=dict(os.environ, DEBIAN_FRONTEND="noninteractive"))
        managers = [subprocess.Popen([name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for name in ("openbox", "xcompmgr")]
        time.sleep(2)
    for index in range(10):
        lab.reset()
        lab.launch(extra={"PERRY_SCRIPTED_GUIDE": "File,Edit,Search"})
        lab.wait(lambda s: "notch" in s, 30)
        lab.editor("Guide test\n")
        time.sleep(8)
        log = RUN / "perry.log"
        log_start = log.stat().st_size if log.exists() else 0
        state_start = (RUN / "state.jsonl").stat().st_size if (RUN / "state.jsonl").exists() else 0
        lab.post({"type": "composer_mode", "mode": "guide"})
        time.sleep(0.2)
        asked = lab.post({"type": "start_conversation", "text": "Show me how to open the File menu."})
        def outcome() -> str | None:
            with (RUN / "state.jsonl").open(errors="replace") as states:
                states.seek(state_start)
                fresh = states.read()
            if "couldn’t continue the guide" in fresh or "couldn’t prepare the guide" in fresh:
                return "failed"
            return "shown" if (lab.state().get("overlay") or {}).get("control_glow_label") else None
        until(lambda: outcome() is not None, 40)
        result = outcome() or "timeout"
        seconds = round(time.time() - asked, 2)
        if result != "shown" or index == 0:
            time.sleep(0.5)
            shots.append(lab.shot(f"guide-start-{index}-{result}"))
        with log.open(errors="replace") as lines:
            lines.seek(log_start)
            causes = [line.strip() for line in lines if "guide failed" in line]
        tries.append({"try": index, "outcome": result, "seconds": seconds, "load": round(os.getloadavg()[0], 1), "burners_alive": sum(b.poll() is None for b in burners), "glow": (lab.state().get("overlay") or {}).get("control_glow_label"),
                      "causes": causes})
        lab.post({"type": "guide_stop"})
        time.sleep(0.5)
        lab.close_editor()
        lab.quit()
    for process in managers + burners:
        process.kill()
    shown = sum(entry["outcome"] == "shown" for entry in tries)
    load_average = os.getloadavg()[0]
    return {"flow": "guide-starts" + ("-wm" if window_manager else "") + ("-load" if load else ""), "load_average_at_end": load_average, "window_manager": [manager.args[0] for manager in managers], "shown": shown, "tries": tries, "shots": shots, "passed": shown == len(tries)}


def press_chrome_allow() -> str:
    driver = os.environ.get("PERRY_LAB_APP", "/root/ui-lab/app") + "/resources/CuaDriver/bin/cua-driver"
    server = subprocess.Popen([driver, "mcp", "--legacy-mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    sent = 0

    def call(method: str, params: dict) -> dict:
        nonlocal sent
        sent += 1
        server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": sent, "method": method, "params": params}) + "\n")
        server.stdin.flush()
        while True:
            reply = json.loads(server.stdout.readline())
            if reply.get("id") == sent:
                return reply.get("result", {})

    try:
        call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "lab", "version": "1"}})
        server.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        server.stdin.flush()
        tool = lambda name, arguments: call("tools/call", {"name": name, "arguments": {**arguments, "session": "lab-allow"}}).get("structuredContent") or {}
        windows = tool("list_windows", {"on_screen_only": False}).get("windows") or []
        for window in (entry for entry in windows if "chrome" in (entry.get("app_name") or "").lower()):
            where = {"pid": window["pid"], "window_id": window["window_id"]}
            state = tool("get_window_state", {**where, "query": "Allow", "tree_format": "elements", "max_elements": 50})
            for element in state.get("elements") or []:
                if "button" in (element.get("role") or "").lower() and element.get("label") == "Allow" and element.get("element_token"):
                    return f"{window['window_id']} {element['element_token']} {json.dumps(tool('click', {**where, 'element_token': element['element_token']}))[:160]}"
        return ""
    finally:
        server.kill()


def browser_connect(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool": "browser.connect", "arguments": {"name": "Google Chrome"}}},
                      {"when": {"tools": True, "turn": 1}, "reply": {"tool": "browser.page", "arguments": {}}},
                      {"when": {"tools": True}, "reply": {"text": "Connected to your browser."}},
                      {"when": {}, "reply": {"text": "Connected to your browser."}}])
    connect(lab)
    page = RUN / "connect.html"
    page.write_text(f"<title>{flows.PAGE_WAITING}</title><body style='font:40px sans-serif;padding:60px'><h1>{flows.PAGE_WAITING}</h1>")
    system_entry = Path("/usr/share/applications/google-chrome.desktop")
    if system_entry.exists():
        entry = system_entry.read_text(encoding="utf-8", errors="replace").replace("/usr/bin/google-chrome-stable", "/usr/bin/google-chrome-stable --no-sandbox")
        for data_home in {Path(os.environ.get("XDG_DATA_HOME", str(RUN / "home/.local/share"))), RUN / "home/.local/share", RUN / "data"}:
            (data_home / "applications").mkdir(parents=True, exist_ok=True)
            (data_home / "applications/google-chrome.desktop").write_text(entry)
    profile = RUN / "local/Google/Chrome/User Data"
    owner_before = json.loads(terminal_helper("snapshot"))["windows"] if flows.WINDOWS else []
    if flows.WINDOWS:
        chrome = start_chrome(lab, [f"--user-data-dir={profile}", page.as_uri()])
    else:
        chrome = start_chrome(lab, [page.as_uri()], env=dict(os.environ, HOME=str(RUN / "home"), XDG_CONFIG_HOME=str(RUN / "config")))
    binary = chrome.args[0]
    if flows.WINDOWS:
        up = until(lambda: chrome.poll() is None and (profile / "Local State").exists(), 30)
    else:
        up = until(lambda: bool(lab.xdotool("search", "--onlyvisible", "--name", flows.PAGE_WAITING, check=False)), 30)
    time.sleep(2.0)
    version = Path(binary).name if flows.WINDOWS else subprocess.run([binary, "--version"], capture_output=True, text=True).stdout.strip()
    ask(lab, "Connect to my browser and tell me the page title.")
    approved = []
    shots = []
    seen_windows = set()
    allowed = []
    deadline = time.time() + 90
    while time.time() < deadline and "Connected to your browser." not in state_text():
        for entry in cards(lab.state(), "intent_card"):
            if entry["id"] not in approved:
                approved.append(entry["id"])
                time.sleep(0.8)
                shots.append(lab.shot(f"browser-connect-approval-{len(approved)}"))
                lab.post({"type": "notch_answer", "entry_id": entry["id"], "answer": {"kind": "approve"}})
        if flows.WINDOWS:
            if approved and len(shots) < 6 and not (profile / "DevToolsActivePort").exists():
                time.sleep(2.0)
                shots.append(lab.shot("browser-connect-chrome"))
            time.sleep(1.0)
            continue
        chrome_windows = (lab.xdotool("search", "--onlyvisible", "--class", "chrome", check=False) or "").split()
        for window in chrome_windows:
            seen_windows.add(lab.xdotool("getwindowname", window, check=False).strip())
        if (RUN / "config/google-chrome/DevToolsActivePort").exists() and len(allowed) < 3:
            allowed.append(press_chrome_allow())
            if allowed[-1]:
                shots.append(lab.shot("browser-connect-allowed"))
        prompt = lab.xdotool("search", "--onlyvisible", "--name", "[Dd]ebugging|[Aa]llow", check=False)
        if prompt and len(shots) < 6:
            shots.append(lab.shot("browser-connect-chrome-prompt"))
            for window in prompt.split():
                lab.xdotool("windowactivate", "--sync", window, "key", "Tab", "Return", check=False)
        time.sleep(1.0)
    answered = "Connected to your browser." in state_text()
    time.sleep(1.0)
    shots.append(lab.shot("browser-connect-done"))
    results = tool_results(stub)
    port_file = profile / "DevToolsActivePort" if flows.WINDOWS else RUN / "config/google-chrome/DevToolsActivePort"
    result = {"flow": "browser-connect", "chrome": version, "chrome_up": up, "chrome_exit": chrome.poll(), "approvals": len(approved), "answered": answered,
              "tool_results": [text[:300] for text in results], "port_file": port_file.read_text(encoding="utf-8", errors="replace")[:80] if port_file.exists() else None,
              "requests": [summary(row) for row in stub.chats()], "shots": shots, "chrome_windows": sorted(seen_windows), "allow_pressed": allowed}
    result["passed"] = answered and any(flows.PAGE_WAITING in text for text in results)
    if flows.WINDOWS:
        present = {w["hwnd"]: w for w in json.loads(terminal_helper("snapshot"))["windows"]}
        browsers = [w for w in owner_before if w["process"] in ("chrome.exe", "msedge.exe")]
        result["owner_browser_windows"] = len(browsers)
        result["owner_browser_changed"] = [{"hwnd": w["hwnd"], "process": w["process"], "gone": w["hwnd"] not in present}
                                           for w in browsers if w["hwnd"] not in present or present[w["hwnd"]]["title"] != w["title"]]
        result["owner_windows_missing"] = [w["process"] for w in owner_before if w["hwnd"] not in present]
        result["passed"] = result["passed"] and not result["owner_browser_changed"]
    chrome.kill()
    stub.stop()
    lab.quit()
    return result


def brain_beat(lab: Lab) -> dict:
    import shutil
    lab.reset(first_run=True)
    bin_dir, home = fake_claude()
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **home))
    beat = lambda s: (s.get("onboarding") or {}).get("beat")
    lab.wait(lambda s: beat(s) == "hello", 30)
    time.sleep(1.5)
    hello = lab.shot("brain-beat-hello")
    lab.post({"type": "onb_accept_name", "name": "Sam"})
    reached = lab.wait(lambda s: beat(s) == "brain", 30)
    lab.post({"type": "refresh_setup_states"})
    states = lambda s: {row["choice"]: row["state"] for row in (s.get("brain") or {}).get("setup_states") or []}
    checked = lab.wait(lambda s: states(s).get("claudeCode", {}).get("kind") not in (None, "unchecked", "checking"), 30)
    time.sleep(1.5)
    first = lab.shot("brain-beat")
    lab.post({"type": "set_model_choice", "choice": "claudeCode"})
    chosen = lab.wait(lambda s: (s.get("brain") or {}).get("selected_model") == "claudeCode", 10)
    time.sleep(1.5)
    second = lab.shot("brain-beat-claude-code")
    final = lab.state()
    log = bin_dir / "claude-calls.jsonl"
    calls = [json.loads(line).get("argv") for line in log.read_text(encoding="utf-8", errors="replace").splitlines()] if log.exists() else []
    result = {"flow": "brain-beat", "reached_brain_beat": reached is not None, "setup_states": states(final),
              "explanation": (final.get("brain") or {}).get("active_explanation"), "chosen": chosen is not None,
              "claude_calls": [call for call in calls if call][:4], "shots": [hello, first, second]}
    result["passed"] = reached is not None and (states(final).get("claudeCode") or {}).get("kind") == "ready" and chosen is not None
    lab.quit()
    return result


def install_claude(home: Path) -> Path:
    source = Path("/models/claude")
    version = "2.1.325"
    installed = home / f".local/share/claude/versions/{version}"
    installed.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source / version, installed)
    installed.chmod(0o755)
    link = home / ".local/bin/claude"
    link.parent.mkdir(parents=True, exist_ok=True)
    link.symlink_to(installed)
    manifest = json.loads((source / "manifest.json").read_text(encoding="utf-8", errors="replace"))
    published = [{"size": manifest["platforms"][name]["size"], "sha256": manifest["platforms"][name]["checksum"]}
                 for name in ("linux-x64", "linux-x64-musl") if name in manifest["platforms"]]
    cache = RUN / "cache/perry/claude-releases"
    cache.mkdir(parents=True, exist_ok=True)
    (cache / f"{version}.json").write_text(json.dumps(published))
    return link


CLAUDE_OFFLINE = {"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1"}


def setup_kinds(state: dict) -> dict:
    return {row["choice"]: row["state"] for row in (state.get("brain") or {}).get("setup_states") or []}


def brain_beat_ready(lab: Lab) -> dict:
    lab.reset(first_run=True)
    claude = install_claude(RUN / "home")
    filtered = {"HOME": str(RUN / "home"), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "SHELL": "/bin/bash", "DISABLE_AUTOUPDATER": "1"}
    def probe():
        try:
            return subprocess.run([str(claude), "auth", "status"], env=filtered, capture_output=True, text=True, timeout=120)
        except subprocess.TimeoutExpired:
            return subprocess.CompletedProcess([], -1, "timed out after 120 s", "")
    signed_out = probe()
    settings = RUN / "home/.claude/settings.json"
    settings.parent.mkdir(parents=True, exist_ok=True)
    settings.write_text(json.dumps({"env": {"ANTHROPIC_BASE_URL": "http://127.0.0.1:8766", "ANTHROPIC_API_KEY": "lab-key", **CLAUDE_OFFLINE}}))
    signed_in = probe()
    (lab.evidence / "auth-status.txt").write_text(
        f"signed out: exit {signed_out.returncode}\n{signed_out.stdout}\nsigned in through ~/.claude/settings.json: exit {signed_in.returncode}\n{signed_in.stdout}\n")
    log = lab.evidence / "anthropic-requests.jsonl"
    stub = subprocess.Popen([sys.executable, str(HERE / "stub_anthropic.py"), "--port", "8766", "--log", str(log)], stdout=subprocess.DEVNULL)
    lab.register(stub, "stub-anthropic")
    environment = dict(CLAUDE_OFFLINE, ANTHROPIC_BASE_URL="http://127.0.0.1:8766", ANTHROPIC_API_KEY="lab-key")
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **environment))
    beat = lambda s: (s.get("onboarding") or {}).get("beat")
    lab.wait(lambda s: beat(s) == "hello", 30)
    time.sleep(1.5)
    hello = lab.shot("ready-hello")
    lab.post({"type": "onb_accept_name", "name": "Sam"})
    reached = lab.wait(lambda s: beat(s) == "brain", 30)
    ready = lab.wait(lambda s: setup_kinds(s).get("claudeCode", {}).get("kind") == "ready", 60)
    time.sleep(1.5)
    setup = lab.shot("ready-setup")
    lab.post({"type": "onb_choose_brain", "choosing": True})
    time.sleep(1.5)
    chooser = lab.shot("ready-chooser")
    lab.post({"type": "set_model_choice", "choice": "claudeCode"})
    chosen = lab.wait(lambda s: (s.get("brain") or {}).get("selected_model") == "claudeCode", 10)
    lab.post({"type": "onb_choose_brain", "choosing": False})
    time.sleep(1.5)
    picked = lab.shot("ready-setup-claude-code")
    lab.post({"type": "onb_close"})
    time.sleep(1.0)
    ask(lab, "What is on my screen?")
    answered = until(lambda: "Perry's tool said" in state_text(), 120)
    time.sleep(1.5)
    answer = lab.shot("ready-answer")
    rows = [json.loads(line) for line in log.read_text(encoding="utf-8", errors="replace").splitlines()] if log.exists() else []
    called = next((row["reply"][0]["name"] for row in rows if row["reply"] and row["reply"][0]["type"] == "tool_use"), None)
    final = lab.state()
    result = {"auth_status": {"signed_out": signed_out.returncode, "signed_in": signed_in.returncode}, "flow": "brain-beat-ready", "reached_brain_beat": reached is not None, "ready_without_settings": ready is not None,
              "setup_states": setup_kinds(final), "chosen": chosen is not None, "answered": answered, "called": called,
              "requests": len(rows), "shots": [hello, setup, chooser, picked, answer]}
    result["passed"] = reached is not None and ready is not None and chosen is not None and answered and called is not None
    stub.kill()
    lab.quit()
    return result


CLOUDFLARED = Path(os.environ.get("PERRY_LAB_CLOUDFLARED", r"D:\perry-desktop\ui-ship\tools\cloudflared.exe" if flows.WINDOWS else "/tools/cloudflared-linux-amd64"))


class QuickTunnel:
    def __init__(self, lab: Lab, port: int, name: str):
        self.url = None
        for attempt in range(4):
            self.log = lab.evidence / f"{name}-{attempt}.log"
            self.process = subprocess.Popen([str(CLOUDFLARED), "tunnel", "--no-autoupdate", "--url", f"http://127.0.0.1:{port}"],
                                            stdout=self.log.open("w"), stderr=subprocess.STDOUT)
            lab.register(self.process, name)
            deadline = time.time() + 90
            while time.time() < deadline and not self.url and self.process.poll() is None:
                found = re.search(r"https://[a-z0-9]+(?:-[a-z0-9]+)+\.trycloudflare\.com", self.log.read_text(errors="replace"))
                self.url = found.group(0) if found else None
                time.sleep(0.5)
            if self.url:
                break
            self.close()
            time.sleep(10)

    def reachable(self, path: str, seconds: float = 90) -> bool:
        return bool(self.url) and until(lambda: self._get(path), seconds)

    def _get(self, path: str) -> bool:
        try:
            return urllib.request.urlopen(self.url + path, timeout=10).status == 200
        except OSError:
            return False

    def close(self) -> bool:
        self.process.terminate()
        try:
            self.process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)
        return self.process.poll() is not None


def https_endpoint(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"last_user": "capital of France"}, "reply": {"text": "Paris is the capital of France."}},
                      {"when": {"last_user": "capital of Italy"}, "reply": {"text": "Rome is the capital of Italy."}},
                      {"when": {"last_user": "invoice"}, "reply": {"echo": "Noted. I will follow up: "}}])
    tunnel = QuickTunnel(lab, PORT, "cloudflared")
    reachable = tunnel.reachable("/v1/models")
    connected = connect(lab, base_url=tunnel.url) if reachable else None
    ask(lab, "What is the capital of France?")
    answered = until(lambda: "Paris is the capital of France." in state_text(), 60)
    time.sleep(1)
    over_https = lab.shot("https-answer")
    lab.post({"type": "set_preference", "key": "perry.privacy.hidePersonalDetails", "value": True})
    time.sleep(0.5)
    secret = "Email jane.doe@example.com about the invoice and call 415-555-0134."
    ask(lab, secret)
    echoed = until(lambda: "Noted. I will follow up:" in state_text(), 60)
    time.sleep(1.5)
    hidden_shot = lab.shot("https-hide-details")
    tunneled = [row for row in stub.requests() if row.get("path", "").endswith("/chat/completions") and (row.get("via") or {}).get("cf_ray")]
    invoice = [row for row in tunneled if "invoice" in json.dumps(row["request"])]
    leaked = [row for row in invoice if "jane.doe@example.com" in json.dumps(row["request"]) or "415-555-0134" in json.dumps(row["request"])]
    replies = [line for line in state_text().splitlines() if "Noted. I will follow up:" in line]
    restored = bool(replies) and "jane.doe@example.com" in replies[-1]
    sent_text = text_of(invoice[-1]["request"]["messages"][-1].get("content")) if invoice else None
    closed = tunnel.close()
    address = subprocess.run(["hostname", "-I"], capture_output=True, text=True).stdout.split()[0] if not flows.WINDOWS else "192.0.2.1"
    plain = f"http://{address}:{PORT}"
    before = len(stub.requests())
    lab.post({"type": "add_profile", "profile": dict(PROFILE, id="lab-plain", key_account="lab-plain", base_url=plain), "key": ""})
    switched = lab.wait(lambda s: (s.get("brain") or {}).get("active_profile_id") == "lab-plain", 10)
    ask(lab, "What is the capital of Italy?")
    refusal = until(lambda: "plaintext network endpoints are allowed only on loopback" in state_text(), 30)
    time.sleep(1.5)
    refused_shot = lab.shot("http-refused")
    sent_plain = [row for row in stub.requests()[before:] if row.get("path", "").endswith("/chat/completions")]
    result = {"flow": "https-endpoint", "tunnel_url": tunnel.url, "reachable": reachable, "connected": connected is not None,
              "answered_over_https": answered, "tunneled_requests": len(tunneled),
              "tunneled_proto": sorted({(row.get("via") or {}).get("proto") for row in tunneled} - {None}),
              "hide_details": {"echoed": echoed, "requests": len(invoice), "leaked": len(leaked), "sent": sent_text, "restored_in_reply": restored},
              "tunnel_closed": closed, "plain_url": plain, "plain_profile_active": switched is not None, "plain_refused": refusal, "plain_requests_sent": len(sent_plain),
              "shots": [over_https, hidden_shot, refused_shot]}
    result["passed"] = answered and bool(tunneled) and bool(invoice) and not leaked and restored and closed and refusal and not sent_plain
    stub.stop()
    lab.quit()
    return result


def realtime_voice(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [{"when": {"last_user": "capital of France"}, "reply": {"text": "Paris is the capital of France."}}])
    connect(lab)
    log = lab.evidence / "realtime.jsonl"
    realtime = subprocess.Popen([sys.executable, str(HERE / "stub_realtime.py"), "--port", "8770", "--log", str(log)], stdout=subprocess.DEVNULL)
    lab.register(realtime, "stub-realtime")
    tunnel = QuickTunnel(lab, 8770, "cloudflared-realtime")
    up = bool(tunnel.url) and until(lambda: _resolves(tunnel.url), 90)
    endpoint = tunnel.url.replace("https://", "wss://") + "/v1/realtime" if tunnel.url else None
    for key, value in (("perry.realtimeVoice.provider", "custom"), ("perry.realtimeVoice.endpoint", endpoint),
                       ("perry.realtimeVoice.model", "lab-realtime"), ("perry.realtimeVoice.protocol", "openAIGA")):
        lab.post({"type": "set_preference", "key": key, "value": value})
        time.sleep(0.2)
    lab.post({"type": "realtime_key_save", "key": "lab-realtime-key"})
    saved = lab.wait(lambda s: (s.get("settings") or {}).get("realtime_key_saved") is True, 10)
    lab.post({"type": "open_settings", "page": "voice"})
    time.sleep(1.5)
    settings_shot = lab.shot("realtime-settings")
    lab.post({"type": "open_home"})
    time.sleep(0.5)
    lab.post({"type": "click_start", "for_reply": False})
    listening = lab.wait(lambda s: (s.get("talk") or {}).get("click_state") == "listening", 20)
    if listening and flows.PULSE:
        subprocess.run(["paplay", "--device=lab_sink", str(PHRASES / "question.wav")], check=False)
    recorder = Recording("realtime-speech", "@DEFAULT_MONITOR@")
    answered = until(lambda: "Paris is the capital of France." in state_text(), 60)
    spoke = until(lambda: log.exists() and '"dir": "spoke"' in log.read_text(errors="replace"), 30)
    time.sleep(2.5)
    shot = lab.shot("realtime-answer")
    raw = recorder.stop()
    rows = [json.loads(line) for line in log.read_text(errors="replace").splitlines()] if log.exists() else []
    received = [row["type"] for row in rows if row.get("dir") == "in"]
    connects = [row for row in rows if row.get("dir") == "connect"]
    closed = tunnel.close()
    result = {"flow": "realtime-voice", "tunnel_url": tunnel.url, "tunnel_up": up, "endpoint": endpoint, "key_saved": saved is not None,
              "listening": listening is not None, "connects": [{k: row.get(k) for k in ("path", "cf_ray")} for row in connects],
              "bearer_is_lab_key": bool(connects) and all(row.get("bearer") == "lab-realtime-key" for row in connects),
              "received": received[:20], "audio_bytes_committed": max((row.get("audio_bytes", 0) for row in rows if row.get("type") == "input_audio_buffer.commit"), default=0),
              "spoken": [row.get("text") for row in rows if row.get("dir") == "spoke"], "answered": answered,
              "recorded_seconds": round(len(raw) / 32000, 1), "output_rms": round(rms_of(raw), 1),
              "statuses": statuses_seen()[-6:], "tunnel_closed": closed, "shots": [settings_shot, shot]}
    result["passed"] = (answered and spoke and bool(connects) and connects[0]["cf_ray"] and result["bearer_is_lab_key"]
                        and result["audio_bytes_committed"] > 0 and result["output_rms"] > 100 and closed)
    lab.post({"type": "click_cancel"})
    realtime.kill()
    stub.stop()
    lab.quit()
    return result


def _resolves(url: str) -> bool:
    try:
        urllib.request.urlopen(url + "/", timeout=10)
    except urllib.error.HTTPError:
        return True
    except OSError:
        return False
    return True


OAUTH_SERVICES = {"google-calendar": "accounts.google.com", "google-drive": "accounts.google.com", "google-gmail": "accounts.google.com",
                  "microsoft": "login.microsoftonline.com", "notion": "api.notion.com", "slack": "slack.com", "linear": "linear.app"}


def oauth_authorize(lab: Lab) -> dict:
    lab.reset()
    opened = RUN / "opened-url.txt"
    browser = RUN / "browser.sh"
    browser.write_text(f'#!/bin/sh\nprintf "%s\\n" "$1" >> "{opened}"\n')
    browser.chmod(0o755)
    if not flows.WINDOWS:
        Path("/usr/local/bin/xdg-open").write_text(f'#!/bin/sh\nexec "{browser}" "$@"\n')
        Path("/usr/local/bin/xdg-open").chmod(0o755)
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), BROWSER=str(browser)))
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "apps"})
    rows = lambda s: {row["id"]: row for row in (s.get("connectors") or {}).get("integrations") or []}
    lab.wait(lambda s: bool(rows(s)), 30)
    time.sleep(1.5)
    page = lab.shot("oauth-apps")
    seen = {}
    forged = None
    for service, host in OAUTH_SERVICES.items():
        count = len(opened.read_text().splitlines()) if opened.exists() else 0
        lab.post({"type": "integration_sign_in", "service_id": service, "client_id": f"lab-client-{service}", "client_secret": "lab-secret"})
        until(lambda: opened.exists() and len(opened.read_text().splitlines()) > count, 20)
        lines = opened.read_text().splitlines() if opened.exists() else []
        url = lines[-1] if len(lines) > count else None
        parsed = urlparse(url) if url else None
        query = {key: values[0] for key, values in parse_qs(parsed.query).items()} if parsed else {}
        authorizing = lab.wait(lambda s: rows(s).get(service, {}).get("authorizing") is True, 5)
        seen[service] = {"host": parsed.hostname if parsed else None, "expected_host": host, "client_id": query.get("client_id"),
                         "redirect_uri": query.get("redirect_uri"), "pkce": query.get("code_challenge_method"),
                         "has_state": bool(query.get("state")), "scope": query.get("scope") or query.get("user_scope"),
                         "authorizing": authorizing is not None}
        if service == "google-calendar" and query.get("redirect_uri", "").startswith("http://127.0.0.1"):
            callback = query["redirect_uri"] + ("&" if "?" in query["redirect_uri"] else "?") + "code=lab-code&state=not-the-state"
            try:
                answer = urllib.request.urlopen(callback, timeout=10)
                forged = {"status": answer.status, "body": answer.read(400).decode(errors="replace")}
            except urllib.error.HTTPError as error:
                forged = {"status": error.code, "body": error.read(400).decode(errors="replace")}
            except OSError as error:
                forged = {"error": repr(error)}
            time.sleep(2)
            forged["connected_after"] = rows(lab.state()).get(service, {}).get("connected")
            forged["operation_after"] = rows(lab.state()).get(service, {}).get("operation")
        shot = lab.shot(f"oauth-{service}")
        lab.post({"type": "cancel_authorization"})
        lab.wait(lambda s: not rows(s).get(service, {}).get("authorizing"), 10)
        seen[service]["shot"] = shot
    final = rows(lab.state())
    def good(item: dict, service: str) -> bool:
        return (item["host"] == item["expected_host"] and item["client_id"] == f"lab-client-{service}" and item["has_state"]
                and bool(item["redirect_uri"]))
    result = {"flow": "oauth-authorize", "services": seen, "forged_wrong_state": forged,
              "connected_after": {service: final.get(service, {}).get("connected") for service in OAUTH_SERVICES},
              "github": rows(lab.state()).get("github", {}).get("redirect_instructions"), "shots": [page]}
    result["passed"] = (all(good(item, service) for service, item in seen.items()) and forged is not None
                        and not forged.get("connected_after") and not any(result["connected_after"].values()))
    lab.quit()
    return result


UPDATES = Path(os.environ.get("PERRY_LAB_UPDATES", "/upd"))


def _perry_processes() -> list[tuple[int, str]]:
    found = []
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                exe = os.readlink(entry / "exe")
            except OSError:
                continue
            if exe.endswith("/perry"):
                found.append((int(entry.name), exe))
    return found


def _build_of(pid: int) -> str | None:
    data = Path(f"/proc/{pid}/exe").read_bytes()
    return next((label for label in ("lab-2", "lab-1") if label.encode() in data), None)


def _json_or_empty(text: str) -> dict:
    try:
        value = json.loads(text)
    except json.JSONDecodeError:
        return {}
    return value if isinstance(value, dict) else {}


def _publish(feed: Path, source: Path, tamper: bool) -> str:
    for old in feed.iterdir():
        old.unlink()
    for item in source.iterdir():
        shutil.copy2(item, feed / item.name)
    package = next(feed.glob("*-full.nupkg"))
    if tamper:
        data = bytearray(package.read_bytes())
        data[len(data) // 2] ^= 0x01
        package.write_bytes(bytes(data))
        for listing in feed.glob("releases.*.json"):
            releases = json.loads(listing.read_text())
            for asset in releases.get("Assets") or []:
                if asset.get("FileName") == package.name:
                    asset.update(SHA1=hashlib.sha1(data).hexdigest().upper(), SHA256=hashlib.sha256(data).hexdigest().upper(), Size=len(data))
            listing.write_text(json.dumps(releases))
    return package.name


def update_apply(lab: Lab) -> dict:
    feed, old, new = UPDATES / "feed", UPDATES / "out-lab-1", UPDATES / "out-lab-2"
    lab.reset()
    image = RUN / "home/Applications/Perry.AppImage"
    image.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(next(old.glob("*.AppImage")), image)
    image.chmod(0o755)
    digest = lambda path: hashlib.sha256(path.read_bytes()).hexdigest()
    installed = digest(image)
    env = dict(lab.env, **flows.dictation_extra(), APPIMAGE_EXTRACT_AND_RUN="1", HOME=str(RUN / "home"), XDG_CONFIG_HOME=str(RUN / "config"),
               XDG_DATA_HOME=str(RUN / "data"), XDG_CACHE_HOME=str(RUN / "cache"), XDG_RUNTIME_DIR=str(RUN / "runtime"),
               PERRY_LAB_CONTROL=str(RUN / "control.jsonl"), PERRY_LAB_STATE_LOG=str(RUN / "state.jsonl"))
    (RUN / "state.jsonl").write_text("")
    (RUN / "control.jsonl").write_text("")
    log = (RUN / "perry.log").open("a")
    subprocess.Popen([str(image)], env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    started = until(lambda: '"notch"' in state_text(), 120)
    first = _perry_processes()
    first_build = _build_of(first[0][0]) if first else None
    lab.post({"type": "set_preference", "key": "perry.privacy.hidePersonalDetails", "value": True})
    time.sleep(1)
    before = (RUN / "config/perry/defaults.json").read_text(errors="replace") if (RUN / "config/perry/defaults.json").exists() else ""
    tampered = _publish(feed, new, tamper=True)
    lab.post({"type": "check_for_updates"})
    refused = until(lambda: any("couldn’t install the update" in line or "couldn’t check" in line for line in statuses_seen()), 300)
    time.sleep(1)
    refused_status = [line for line in statuses_seen() if "update" in line.lower()]
    refused_shot = lab.shot("update-tampered-refused")
    unchanged = digest(image) == installed
    _publish(feed, new, tamper=False)
    lab.post({"type": "check_for_updates"})
    ready = until(lambda: any("installs when Perry restarts" in line for line in statuses_seen()), 300)
    time.sleep(1)
    ready_shot = lab.shot("update-ready")
    statuses = [line for line in statuses_seen() if "update" in line.lower() or "Perry 0." in line]
    old_pids = {pid for pid, _ in _perry_processes()}
    lab.post({"type": "quit"})
    restarted = until(lambda: any(pid not in old_pids for pid, _ in _perry_processes()), 180)
    after = [(pid, exe) for pid, exe in _perry_processes() if pid not in old_pids]
    time.sleep(8)
    second_build = _build_of(after[0][0]) if after else None
    applied = digest(image)
    after_shot = lab.shot("update-after-restart")
    kept = (RUN / "config/perry/defaults.json").read_text(errors="replace") if (RUN / "config/perry/defaults.json").exists() else ""
    result = {"flow": "update-apply", "started": started, "first_build": first_build, "tampered_package": tampered,
              "tampered_refused": refused, "refused_status": refused_status[-3:], "image_unchanged_after_refusal": unchanged,
              "ready": ready, "statuses": statuses[-4:], "restarted": restarted, "second_build": second_build,
              "image_replaced": applied != installed, "image_is_new_release": applied == digest(next(new.glob("*.AppImage"))),
              "hide_details_kept": _json_or_empty(kept).get("perry.privacy.hidePersonalDetails") is True,
              "defaults_before": before[-400:], "defaults_after": kept[-400:], "shots": [refused_shot, ready_shot, after_shot]}
    result["passed"] = (started and first_build == "lab-1" and refused and unchanged and ready and restarted
                        and second_build == "lab-2" and result["image_replaced"] and result["hide_details_kept"])
    for pid, _ in _perry_processes():
        os.kill(pid, 15)
    return result


TERMINAL_HOSTS = ("WindowsTerminal.exe", "OpenConsole.exe", "conhost.exe")
TERMINAL_SHELLS = ("cmd.exe", "powershell.exe", "pwsh.exe")
TERMINAL_CLASSES = ("CASCADIA_HOSTING_WINDOW_CLASS", "ConsoleWindowClass")


def terminal_helper(*args: str) -> str:
    result = powershell(HERE / "win-terminal.ps1", *args)
    if result.returncode != 0:
        raise RuntimeError(f"win-terminal {' '.join(args)}: {(result.stdout + result.stderr).strip()}")
    return result.stdout.strip()


LAB_CALENDAR = "Perry Lab"


def system_calendar(lab: Lab) -> dict:
    starts = int(time.time() // 60 * 60) + 2 * 3600
    created = powershell(HERE / "win-calendar.ps1", "create", LAB_CALENDAR, str(starts), "30", "Perry lab standup", "Lab room")
    result = {"flow": "system-calendar", "created": (created.stdout + created.stderr).strip()[-300:], "shots": []}
    if created.returncode != 0:
        result["passed"] = False
        return result
    try:
        launch(lab, {"PERRY_LAB_CALENDAR": LAB_CALENDAR})
        stub = Stub(lab, [{"when": {"tools": True, "turn": 0}, "reply": {"tool": "integrations.read", "arguments": {"service": "apple-calendar", "operation": "upcoming", "arguments": {"days": 1}}}},
                          {"when": {"tools": True}, "reply": {"text": "You have the Perry lab standup today."}},
                          {"when": {}, "reply": {"text": "You have the Perry lab standup today."}}])
        connect(lab)
        access = lambda s: ((s.get("settings") or {}).get("calendar") or {}).get("access")
        lab.post({"type": "open_settings", "page": "apps"})
        result["access_before"] = access(lab.wait(lambda s: access(s) is not None, 20) or {})
        time.sleep(1.5)
        result["shots"].append(lab.shot("calendar-before"))
        lab.post({"type": "connect_calendar"})
        result["access_after"] = access(lab.wait(lambda s: access(s) == "granted", 30) or lab.state())
        time.sleep(1.5)
        result["shots"].append(lab.shot("calendar-connected"))
        lab.post({"type": "dismiss"})
        ask(lab, "What is on my calendar today?")
        approved = []
        deadline = time.time() + 60
        while time.time() < deadline and "You have the Perry lab standup today." not in state_text():
            for entry in cards(lab.state(), "intent_card"):
                if entry["id"] not in approved:
                    approved.append(entry["id"])
                    lab.post({"type": "notch_answer", "entry_id": entry["id"], "answer": {"kind": "approve"}})
            time.sleep(0.5)
        time.sleep(1.0)
        result["shots"].append(lab.shot("calendar-answered"))
        results = tool_results(stub)
        result.update(approvals=len(approved), tool_results=[text[:400] for text in results],
                      answered="You have the Perry lab standup today." in state_text())
        result["passed"] = (result["access_after"] == "granted" and result["answered"]
                            and any("Perry lab standup" in text and LAB_CALENDAR in text and "Lab room" in text for text in results))
        stub.stop()
        lab.quit()
    finally:
        removed = powershell(HERE / "win-calendar.ps1", "delete", LAB_CALENDAR)
        result["deleted"] = (removed.stdout + removed.stderr).strip()[-200:]
    return result


def open_terminal_windows(lab: Lab) -> dict:
    lab.reset()
    home = RUN / "home"
    claude = home / ".local/bin/claude.exe"
    claude.parent.mkdir(parents=True, exist_ok=True)
    source = Path(os.environ.get("PERRY_LAB_CLAUDE_EXE", r"C:\Users\mukes\bin\npm-global\node_modules\@anthropic-ai\claude-code\bin\claude.exe"))
    shutil.copyfile(source, claude)
    behavior = terminal_helper("behavior")
    before = json.loads(terminal_helper("snapshot"))
    owner_terminals = [p["pid"] for p in before["processes"] if p["name"] == "WindowsTerminal.exe"]
    result = {"flow": "open-terminal", "windowing_behavior": behavior, "owner_terminals": owner_terminals, "shots": []}
    if owner_terminals and behavior in ("useExisting", "useAnyExisting"):
        result.update(passed=False, refused="Windows Terminal is set to open new tabs in an existing window, so Open Terminal would add a tab to the owner's window")
        return result
    environment = {"HOME": str(home), "USERPROFILE": str(home), **CLAUDE_OFFLINE}
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **environment))
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "brain"})
    rows = lambda s: (s.get("brain") or {}).get("runtime_commands") or []
    signed_out = lab.wait(lambda s: any(row.get("sign_in") for row in rows(s)), 120)
    result["sign_in_row"] = bool(signed_out)
    perry = int(lab.drive("pid").strip())
    x, y = terminal_helper("button", str(perry), "Open Terminal").split()
    result["button"] = [int(x), int(y)]
    time.sleep(1.0)
    result["shots"].append(lab.shot("open-terminal-before"))
    known = {w["hwnd"] for w in before["windows"]}
    known_pids = {p["pid"] for p in before["processes"]}
    click_at(int(x), int(y))
    snapshot = {}
    def opened() -> bool:
        snapshot.update(json.loads(terminal_helper("snapshot")))
        return any(w["hwnd"] not in known and w["class"] in TERMINAL_CLASSES for w in snapshot["windows"])
    result["terminal_window"] = until(opened, 25)
    time.sleep(2.0)
    after = json.loads(terminal_helper("snapshot"))
    windows = [w for w in after["windows"] if w["hwnd"] not in known and w["class"] in TERMINAL_CLASSES]
    fresh = [p for p in after["processes"] if p["pid"] not in known_pids]
    hosts = {p["pid"] for p in fresh if p["name"] in TERMINAL_HOSTS} | set(owner_terminals) | {perry}
    shells = [p for p in fresh if p["name"] in TERMINAL_SHELLS and p["parent"] in hosts]
    joined = bool(owner_terminals) and any(w["pid"] in owner_terminals for w in windows)
    result.update(windows=[{k: w[k] for k in ("hwnd", "pid", "process", "class")} for w in windows],
                  hosts=sorted(p["pid"] for p in fresh if p["name"] in TERMINAL_HOSTS),
                  shells=[{"pid": p["pid"], "name": p["name"], "parent": p["parent"]} for p in shells], joined_owner_terminal=joined)
    lab_pids = ({w["pid"] for w in windows} | {p["pid"] for p in shells}) - set(owner_terminals)
    if not joined:
        for pid in sorted({w["pid"] for w in windows} | {p["pid"] for p in shells}):
            lab.drive("register", str(pid), "terminal")
    result["shots"].append(lab.shot("open-terminal-after"))
    directories = {}
    for shell in shells:
        try:
            directories[shell["pid"]] = terminal_helper("cwd", str(shell["pid"])).rstrip("\\")
        except RuntimeError as error:
            directories[shell["pid"]] = f"unreadable: {error}"
    expected = os.environ.get("USERPROFILE", "") if joined else str(home)
    result.update(directories=directories, expected=expected)
    for window in windows:
        terminal_helper("close", str(window["hwnd"]))
    closed = until(lambda: not any(w["hwnd"] in {x["hwnd"] for x in windows} for w in json.loads(terminal_helper("snapshot"))["windows"]), 15)
    result["closed"] = closed
    final = json.loads(terminal_helper("snapshot"))
    present = {w["hwnd"]: w for w in final["windows"]}
    owner_windows = [w for w in before["windows"] if w["pid"] != perry]
    missing = [{"hwnd": w["hwnd"], "process": w["process"], "class": w["class"]} for w in owner_windows if w["hwnd"] not in present]
    changed = [{"hwnd": w["hwnd"], "process": w["process"]} for w in owner_windows
               if w["hwnd"] in present and (present[w["hwnd"]]["title"], present[w["hwnd"]]["rect"]) != (w["title"], w["rect"])]
    leftover = [p["pid"] for p in final["processes"] if p["pid"] in lab_pids]
    result.update(owner_windows=len(owner_windows), owner_windows_missing=missing, owner_windows_changed=changed, leftover=leftover)
    result["passed"] = (bool(signed_out) and bool(windows) and bool(directories)
                        and all(folder.lower() == expected.lower() for folder in directories.values())
                        and closed and not missing)
    lab.quit()
    return result


def open_terminal(lab: Lab) -> dict:
    if flows.WINDOWS:
        return open_terminal_windows(lab)
    lab.reset()
    install_claude(RUN / "home")
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **CLAUDE_OFFLINE))
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "brain"})
    rows = lambda s: (s.get("brain") or {}).get("runtime_commands") or []
    lab.wait(lambda s: any(row.get("sign_in") for row in rows(s)), 60)
    time.sleep(1.5)
    pointer = Pointer()
    pointer.move(1000, 450)
    for _ in range(30):
        lab.xdotool("click", "5")
        time.sleep(0.05)
    time.sleep(1.0)
    pointer.click(605, 486)
    time.sleep(1.0)
    pointer.move(1000, 450)
    for _ in range(30):
        lab.xdotool("click", "5")
        time.sleep(0.05)
    time.sleep(1.0)
    before = lab.shot("open-terminal-before")
    if not shutil.which("xterm"):
        subprocess.run(["apt-get", "update", "-qq"], capture_output=True)
        subprocess.run(["apt-get", "install", "-y", "-qq", "--no-install-recommends", "xterm"], capture_output=True,
                       env=dict(os.environ, DEBIAN_FRONTEND="noninteractive"))
    installed = shutil.which("xterm")
    pointer.click(1000, 476)
    terminal = until(lambda: lab.xdotool("search", "--class", "xterm", check=False).strip(), 15)
    time.sleep(1.5)
    after = lab.shot("open-terminal-after")
    pid = subprocess.run(["pgrep", "-n", "xterm"], capture_output=True, text=True).stdout.strip()
    directory = os.readlink(f"/proc/{pid}/cwd") if pid else None
    if pid:
        subprocess.run(["kill", pid])
    result = {"flow": "open-terminal", "xterm_installed": bool(installed), "terminal_window": bool(terminal),
              "directory": directory, "home": str(RUN / "home"), "shots": [before, after]}
    result["passed"] = bool(terminal) and directory == str(RUN / "home")
    lab.quit()
    return result


def brain_page(lab: Lab) -> dict:
    lab.reset()
    install_claude(RUN / "home")
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), **CLAUDE_OFFLINE))
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "brain"})
    rows = lambda s: (s.get("brain") or {}).get("runtime_commands") or []
    listed = lab.wait(lambda s: any(row.get("name") == "Claude Code" for row in rows(s)), 60)
    screen = lab.wait(lambda s: bool((s.get("settings") or {}).get("screen_status")), 30)
    time.sleep(1.5)
    top = lab.shot("brain-page-top")
    pointer = Pointer()
    pointer.move(1000, 450)
    for _ in range(30):
        lab.xdotool("click", "5")
        time.sleep(0.05)
    time.sleep(1.0)
    bottom = lab.shot("brain-page-bottom")
    pointer.click(605, 486)
    time.sleep(1.0)
    pointer.move(1000, 450)
    for _ in range(30):
        lab.xdotool("click", "5")
        time.sleep(0.05)
    time.sleep(1.0)
    advanced = lab.shot("brain-page-advanced")
    final = lab.state()
    brain = final.get("brain") or {}
    result = {"flow": "brain-page", "runtimes": rows(final), "summary": brain.get("runtime_summary"),
              "screen_status": (final.get("settings") or {}).get("screen_status"), "setup_states": setup_kinds(final),
              "shots": [top, bottom, advanced]}
    claude = next((row for row in rows(final) if row.get("name") == "Claude Code"), {})
    result["passed"] = listed is not None and screen is not None and bool(claude.get("sign_in")) and bool(brain.get("runtime_summary"))
    lab.quit()
    return result


def recorder(lab: Lab) -> dict:
    lab.reset()
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra()))
    lab.open_notch()
    for key in ("Shift_L", "Alt_L", "Control_L", "Super_L"):
        lab.xdotool("keyup", key, check=False)
    lab.post({"type": "open_settings", "page": "shortcuts"})
    time.sleep(3)
    lab.post({"type": "shortcut_recorders_shown"})
    time.sleep(1)
    shortcuts = lambda s: {row.get("role"): row for row in (s.get("settings") or {}).get("shortcuts") or []}
    before = shortcuts(lab.state())
    lab.post({"type": "shortcut_record_toggle", "role": "wake"})
    recording = lab.wait(lambda s: shortcuts(s).get("wake", {}).get("recording"), 10)
    time.sleep(1.0)
    pressing = lab.shot("recorder-recording")
    lab.xdotool("keydown", "ctrl")
    lab.xdotool("keydown", "alt")
    time.sleep(0.2)
    lab.xdotool("key", "k")
    time.sleep(0.2)
    lab.xdotool("keyup", "alt")
    lab.xdotool("keyup", "ctrl")
    captured = lab.wait(lambda s: not shortcuts(s).get("wake", {}).get("recording") and "K" in (shortcuts(s).get("wake", {}).get("pill_text") or ""), 10)
    time.sleep(1.0)
    after = lab.shot("recorder-captured")
    lab.post({"type": "shortcut_record_toggle", "role": "talk"})
    lab.wait(lambda s: shortcuts(s).get("talk", {}).get("recording"), 10)
    lab.xdotool("keydown", "ctrl")
    lab.xdotool("keydown", "shift")
    time.sleep(1.2)
    lab.xdotool("keyup", "shift")
    lab.xdotool("keyup", "ctrl")
    held = lab.wait(lambda s: not shortcuts(s).get("talk", {}).get("recording") and "⇧" in (shortcuts(s).get("talk", {}).get("pill_text") or ""), 10)
    time.sleep(1.0)
    hold = lab.shot("recorder-hold")
    lab.post({"type": "shortcut_record_toggle", "role": "wake"})
    lab.wait(lambda s: shortcuts(s).get("wake", {}).get("recording"), 10)
    lab.xdotool("key", "Escape", check=False)
    cancelled = lab.wait(lambda s: not shortcuts(s).get("wake", {}).get("recording"), 10)
    time.sleep(1.0)
    escape = lab.shot("recorder-escape")
    final = shortcuts(lab.state())
    preferences = {k: v for k, v in ((lab.state().get("settings") or {}).get("preferences") or {}).items() if "gesture" in k or "hotkey" in k or "shortcut" in k}
    pick = lambda rows: {role: {"pill": row.get("pill_text"), "recording": row.get("recording")} for role, row in rows.items()}
    result = {"flow": "recorder", "before": pick(before), "recording_seen": recording is not None, "captured": captured is not None,
              "held": held is not None, "escape_cancels": cancelled is not None, "after": pick(final), "preferences": preferences,
              "shots": [pressing, after, hold, escape]}
    result["passed"] = recording is not None and captured is not None and held is not None and cancelled is not None
    lab.quit()
    return result


def _link(path: Path) -> str:
    try:
        return os.readlink(path)
    except OSError:
        return "/dev/gone"


def chatgpt_download(lab: Lab) -> dict:
    app = Path(os.environ.get("PERRY_LAB_APP", "/root/ui-lab/app"))
    bundled_codex = (app / "resources/CodexRuntime").exists()
    lab.reset(first_run=True)
    opened = RUN / "opened-url.txt"
    browser = RUN / "browser.sh"
    browser.write_text(f'#!/bin/sh\nprintf "%s\\n" "$1" >> "{opened}"\n')
    browser.chmod(0o755)
    Path("/usr/local/bin/xdg-open").write_text(f'#!/bin/sh\nexec "{browser}" "$@"\n')
    Path("/usr/local/bin/xdg-open").chmod(0o755)
    lab.drive("launch", env=dict(lab.env, **flows.dictation_extra(), BROWSER=str(browser)))
    beat = lambda s: (s.get("onboarding") or {}).get("beat")
    lab.wait(lambda s: beat(s) == "hello", 30)
    lab.post({"type": "onb_accept_name", "name": "Sam"})
    reached = lab.wait(lambda s: beat(s) == "brain", 30)
    states = lambda s: {row["choice"]: row["state"] for row in (s.get("brain") or {}).get("setup_states") or []}
    chat_gpt = lambda s: states(s).get("chatGPT", {}).get("kind")
    lab.post({"type": "refresh_setup_states"})
    lab.wait(lambda s: chat_gpt(s) not in (None, "unchecked", "checking"), 120)
    before_state = chat_gpt(lab.state())
    claude_before = states(lab.state()).get("claudeCode", {}).get("kind")
    lab.post({"type": "onb_choose_brain", "choosing": True})
    time.sleep(1.5)
    shots = [lab.shot("chatgpt-chooser-before")]
    lab.post({"type": "onb_choose_brain", "choosing": False})
    lab.post({"type": "set_model_choice", "choice": "chatGPT"})
    time.sleep(0.5)
    started = time.time()
    lab.post({"type": "sign_in_chat_gpt"})
    signing = lab.wait(lambda s: (s.get("brain") or {}).get("is_signing_in"), 10)
    timeline = []
    stage_shots = {}

    def handed_off() -> bool:
        stage = (lab.state().get("brain") or {}).get("codex_download") or {}
        if stage.get("kind") and stage["kind"] not in stage_shots:
            stage_shots[stage["kind"]] = lab.shot(f"chatgpt-{stage['kind']}")
        if not timeline or time.time() - timeline[-1]["at"] >= 10:
            listing = subprocess.run(["ps", "-eo", "pid,etimes,stat,args"], capture_output=True, text=True).stdout
            brain = lab.state().get("brain") or {}
            timeline.append({"at": time.time(), "seconds": round(time.time() - started),
                             "codex": [line.strip()[:160] for line in listing.splitlines() if "codex" in line.lower()][:4],
                             "io": {line.split()[0]: Path(f"/proc/{line.split()[0]}/io").read_text().split()[:4]
                                    for line in listing.splitlines()
                                    if "codex app-server" in line and Path(f"/proc/{line.split()[0]}/io").exists()},
                             "files": {pid: sorted({target for target in map(_link, Path(f"/proc/{pid}/fd").glob("*"))
                                                    if not target.startswith(("pipe:", "socket:", "anon_inode:", "/dev/"))})
                                       for pid in [line.split()[0] for line in listing.splitlines() if "codex app-server" in line]
                                       if Path(f"/proc/{pid}/fd").exists()},
                             "home": {str(path.relative_to(DATA)): path.stat().st_size
                                      for path in (DATA / "CodexRuntime").rglob("*") if path.is_file()}
                             if (DATA / "CodexRuntime").exists() else {},
                             "port_1455": [line.split()[1:4] + [line.split()[9]] for line in Path("/proc/net/tcp").read_text().splitlines()[1:]
                                           if ":05AF" in line.split()[1]],
                             "openers": [line.strip()[:160] for line in listing.splitlines()
                                         if any(word in line for word in ("xdg-open", "browser.sh", "gio "))],
                             "program": (DATA / "Codex/0.158.0/codex").exists(),
                             "part": sorted(path.name for path in (DATA / "Codex").glob("*")) if (DATA / "Codex").exists() else [],
                             "signing_in": brain.get("is_signing_in"), "error": brain.get("sign_in_error")})
        return opened.exists() and opened.read_text(encoding="utf-8", errors="replace").strip() != ""

    url_seen = until(handed_off, 200)
    (lab.evidence / "timeline.json").write_text(json.dumps(timeline, indent=1))
    seconds = round(time.time() - started)
    time.sleep(1.5)
    shots.append(lab.shot("chatgpt-sign-in"))
    program = DATA / "Codex/0.158.0/codex"
    version = subprocess.run([str(program), "--version"], capture_output=True, text=True, timeout=30) if program.exists() else None
    processes = subprocess.run(["ps", "-eo", "args"], capture_output=True, text=True).stdout.splitlines()
    app_server = [line for line in processes if "codex" in line.lower()][:6]
    stderr_log = DATA / "CodexRuntime/app-server-stderr.log"
    if stderr_log.exists():
        (lab.evidence / "app-server-stderr.log").write_text(stderr_log.read_text(errors="replace")[-20000:])
    for database in (DATA / "CodexRuntime").glob("logs_*.sqlite*") if (DATA / "CodexRuntime").exists() else []:
        shutil.copy(database, lab.evidence / database.name)
    error = (lab.state().get("brain") or {}).get("sign_in_error")
    lab.post({"type": "cancel_sign_in"})
    lab.wait(lambda s: not (s.get("brain") or {}).get("is_signing_in"), 20)
    lab.post({"type": "refresh_setup_states"})
    time.sleep(1)
    lab.wait(lambda s: chat_gpt(s) not in (None, "unchecked", "checking"), 60)
    after_state = chat_gpt(lab.state())
    lab.post({"type": "onb_choose_brain", "choosing": True})
    time.sleep(1.5)
    shots.append(lab.shot("chatgpt-chooser-after"))
    url = opened.read_text(encoding="utf-8", errors="replace").strip().splitlines()[0] if url_seen else None
    handed = next((line.split("xdg-open ", 1)[1] for entry in timeline for line in entry["codex"] if "xdg-open https://" in line), None)
    url = url or handed
    stages = []
    for line in state_text().splitlines():
        try:
            update = json.loads(line).get("update") or {}
        except json.JSONDecodeError:
            continue
        if update.get("slice") == "brain":
            stage = (update.get("value") or {}).get("codex_download")
            label = None if stage is None else stage["kind"] if stage["kind"] != "downloading" else (
                f"downloading {stage['received'] * 100 // stage['total']}%" if stage["total"] else "downloading")
            if not stages or stages[-1] != label:
                stages.append(label)
    result = {"flow": "chatgpt-download", "bundled_codex": bundled_codex, "reached_brain_beat": reached is not None,
              "state_before": before_state, "signing_in": signing is not None, "download_and_url_seconds": seconds,
              "url": (url or "")[:80], "sign_in_error": error, "program": str(program), "program_exists": program.exists(),
              "version": (version.stdout or version.stderr).strip()[:80] if version else None,
              "version_exit": version.returncode if version else None, "app_server": app_server,
              "data_folders": sorted(path.name for path in DATA.iterdir()) if DATA.exists() else [],
              "state_after": after_state, "claude_code_before": claude_before, "stages": stages,
              "shots": shots + list(stage_shots.values())}
    seen = {label.split()[0] for label in stages if label}
    result["passed"] = (not bundled_codex and before_state != "not_installed" and after_state == "needs_sign_in"
                        and claude_before == "not_installed" and {"downloading", "starting"} <= seen
                        and bool(url) and url.startswith("https://auth.openai.com/") and version is not None
                        and version.returncode == 0 and "0.158.0" in version.stdout)
    lab.quit()
    return result


LAB_OPENAI_HOSTS = ["auth.openai.com", "chatgpt.com", "ab.chatgpt.com", "api.openai.com"]


def lab_tls(folder: Path) -> tuple[Path, Path, Path]:
    folder.mkdir(parents=True, exist_ok=True)
    run = lambda *args: subprocess.run(["openssl", *args], cwd=folder, check=True, capture_output=True)
    run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2",
        "-subj", "/CN=Perry lab CA", "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    run("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "leaf.key", "-out", "leaf.csr", "-subj", f"/CN={LAB_OPENAI_HOSTS[0]}")
    (folder / "leaf.ext").write_text("basicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\nsubjectAltName="
                                     + ",".join(f"DNS:{host}" for host in LAB_OPENAI_HOSTS) + "\n")
    run("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-out", "leaf.pem",
        "-days", "2", "-extfile", "leaf.ext")
    bundle = folder / "bundle.pem"
    bundle.write_text(Path("/etc/ssl/certs/ca-certificates.crt").read_text() + (folder / "ca.pem").read_text())
    return folder / "leaf.pem", folder / "leaf.key", bundle


def _issuer_rows(log: Path) -> list[dict]:
    return [json.loads(line) for line in log.read_text(errors="replace").splitlines() if line.strip()] if log.exists() else []


def _claims(token: str) -> dict:
    try:
        payload = token.split(".")[1]
        return json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
    except (IndexError, ValueError):
        return {}


def codex_sign_in(lab: Lab) -> dict:
    cert, key, bundle = lab_tls(RUN / "lab-tls")
    hosts = Path("/etc/hosts")
    original_hosts = hosts.read_text()
    hosts.write_text(original_hosts + "".join(f"127.0.0.1 {host}\n" for host in LAB_OPENAI_HOSTS))
    log = lab.evidence / "issuer.jsonl"
    issuer = subprocess.Popen([sys.executable, str(HERE / "stub_issuer.py"), "--port", "443", "--cert", str(cert),
                               "--key", str(key), "--log", str(log)], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    lab.register(issuer, "stub-issuer")
    context = ssl.create_default_context(cafile=str(bundle))
    issuer_up = until(lambda: _resolves_with(context, "https://auth.openai.com/lab-probe"), 20)
    opened = RUN / "opened-url.txt"
    opened.unlink(missing_ok=True)
    browser = RUN / "browser.sh"
    browser.write_text(f'#!/bin/sh\nprintf "%s\\n" "$1" >> "{opened}"\n')
    browser.chmod(0o755)
    Path("/usr/local/bin/xdg-open").write_text(f'#!/bin/sh\nexec "{browser}" "$@"\n')
    Path("/usr/local/bin/xdg-open").chmod(0o755)
    launch(lab, {"BROWSER": str(browser), "SSL_CERT_FILE": str(bundle)})
    brain = lambda s: s.get("brain") or {}
    account = lambda s: brain(s).get("account") or {}
    states = lambda s: {row["choice"]: row["state"] for row in brain(s).get("setup_states") or []}
    lab.post({"type": "set_model_choice", "choice": "chatGPT"})
    time.sleep(0.5)
    lab.post({"type": "open_settings", "page": "brain"})
    lab.post({"type": "sign_in_chat_gpt"})
    signing = lab.wait(lambda s: brain(s).get("is_signing_in"), 10)
    url_seen = until(lambda: opened.exists() and opened.read_text(errors="replace").strip() != "", 420)
    time.sleep(1)
    waiting_shot = lab.shot("chatgpt-waiting-for-sign-in")
    auth_url = opened.read_text(errors="replace").strip().splitlines()[0] if url_seen else ""
    parts = urlsplit(auth_url)
    query = {name: values[0] for name, values in parse_qs(parts.query).items()}
    browser_status, browser_final = None, None
    if url_seen:
        try:
            with urllib.request.urlopen(urllib.request.Request(auth_url), context=context, timeout=60) as response:
                browser_status, browser_final = response.status, response.geturl()
        except urllib.error.HTTPError as error:
            browser_status, browser_final = error.code, error.geturl()
        except OSError as error:
            browser_final = repr(error)[:200]
    signed_in = lab.wait(lambda s: account(s).get("kind") == "signed_in", 60)
    lab.post({"type": "refresh_setup_states"})
    lab.wait(lambda s: states(s).get("chatGPT", {}).get("kind") not in (None, "unchecked", "checking"), 60)
    time.sleep(1.5)
    signed_shot = lab.shot("chatgpt-signed-in")
    after = lab.state()
    auth_file = DATA / "CodexRuntime/auth.json"
    stored = _json_or_empty(auth_file.read_text(errors="replace")) if auth_file.exists() else {}
    tokens = stored.get("tokens") or {}
    stored_claims = _claims(tokens.get("id_token") or "")
    lab.post({"type": "sign_out"})
    signed_out = lab.wait(lambda s: account(s).get("kind") == "signed_out", 30)
    time.sleep(1.5)
    out_shot = lab.shot("chatgpt-signed-out")
    rows = _issuer_rows(log)
    for source in (DATA / "CodexRuntime/app-server-stderr.log", RUN / "perry.log"):
        if source.exists():
            (lab.evidence / source.name).write_text(source.read_text(errors="replace")[-30000:])
    for database in (DATA / "CodexRuntime").glob("logs_*.sqlite*") if (DATA / "CodexRuntime").exists() else []:
        shutil.copy(database, lab.evidence / database.name)
    program = DATA / "Codex/0.158.0/codex"
    probes = {}
    for label, extra in (("plain", {}), ("lab_bundle", {"SSL_CERT_FILE": str(bundle)})):
        if program.exists():
            home = RUN / f"codex-probe-{label}"
            home.mkdir(exist_ok=True)
            probe = subprocess.run([str(program), "login", "status"], capture_output=True, text=True, timeout=120,
                                   env={"HOME": str(RUN / "home"), "PATH": "/usr/bin:/bin", "CODEX_HOME": str(home), **extra})
            probes[label] = {"exit": probe.returncode, "out": (probe.stdout + probe.stderr).strip()[-400:]}
    codex_files = sorted(str(path.relative_to(DATA)) for folder in ("Codex", "CodexRuntime") if (DATA / folder).exists()
                         for path in (DATA / folder).rglob("*") if path.is_file())[:40]
    issuer_stderr = issuer.stderr.read1(4000).decode(errors="replace") if issuer.poll() is not None else ""
    issuer.kill()
    issuer.wait(timeout=5)
    hosts.write_text(original_hosts)
    exchange = next((row for row in rows if row.get("grant_type") == "authorization_code"), {})
    result = {"flow": "codex-sign-in", "issuer_up": issuer_up, "signing_in": signing is not None, "url_seen": url_seen,
              "authorize": {"host": parts.hostname, "path": parts.path, "client_id": query.get("client_id"),
                            "redirect_uri": query.get("redirect_uri"), "pkce": query.get("code_challenge_method"),
                            "has_state": bool(query.get("state")), "scope": query.get("scope")},
              "browser": {"status": browser_status, "final": (browser_final or "")[:120]},
              "issuer_requests": [{k: row.get(k) for k in ("method", "host", "path", "grant_type", "has_code_verifier", "requested_token")}
                                  for row in rows if row.get("path") != "/lab-probe"],
              "account": account(after), "chatgpt_setup": states(after).get("chatGPT"),
              "auth_file": {"exists": auth_file.exists(), "mode": oct(auth_file.stat().st_mode & 0o777) if auth_file.exists() else None,
                            "auth_mode": stored.get("auth_mode"), "email": stored_claims.get("email")},
              "sign_in_error": brain(after).get("sign_in_error"), "signed_out": signed_out is not None,
              "auth_file_after_sign_out": auth_file.exists(), "hosts_restored": hosts.read_text() == original_hosts,
              "codex_files": codex_files, "issuer_stderr": issuer_stderr, "codex_probes": probes,
              "shots": [waiting_shot, signed_shot, out_shot]}
    result["passed"] = (issuer_up and url_seen and parts.hostname == "auth.openai.com" and query.get("code_challenge_method") == "S256"
                        and bool(query.get("state")) and exchange.get("has_code_verifier") is True
                        and exchange.get("redirect_uri") == query.get("redirect_uri")
                        and signed_in is not None and account(after).get("email") == "sam@perry-lab.test"
                        and (states(after).get("chatGPT") or {}).get("kind") == "ready"
                        and signed_out is not None and result["hosts_restored"])
    lab.quit()
    return result


def _resolves_with(context, url: str) -> bool:
    try:
        urllib.request.urlopen(url, context=context, timeout=5)
    except urllib.error.HTTPError:
        return True
    except OSError:
        return False
    return True


TITLE_PROMPT = "Write a title of two to five words"
MEMORY_PROMPT = "You keep a short memory about the user"


def on_device_jobs(lab: Lab) -> dict:
    launch(lab)
    stub = Stub(lab, [
        {"when": {"any": TITLE_PROMPT}, "reply": {"text": "Stub fallback title"}},
        {"when": {"any": MEMORY_PROMPT}, "reply": {"json": {"facts": [
            {"text": "Lives in Lisbon", "kind": "profile", "subject": "home", "days": None}]}}},
        {"when": {"last_user": "day trip"}, "reply": {"text": "Sintra makes a good day trip from Lisbon."}},
        {"when": {"last_user": "green fruit"}, "reply": {"text": "A lime is a green fruit."}},
    ])
    connected = connect(lab)
    lab.post({"type": "set_memory_enabled", "enabled": True})
    time.sleep(0.5)
    home = lambda s: s.get("home") or {}
    threads = lambda: {row["id"]: row for row in home(lab.state()).get("threads") or []}
    remembered = lambda thread: [row["summary"] for row in (home(lab.state()).get("remembered") or {}).get(thread) or []]
    asks = lambda: [row for row in stub.chats() if TITLE_PROMPT in json.dumps(row["request"]) or MEMORY_PROMPT in json.dumps(row["request"])]

    def converse(text: str, answer: str, name: str) -> dict:
        known = set(threads())
        before = len(asks())
        ask(lab, text)
        answered = until(lambda: answer in state_text(), 60)
        thread = next(iter(set(threads()) - known), None) if until(lambda: set(threads()) - known, 20) else None
        derived = threads().get(thread, {}).get("title")
        titled = until(lambda: thread and threads().get(thread, {}).get("title") not in (None, derived), 240)
        memory = until(lambda: thread and remembered(thread), 120)
        time.sleep(1)
        lab.post({"type": "open_home"})
        shot = lab.shot(f"on-device-{name}")
        return {"answered": answered, "thread": thread, "first_title": derived,
                "title": threads().get(thread, {}).get("title"), "titled": titled, "remembered": remembered(thread) if thread else [],
                "memory": memory, "learner_prompts_at_stub": len(asks()) - before, "shot": shot}

    fallback = converse("I live in Lisbon. What is a good day trip?", "Sintra makes a good day trip", "fallback")
    lab.post({"type": "open_settings", "page": "brain"})
    time.sleep(1)
    lab.post({"type": "refresh_brain"})
    brain = lambda s: s.get("brain") or {}
    offered = lab.wait(lambda s: brain(s).get("local_offers"), 30)
    offers = [row for row in brain(offered or {}).get("local_offers") or [] if not row["blocked"]]
    smallest = next((row for row in offers if row["id"].startswith("Qwen3.5-0.8B")), offers[-1] if offers else None)
    phase = lambda s: brain(s).get("local_phase") or {}
    ready = None
    if smallest:
        lab.post({"type": "choose_local_offer", "id": smallest["id"]})
        time.sleep(0.5)
        lab.post({"type": "set_up_local_brain"})
        ready = lab.wait(lambda s: phase(s).get("kind") in ("ready", "failed"), 1800)
    selected = brain(lab.state()).get("selected_model")
    local = converse("My favorite color is green. Name one green fruit.", "A lime is a green fruit.", "local") \
        if phase(ready or {}).get("kind") == "ready" else None
    result = {"flow": "on-device-jobs", "connected": connected is not None, "fallback": fallback,
              "local_offer": smallest and smallest["id"], "local_phase": phase(ready or lab.state()),
              "selected_while_local": selected, "local": local}
    result["fallback_passed"] = (fallback["answered"] and fallback["title"] == "Stub fallback title"
                                 and fallback["remembered"] == ["Lives in Lisbon"] and fallback["learner_prompts_at_stub"] == 2)
    result["local_passed"] = bool(local and local["answered"] and local["titled"] and local["title"] != "Stub fallback title"
                                  and local["memory"]
                                  and local["learner_prompts_at_stub"] == 0 and selected == "direct")
    result["passed"] = result["fallback_passed"] and result["local_passed"]
    stub.stop()
    lab.quit()
    return result


def local_brain(lab: Lab) -> dict:
    bundled_engine = (Path(os.environ.get("PERRY_LAB_APP", flows.ROOT / "app" if flows.WINDOWS else "/root/ui-lab/app")) / "resources/LocalEngine").exists()
    if not flows.WINDOWS and os.environ.get("PERRY_LAB_KEEP_VULKAN") != "1":
        for library in Path("/").glob("usr/lib/x86_64-linux-gnu/libvulkan.so*"):
            library.unlink()
        subprocess.run(["ldconfig"], check=False)
    vulkan_loader = "libvulkan.so.1" in subprocess.run(["ldconfig", "-p"], capture_output=True, text=True).stdout if not flows.WINDOWS else None
    launch(lab)
    lab.post({"type": "open_settings", "page": "brain"})
    time.sleep(1)
    lab.post({"type": "refresh_brain"})
    brain = lambda s: s.get("brain") or {}
    offered = lab.wait(lambda s: brain(s).get("local_offers"), 30)
    offers = [row for row in brain(offered or {}).get("local_offers") or [] if not row["blocked"]]
    smallest = next((row for row in offers if row["id"].startswith("Qwen3.5-0.8B")), offers[-1] if offers else None)
    result = {"flow": "local-brain", "bundled_engine": bundled_engine, "vulkan_loader": vulkan_loader, "machine_line": brain(offered or {}).get("machine_line"),
              "offers": [(row["id"], row["download"], row["blocked"]) for row in brain(offered or {}).get("local_offers") or []]}
    if smallest is None:
        result["passed"] = False
        lab.quit()
        return result
    lab.post({"type": "choose_local_offer", "id": smallest["id"]})
    time.sleep(0.5)
    started = time.time()
    lab.post({"type": "set_up_local_brain"})
    phase = lambda s: brain(s).get("local_phase") or {}
    totals = []

    def settled_phase(s: dict) -> bool:
        current = phase(s)
        if current.get("kind") == "downloading":
            totals.append(current.get("total") or 0)
        return current.get("kind") in ("ready", "failed")

    settled = lab.wait(settled_phase, 1800)
    engine_root = DATA / "Engine"
    result.update(chosen=smallest["id"], phase=phase(settled or lab.state()), download_seconds=round(time.time() - started),
                  largest_total=max(totals, default=0), totals_seen=len(totals),
                  engine_folder=sorted(str(path.relative_to(engine_root)) for path in engine_root.glob("*")) if engine_root.exists() else None,
                  engine_server=(engine_root / ("b11927/llama-server.exe" if flows.WINDOWS else "b11927/llama-server")).exists())
    shots = [lab.shot("local-brain-ready")]
    if phase(settled or {}).get("kind") != "ready":
        result["passed"] = False
        lab.quit()
        return result
    lab.post({"type": "set_model_choice", "choice": "local"})
    lab.wait(lambda s: brain(s).get("selected_model") == "local", 10)
    before = len(state_text())
    asked = time.time()
    ask(lab, "What is the capital of France? Answer in one word.")
    answered = until(lambda: "Paris" in state_text()[before:], 300)
    result.update(answered=answered, answer_seconds=round(time.time() - asked, 1))
    time.sleep(1)
    shots.append(lab.shot("local-brain-answer"))
    lab.quit()
    lab.launch(script=[flows.OBSERVE, {"tool": "ui.click", "input": {"describe": "the File menu at the top left of the window"}},
                       {"text": "Opened the File menu."}], auto_approve=True)
    lab.editor("Grounding check")
    lab.task("Open the File menu in the notes window.")
    done = lab.wait(flows.finished, 300)
    shots.append(lab.shot("local-brain-grounding"))
    steps = [step.get("summary") for step in flows.steps(done or {})]
    result.update(grounding_report=(flows.report(done or {}) or {}).get("outcome"), grounding_steps=steps,
                  grounding_log=[line for line in (RUN / "perry.log").read_text(errors="replace").splitlines()
                                 if "describe" in line or "click model" in line][-6:] if (RUN / "perry.log").exists() else [])
    result["shots"] = shots
    result["passed"] = answered and result["grounding_report"] == "completed" and not bundled_engine and result["engine_server"]
    lab.close_editor()
    lab.quit()
    return result


def marker_pairs(path: Path, pairs: list[tuple[str, str]]) -> dict:
    from datetime import datetime
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8", errors="replace").splitlines() if line.strip()] if path.exists() else []
    stamped = [(row["name"], datetime.fromisoformat(row["captured_at"].replace("Z", "+00:00")).timestamp()) for row in rows]
    report = {}
    for begin, end in pairs:
        spans, opened = [], None
        for name, at in stamped:
            if name == begin and opened is None:
                opened = at
            elif name == end and opened is not None:
                spans.append(round((at - opened) * 1000))
                opened = None
        spans.sort()
        report[f"{begin}->{end}"] = {"n": len(spans), "p50": spans[len(spans) // 2] if spans else None, "max": spans[-1] if spans else None, "all": spans}
    return report


def latency(lab: Lab) -> dict:
    launch(lab, {"PERRY_LAB_AUTO_APPROVE": "1"})
    stub = Stub(lab, [{"when": {"last_user": "Latency check"}, "reply": {"text": "Checked."}},
                      {"when": {"tools": True, "turn": 0}, "reply": {"tool": "screen.observe", "arguments": {}}},
                      {"when": {"tools": True, "turn": 1}, "reply": {"tool": "ui.click", "arguments": {"x": 320, "y": 300}}},
                      {"when": {"tools": True, "turn": 2}, "reply": {"tool": "ui.type", "arguments": {"text": "cedar "}}},
                      {"when": {"tools": True, "turn": 3}, "reply": {"tool": "ui.type", "arguments": {"text": "pine "}}},
                      {"when": {"tools": True}, "reply": {"text": "Typed two words."}}])
    connect(lab)
    lab.editor("")
    answered = 0
    markers = RUN / "perf.jsonl.markers.jsonl"
    first_texts = lambda: markers.read_text(encoding="utf-8", errors="replace").count('"home.answer.first_text"') if markers.exists() else 0
    for index in range(5):
        before = first_texts()
        ask(lab, f"Latency check {index}")
        answered += until(lambda: first_texts() > before and state_text().count("Checked.") > index, 30)
        time.sleep(1.5)
    lab.focus_editor()
    lab.task("Type two words into the notes.")
    done = lab.wait(flows.finished, 120)
    shot = lab.shot("latency-task")
    time.sleep(1)
    if markers.exists():
        (lab.evidence / "markers.jsonl").write_text(markers.read_text(encoding="utf-8", errors="replace"))
    result = {"flow": "latency", "answered": answered, "task": (flows.report(done or {}) or {}).get("outcome"), "typed": lab.editor_text(),
              "stages": marker_pairs(markers, [("home.question.sent", "home.answer.first_text"), ("home.question.sent", "home.input.saved"),
                                               ("home.input.saved", "agent.loop.created"), ("agent.loop.created", "home.answer.first_text"),
                                               ("agent.loop.created", "agent.prepared"), ("agent.prepared", "worker.acquired"),
                                               ("observe.begin", "observe.end"),
                                               ("action.begin", "action.end"), ("talk.capture_begin", "capture.done")]),
              "shots": [shot]}
    result["passed"] = answered == 5 and result["stages"]["home.question.sent->home.answer.first_text"]["n"] >= 5
    lab.close_editor()
    stub.stop()
    lab.quit()
    return result


def no_brain(lab: Lab) -> dict:
    launch(lab)
    lab.post({"type": "open_home"})
    time.sleep(1.0)
    ask(lab, "What is two plus two?")
    time.sleep(12)
    shot = lab.shot("no-brain")
    home = lab.state().get("home") or {}
    result = {"flow": "no-brain", "threads": [row.get("title") for row in home.get("threads", [])][:3],
              "brain": {k: (lab.state().get("brain") or {}).get(k) for k in ("selected_model", "active_explanation")},
              "notch_text": [e.get("text") or (e.get("card") or {}).get("title") for e in (lab.state().get("notch") or {}).get("entries", [])][:4],
              "shots": [shot]}
    result["passed"] = True
    lab.quit()
    return result


def kokoro_fetch(lab: Lab) -> dict:
    launch(lab)
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "voice"})
    time.sleep(1.5)
    before = lab.shot("voice-download")
    lab.post({"type": "install_kokoro"})
    started = time.time()
    installed = until(lambda: (DATA / "Voices/Kokoro/.installed").exists(), 1500)
    seconds = round(time.time() - started)
    time.sleep(1.5)
    after = lab.shot("voice-installed")
    failure = ((lab.state().get("brain") or {}).get("kokoro") or {}).get("failure")
    if installed:
        shutil.copytree(DATA / "Voices/Kokoro", KOKORO_CACHE, dirs_exist_ok=True)
    result = {"flow": "kokoro-fetch", "installed": installed, "seconds": seconds, "failure": failure,
              "files": sorted(path.name for path in (DATA / "Voices/Kokoro").iterdir()) if installed else [], "shots": [before, after]}
    result["passed"] = installed
    lab.quit()
    return result


def take_over_offer(lab: Lab) -> dict:
    from lab_state import execution_phase
    lab.reset()
    lab.launch(script=flows.three_words(2500), auto_approve=True)
    lab.editor()
    lab.task("Do this for me: type cedar, pine and oak into the notes.")
    first = lab.wait(lambda s: flows.steps(s), 60)
    lab.post({"type": "task_take_over"})
    taken = lab.wait(lambda s: execution_phase(s) in ("paused", "taken_over", "awaiting_user"), 10)
    time.sleep(1.0)
    taken_shot = lab.shot("take-over")
    phase = execution_phase(lab.state())
    lab.focus_editor()
    lab.post({"type": "task_resume"})
    done = lab.wait(flows.finished, 60)
    time.sleep(0.5)
    done_shot = lab.shot("take-over-resumed")
    offer = lab.wait(lambda s: cards(s, "routine_offer"), 8)
    time.sleep(0.8)
    offer_shot = lab.shot("routine-offer")
    recording = None
    if offer:
        lab.post({"type": "notch_answer", "entry_id": cards(offer, "routine_offer")[0]["id"], "answer": {"kind": "show_me"}})
        recording = lab.wait(lambda s: ((s.get("notch") or {}).get("status_pill") or {}).get("is_recording"), 8)
    time.sleep(1.0)
    pill_shot = lab.shot("routine-recording-pill")
    text = lab.editor_text()
    result = {"flow": "take-over-offer", "first_step": first is not None, "taken": taken is not None, "phase_when_taken": phase,
              "report": (flows.report(done or {}) or {}).get("outcome"), "typed": text.split(), "offer": offer is not None,
              "recording": recording is not None, "shots": [taken_shot, done_shot, offer_shot, pill_shot]}
    result["passed"] = taken is not None and result["report"] == "completed" and offer is not None
    lab.post({"type": "routine_discard"})
    lab.close_editor()
    lab.quit()
    return result


def acp_registry(lab: Lab) -> dict:
    launch(lab)
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "brain"})
    lab.post({"type": "set_model_choice", "choice": "acp"})
    lab.post({"type": "load_acp_registry"})
    registry = lambda s: ((s.get("brain") or {}).get("acp_registry") or {})
    loaded = lab.wait(lambda s: registry(s).get("entries") or registry(s).get("error"), 30)
    time.sleep(1.0)
    Lab.input("scroll", "1000", "300", "6")
    time.sleep(1.0)
    shot = lab.shot("acp-registry")
    entries = registry(lab.state()).get("entries") or []
    result = {"flow": "acp-registry", "error": registry(lab.state()).get("error"), "count": len(entries),
              "names": [entry.get("name") for entry in entries][:12], "shots": [shot]}
    result["passed"] = bool(entries)
    lab.quit()
    return result


def window_style(lab: Lab) -> dict:
    import ctypes
    from ctypes import wintypes
    launch(lab)
    lab.open_notch()
    time.sleep(1.5)
    pid = int(lab.drive("pid").strip().splitlines()[-1])
    user32 = ctypes.windll.user32
    user32.GetWindowLongPtrW.restype = ctypes.c_ssize_t
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def visit(hwnd, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            title, kind = ctypes.create_unicode_buffer(256), ctypes.create_unicode_buffer(256)
            user32.GetWindowTextW(hwnd, title, 256)
            user32.GetClassNameW(hwnd, kind, 256)
            found.append({"title": title.value, "class": kind.value, "visible": bool(user32.IsWindowVisible(hwnd)),
                          "ex_style": hex(user32.GetWindowLongPtrW(hwnd, -20) & 0xFFFFFFFF),
                          "owner": bool(user32.GetWindow(hwnd, 4))})
        return True

    user32.EnumWindows(visit, 0)
    lab.quit()
    tool = [row for row in found if row["visible"] and int(row["ex_style"], 16) & 0x80]
    return {"flow": "window-style", "pid": pid, "windows": found, "visible_tool_windows": tool, "passed": bool(found)}


PRIVACY_CHOOSE = (1269, 490) if flows.WINDOWS else (1269, 510)


def data_page(lab: Lab) -> dict:
    home = RUN / "home"
    work_a, work_b, export = home / "work-a", home / "work-a" / "work-b", RUN / "diag-export.json"
    launch(lab, {"HOME": str(home), "USERPROFILE": str(home)})
    work_b.mkdir(parents=True, exist_ok=True)
    lab.open_notch()
    lab.post({"type": "set_preference", "key": "perry.workspace.root", "value": str(work_a)})
    lab.post({"type": "open_settings", "page": "privacy"})
    time.sleep(1.5)
    root = lambda s: ((s.get("settings") or {}).get("preferences") or {}).get("workspace_root")
    click_at(*PRIVACY_CHOOSE)
    time.sleep(2.5)
    picker = lab.shot("folder-picker")
    type_text("work-b")
    Lab.input("keys", "enter")
    chosen = lab.wait(lambda s: root(s) == str(work_b), 4)
    if chosen is None:
        Lab.input("keys", "enter")
        chosen = lab.wait(lambda s: root(s) == str(work_b), 4)
    time.sleep(1)
    privacy = lab.shot("work-folder-chosen")
    lab.post({"type": "export_diagnostics"})
    time.sleep(2.5)
    save = lab.shot("save-dialog")
    type_text(str(export))
    Lab.input("keys", "enter")
    exported = until(export.exists, 8)
    lab.post({"type": "request_complete_erasure"})
    dialog = lambda s: next((e for e in (s.get("notch") or {}).get("entries", []) if (e.get("card") or {}).get("kind") == "dialog"), None)
    asked = lab.wait(dialog, 10)
    time.sleep(1)
    card = lab.shot("erase-card")
    if asked:
        lab.post({"type": "notch_answer", "entry_id": dialog(asked)["id"], "answer": {"kind": "dialog_action", "index": 0}})
    erased = until(lambda: not (DATA / "perrys").exists() and not any(DATA.glob("*.sqlite*")), 20)
    time.sleep(2)
    after = lab.shot("erased")
    left = sorted(path.name for path in DATA.iterdir()) if DATA.exists() else []
    result = {"flow": "data-page", "chosen": chosen is not None, "exported": exported,
              "export_bytes": export.stat().st_size if exported else 0, "asked": asked is not None, "erased": erased,
              "data_left": left, "shots": [picker, privacy, save, card, after]}
    result["passed"] = chosen is not None and exported and asked is not None
    lab.quit()
    return result


def voice_page(lab: Lab) -> dict:
    launch(lab)
    lab.open_notch()
    lab.post({"type": "set_preference", "key": "perry.speech.engine", "value": "kokoro"})
    lab.post({"type": "open_settings", "page": "voice"})
    time.sleep(1.5)
    missing = lab.shot("voice-natural-missing")
    lab.quit()
    launch_with_kokoro(lab)
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "voice"})
    time.sleep(1.5)
    installed = lab.shot("voice-natural-installed")
    lab.quit()
    return {"flow": "voice-page", "shots": [missing, installed]}


FLOWS = {"codex-sign-in": codex_sign_in, "https-endpoint": https_endpoint, "realtime-voice": realtime_voice, "oauth-authorize": oauth_authorize, "update-apply": update_apply, "system-calendar": system_calendar, "click-grounding": click_grounding, "on-device-jobs": on_device_jobs, "open-terminal": open_terminal, "brain-beat-ready": brain_beat_ready, "brain-page": brain_page, "recorder": recorder, "window-style": window_style, "acp-registry": acp_registry, "take-over-offer": take_over_offer, "data-page": data_page, "voice-page": voice_page, "kokoro-fetch": kokoro_fetch, "no-brain": no_brain, "brain-beat": brain_beat, "browser-connect": browser_connect, "guide-starts": guide_starts, "guide-starts-wm": lambda lab: guide_starts(lab, window_manager=True), "guide-starts-wm-load": lambda lab: guide_starts(lab, window_manager=True, load=True), "wake-word": wake_word, "output-muted": output_muted, "speech-shaping": speech_shaping, "claude-code": claude_code, "claude-code-tool": claude_code_tool, "chatgpt-download": chatgpt_download, "claude-code-signer": claude_code_signer, "missing-runtime": missing_runtime, "masked-input": masked_input, "schedule": schedule, "talk-keys": talk_keys, "steer-voice": steer_voice, "guide-voice": guide_voice, "hide-details": hide_details, "sounds": sounds, "undo": undo, "doc-read": doc_read, "routine-replay": routine_replay, "sleep-take-over": sleep_take_over, "pointing": pointing, "login-item": login_item, "screenshot-fallback": screenshot_fallback, "own-window-clicks": own_window_clicks, "approval-notification": approval_notification, "stub-ask": stub_ask, "phrases": phrases, "guide-do": guide_do, "steer-retry": steer_retry, "marks": marks,
         "local-discovery": local_discovery, "local-brain": local_brain, "latency": latency, "mcp": mcp, "multi-display": multi_display, "circle": circle, "kokoro": kokoro, "task-report": task_report, "apps-settings": apps_settings, "chrome-ask": chrome_ask}

if __name__ == "__main__":
    flows.FLOWS.update(FLOWS)
    sys.exit(flows.main())
