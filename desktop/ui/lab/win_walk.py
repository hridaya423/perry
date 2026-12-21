"""Windows parity rows that need real keys, the pointer, the tray or a second launch, driven inside the
drill guard on the logged-in desktop (win-session.sh). Usage: python win_walk.py [flow ...]"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time

import flows
from lablib import HERE, ROOT, RUN, Lab, guarded, powershell

REPLY = "I can read your screen, type and click for you."
SETTINGS_PAGES = ["general", "you", "voice", "dictation", "shortcuts", "brain", "apps", "privacy"]
GLYPH_KEYS = {"⌃": "lctrl", "⌥": "lalt", "⇧": "lshift", "⌘": "lwin"}


def foreground() -> dict:
    line = powershell(HERE / "win-foreground.ps1").stdout.strip()
    match = re.search(r"pid=(\d+) title=(.*)", line)
    return {"pid": int(match.group(1)), "title": match.group(2)} if match else {"pid": 0, "title": line}


def notch(state: dict) -> dict:
    return state.get("notch") or {}


def is_open(state: dict) -> bool:
    return bool(notch(state).get("open"))


def text(state: dict) -> str:
    return json.dumps(state, ensure_ascii=False)


def double_tap_ctrl(lab: Lab) -> None:
    lab.input("doubletap", "lctrl")


def backdrop_focus(lab: Lab) -> None:
    lab.input("click", "1700", "900")
    time.sleep(0.4)


def keys_open(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(reply=REPLY)
    backdrop_focus(lab)
    pressed = time.time()
    double_tap_ctrl(lab)
    opened = lab.wait(is_open, 8)
    opened_after = round(time.time() - pressed, 2)
    time.sleep(0.8)
    focus_at_open = foreground()
    open_shot = lab.shot("keys-open")
    lab.input("type", "What can you do?")
    time.sleep(0.6)
    draft = (lab.state().get("home") or {}).get("new_conversation_draft")
    typed_shot = lab.shot("keys-typed")
    lab.input("keys", "enter")
    answered = lab.wait(lambda s: any(row.get("title") == "What can you do?" for row in (s.get("home") or {}).get("threads", []))
                        and not (s.get("home") or {}).get("working_threads"), 30)
    time.sleep(1.2)
    answer_shot = lab.shot("keys-answered")
    lab.input("keys", "esc")
    closed = lab.wait(lambda s: not is_open(s), 6)
    time.sleep(0.6)
    focus_after = foreground()
    closed_shot = lab.shot("keys-closed")
    result = {"flow": "keys-open", "opened": opened is not None, "opened_after_s": opened_after, "focus_at_open": focus_at_open,
              "perry_pid": perry, "draft": draft, "answered": answered is not None, "closed_by_escape": closed is not None,
              "focus_after_close": focus_after, "shots": [open_shot, typed_shot, answer_shot, closed_shot]}
    result["passed"] = (opened is not None and focus_at_open["pid"] == perry and draft == "What can you do?"
                        and answered is not None and closed is not None and focus_after["pid"] != perry)
    lab.quit()
    return result


def keys_for(label: str) -> list[str] | None:
    label = label.removeprefix("Press ").strip()
    keys = [GLYPH_KEYS[glyph] for glyph in label if glyph in GLYPH_KEYS]
    rest = "".join(glyph for glyph in label if glyph not in GLYPH_KEYS).strip()
    if len(rest) != 1 or not keys:
        return None
    return keys + [rest.lower()]


def wake_hotkey(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(reply=REPLY)
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "shortcuts"})
    lab.wait(lambda s: is_open(s) and (s.get("settings") or {}).get("shortcuts"), 15)
    time.sleep(2)
    rows = (lab.state().get("settings") or {}).get("shortcuts") or []
    wake = next((row for row in rows if row.get("role") == "wake"), {})
    taken_shot = lab.shot("wake-taken")
    choice = next((preset for preset in wake.get("presets", []) if preset["label"].endswith("⌥⌘O")), None)
    result = {"flow": "wake-hotkey", "wake_row": {k: wake.get(k) for k in ("pill_text", "notice", "conflict")},
              "presets": [preset["label"] for preset in wake.get("presets", [])], "choice": (choice or {}).get("label")}
    if choice:
        lab.post({"type": "shortcut_choose_preset", "role": "wake", "gesture": choice["gesture"]})
        lab.wait(lambda s: any(row.get("role") == "wake" and choice["label"].endswith(row.get("pill_text") or "-") for row in (s.get("settings") or {}).get("shortcuts") or []), 8)
        time.sleep(1.5)
        result["chosen_shot"] = lab.shot("wake-chosen")
        lab.input("keys", "esc")
        lab.wait(lambda s: not is_open(s), 6)
        time.sleep(1)
        backdrop_focus(lab)
        pressed = time.time()
        lab.input("keys", *keys_for(choice["label"]))
        opened = lab.wait(is_open, 6)
        result["opened_by_hotkey"] = opened is not None
        result["opened_after_s"] = round(time.time() - pressed, 2)
        time.sleep(0.8)
        result["focus_at_open"] = foreground()
        result["hotkey_shot"] = lab.shot("wake-opened")
        lab.input("keys", "esc")
        time.sleep(0.6)
    result["shots"] = [taken_shot] + [result[k] for k in ("chosen_shot", "hotkey_shot") if k in result]
    result["passed"] = bool(wake.get("notice")) and result.get("opened_by_hotkey") is True and result.get("focus_at_open", {}).get("pid") == perry
    lab.quit()
    return result


def hover(lab: Lab) -> dict:
    lab.reset()
    lab.launch(reply=REPLY)
    backdrop_focus(lab)
    lab.input("move", "960", "400")
    time.sleep(0.5)
    lab.input("move", "960", "8")
    peeked = lab.wait(lambda s: is_open(s) and notch(s).get("peeking"), 5)
    time.sleep(1.0)
    peek_shot = lab.shot("hover-peek")
    lab.input("move", "960", "600")
    left = lab.wait(lambda s: not is_open(s), 5)
    time.sleep(0.8)
    left_shot = lab.shot("hover-left")
    result = {"flow": "hover", "peeked": peeked is not None, "closed_on_leave": left is not None,
              "peek_rows": [row.get("title") for row in notch(peeked or {}).get("peek_rows", [])], "shots": [peek_shot, left_shot]}
    result["passed"] = peeked is not None and left is not None
    lab.quit()
    return result


def second_launch(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(reply=REPLY)
    backdrop_focus(lab)
    before = foreground()
    lab.open_notch()
    opened = lab.wait(is_open, 8)
    time.sleep(1.0)
    after = foreground()
    lab.input("type", "abc")
    time.sleep(0.6)
    draft = (lab.state().get("home") or {}).get("new_conversation_draft")
    shot = lab.shot("second-launch")
    processes = powershell(HERE / "perry-drive.ps1", "pid").stdout.split()
    result = {"flow": "second-launch", "opened": opened is not None, "foreground_before": before, "foreground_after": after,
              "perry_pid": perry, "draft": draft, "perry_processes": processes, "shots": [shot]}
    result["passed"] = opened is not None and after["pid"] == perry and draft == "abc"
    lab.quit()
    return result


def tray(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(reply=REPLY)
    backdrop_focus(lab)
    lab.input("move", "1700", "1000")
    lab.input("tray", str(perry), "right")
    time.sleep(1.2)
    menu_shot = lab.shot("tray-menu")
    lab.input("click", "1765", "955")
    settings = lab.wait(lambda s: is_open(s) and "settings" in json.dumps(notch(s).get("layout_mode")) or
                        (is_open(s) and (s.get("home") or {}).get("sidebar_selection") == {"kind": "settings"}), 8)
    time.sleep(1.5)
    settings_shot = lab.shot("tray-settings")
    state = lab.state()
    result = {"flow": "tray", "settings_opened": settings is not None,
              "layout": notch(state).get("layout_mode"), "selection": (state.get("home") or {}).get("sidebar_selection"),
              "shots": [menu_shot, settings_shot]}
    result["passed"] = is_open(state) and perry > 0
    lab.quit()
    return result


def settings_pages(lab: Lab) -> dict:
    lab.reset()
    args = os.environ.get("PERRY_IDLE_WEBVIEW_ARGS")
    lab.launch(reply=REPLY, extra={"WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": args} if args else None)
    lab.open_notch()
    shots = []
    for page in SETTINGS_PAGES:
        lab.post({"type": "open_settings", "page": page})
        lab.wait(is_open, 10)
        time.sleep(2.0)
        shots.append(lab.shot(f"settings-{page}"))
    result = {"flow": "settings-pages", "shots": shots, "passed": True}
    lab.quit()
    return result


def talk(lab: Lab, hold: bool) -> dict:
    name = "hold-talk" if hold else "tap-talk"
    lab.reset()
    lab.launch(reply=REPLY, extra=flows.dictation_extra())
    lab.editor("Talk test\n")
    if hold:
        lab.input("down", "lctrl", "lalt")
    else:
        lab.input("tap", "lctrl", "lalt")
    listening = lab.wait(lambda s: flows.listening(s) or (s.get("talk") or {}).get("click_state") == "listening", 10)
    time.sleep(0.3 if not hold else 2.5)
    listening_shot = lab.shot(f"{name}-listening")
    overlay = {k: v for k, v in (lab.state().get("overlay") or {}).items() if k in ("voice_state", "buddy_state", "audio_power_level")}
    time.sleep(6)
    if hold:
        lab.input("up", "lalt", "lctrl")
    heard = lab.wait(lambda s: "printing" in text(s).lower() or REPLY in text(s), 30)
    time.sleep(1.5)
    after_shot = lab.shot(f"{name}-after")
    previews = flows.previews(lab)
    result = {"flow": name, "listening": listening is not None, "overlay_while_listening": overlay, "previews": previews[-3:],
              "heard_clip": heard is not None, "shots": [listening_shot, after_shot]}
    result["passed"] = listening is not None and heard is not None
    lab.post({"type": "click_cancel"})
    lab.close_editor()
    lab.quit()
    return result


def hold_talk(lab: Lab) -> dict:
    return talk(lab, True)


def tap_talk(lab: Lab) -> dict:
    return talk(lab, False)


def dictate_keys(lab: Lab) -> dict:
    lab.reset()
    lab.launch(extra=flows.dictation_extra())
    lab.editor("")
    time.sleep(1)
    lab.input("down", "lalt", "lwin", "space")
    listening = lab.wait(flows.listening, 10)
    time.sleep(9)
    shot = lab.shot("dictate-keys-listening")
    lab.input("up", "space", "lwin", "lalt")
    typed = ""
    for _ in range(16):
        time.sleep(0.5)
        typed = lab.editor_text()
        if len(typed.split()) >= 3:
            break
    time.sleep(1.5)
    typed = lab.editor_text()
    before = lab.shot("dictate-keys-before-typing")
    lab.input("typevk", "zq")
    time.sleep(0.8)
    followed = lab.editor_text()
    after = lab.shot("dictate-keys-inserted")
    result = {"flow": "dictate-keys", "listening": listening is not None, "inserted": typed.strip(), "after_typing": followed.strip(),
              "caret_at_end": followed.rstrip().endswith("zq") and followed.startswith(typed.rstrip()),
              "previews": flows.previews(lab)[-2:], "start_menu_foreground": foreground(), "shots": [shot, before, after]}
    result["passed"] = listening is not None and len(typed.split()) >= 3 and result["caret_at_end"]
    lab.close_editor()
    lab.quit()
    return result


def tick() -> int:
    import ctypes
    return ctypes.windll.kernel32.GetTickCount()


def circle(lab: Lab, center: tuple[int, int] = (700, 420)) -> dict:
    lab.reset()
    lab.launch(reply="That is the editor.")
    lab.editor("Circle test\n")
    ticks = {"before_wake": tick()}
    lab.post({"type": "wake"})
    time.sleep(1.5)
    ticks["down"] = tick()
    lab.input("down", "lalt", "lwin")
    ticks["circle"] = tick()
    lab.input("circle", str(center[0]), str(center[1]), "120", "70")
    ticks["circle_done"] = tick()
    drawn = lab.state().get("overlay") or {}
    lab.input("up", "lwin", "lalt")
    caught = lab.wait(lambda s: bool((s.get("overlay") or {}).get("circle_snapped_rect")), 8)
    time.sleep(1.2)
    shot = lab.shot("circle-caught")
    overlay = {k: v for k, v in (lab.state().get("overlay") or {}).items() if k.startswith("circle")}
    result = {"flow": "circle", "caught": caught is not None, "overlay": overlay, "points_at_release": len(drawn.get("circle_live_points") or []), "foreground_after": foreground(), "ticks": ticks, "shots": [shot]}
    result["passed"] = caught is not None
    lab.post({"type": "dismiss"})
    lab.close_editor()
    lab.quit()
    return result


def hook_probe(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(reply="ok")
    lab.editor("Probe\n")
    levels = lambda: powershell(HERE / "win-integrity.ps1", str(perry)).stdout.strip().splitlines()
    counts = ROOT / "evidence" / "walk-hook-probe" / "other-hook.txt"
    counts.parent.mkdir(parents=True, exist_ok=True)
    counter = subprocess.Popen(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "win-hookcount.ps1"), str(counts), "40"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    lab.register(counter, "hookcount")
    time.sleep(2)
    marks = {"start": tick()}
    seen = {"at_notes": levels()}
    lab.input("keys", "lctrl")
    marks["ctrl_notes"] = tick()
    time.sleep(2.5)
    lab.post({"type": "wake"})
    time.sleep(3)
    seen["at_perry"] = levels()
    marks["ctrl_perry"] = tick()
    lab.input("keys", "lctrl")
    time.sleep(2.5)
    front = foreground()
    lab.post({"type": "dismiss"})
    time.sleep(2)
    lab.focus_editor()
    time.sleep(1)
    seen["front_again"] = foreground()
    marks["ctrl_notes_again"] = tick()
    lab.input("keys", "lctrl")
    time.sleep(2.5)
    counter.wait(timeout=60)
    other = [int(line) & 0xFFFFFFFF for line in counts.read_text().split()] if counts.exists() else []
    result = {"flow": "hook-probe", "other_hook_calls": other, "ticks": marks, "front_at_perry_press": front, "levels": seen, "passed": True}
    lab.post({"type": "dismiss"})
    lab.close_editor()
    lab.quit()
    return result


def hook_baseline(lab: Lab) -> dict:
    lab.reset()
    lab.editor("Baseline\n")
    counts = ROOT / "evidence" / "walk-hook-baseline" / "other-hook.txt"
    counts.parent.mkdir(parents=True, exist_ok=True)
    counter = subprocess.Popen(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "win-hookcount.ps1"), str(counts), "40"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    lab.register(counter, "hookcount")
    time.sleep(3)
    pressed = []
    for keys in (["lctrl"], ["lctrl"], ["lalt", "lwin"], ["lctrl", "lalt"], ["a"]):
        lab.focus_editor()
        pressed.append((tick(), keys))
        lab.input("keys", *keys)
        time.sleep(3)
    counter.wait(timeout=60)
    other = [int(line) & 0xFFFFFFFF for line in counts.read_text().split()] if counts.exists() else []
    lab.close_editor()
    return {"flow": "hook-baseline", "pressed": pressed, "hook_calls": other, "expected_calls": 2 * sum(len(k) for _, k in pressed),
            "passed": len(other) >= 2 * sum(len(k) for _, k in pressed)}


def routine_record(lab: Lab) -> dict:
    lab.reset()
    lab.launch(reply="Lab routine")
    lab.editor("Routine test\n")
    lab.post({"type": "routine_toggle_recording"})
    time.sleep(2.0)
    pill_shot = lab.shot("routine-recording")
    lab.focus_editor()
    time.sleep(0.5)
    lab.input("typevk", "abc")
    time.sleep(0.8)
    lab.input("click", "432", "244")
    time.sleep(0.8)
    lab.input("keys", "esc")
    time.sleep(0.8)
    lab.post({"type": "routine_stop_recording"})
    review = lab.wait(lambda s: (s.get("routine_review") or {}).get("steps"), 30)
    steps = [row.get("summary") for row in ((review or {}).get("routine_review") or {}).get("steps") or []]
    time.sleep(1.2)
    review_shot = lab.shot("routine-review")
    lab.post({"type": "routine_edit", "name": "Lab routine", "parameterized": [], "values": []})
    time.sleep(0.5)
    lab.post({"type": "routine_save"})
    time.sleep(2)
    lab.post({"type": "open_home"})
    saved = lab.wait(lambda s: (s.get("home") or {}).get("routines"), 15)
    time.sleep(1.5)
    home_shot = lab.shot("routine-saved")
    routines = [row.get("name") for row in ((saved or {}).get("home") or {}).get("routines") or []]
    result = {"flow": "routine-record", "steps": steps, "routines": routines, "shots": [pill_shot, review_shot, home_shot]}
    result["passed"] = len(steps) >= 2 and bool(routines)
    lab.close_editor()
    lab.quit()
    return result


def state_writes(seconds: float) -> dict:
    start = RUN.joinpath("state.jsonl").stat().st_size
    time.sleep(seconds)
    with RUN.joinpath("state.jsonl").open("rb") as log:
        log.seek(start)
        rows = log.read().decode("utf-8", "replace").splitlines()
    slices: dict[str, int] = {}
    for row in rows:
        try:
            name = json.loads(row).get("slice", "?")
        except json.JSONDecodeError:
            name = "?"
        slices[name] = slices.get(name, 0) + 1
    return {"writes": len(rows), "slices": slices}


def feel(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(reply=REPLY)
    backdrop_focus(lab)
    time.sleep(5)
    result: dict = {"flow": "feel", "perry_pid": perry}
    result["idle_writes_30s"] = state_writes(30)
    probe = subprocess.run([sys.executable, str(HERE / "idle-probe.py"), "--pid", str(perry), "--seconds", "30", "--json"], capture_output=True, text=True)
    result["idle_probe_30s"] = json.loads(probe.stdout or "{}") if probe.stdout.strip().startswith("{") else probe.stdout[-400:]
    backdrop_focus(lab)
    out = lab.evidence / "latency.json"
    result["latency"] = powershell(HERE / "win-latency.ps1", str(out)).stdout.strip()
    result["opened"] = lab.wait(is_open, 3) is not None
    time.sleep(0.8)
    result["open_shot"] = lab.shot("feel-open")
    lab.input("keys", "esc")
    result["esc_closes_home"] = lab.wait(lambda s: not is_open(s), 4) is not None
    time.sleep(1)
    backdrop_focus(lab)
    lab.input("move", "1700", "1000")
    lab.input("tray", str(perry))
    time.sleep(1.2)
    lab.input("click", "1765", "955")
    result["tray_settings_open"] = lab.wait(is_open, 6) is not None
    time.sleep(1.2)
    result["tray_settings_focus"] = foreground()
    result["tray_settings_shot"] = lab.shot("feel-tray-settings")
    lab.input("keys", "esc")
    result["esc_closes_tray_settings"] = lab.wait(lambda s: not is_open(s), 3) is not None
    if not result["esc_closes_tray_settings"]:
        lab.input("click", "1000", "300")
        time.sleep(0.6)
        result["focus_after_click_in_settings"] = foreground()
        lab.input("keys", "esc")
        result["esc_after_click_closes_settings"] = lab.wait(lambda s: not is_open(s), 3) is not None
    result["passed"] = result["opened"] and result["esc_closes_home"] and result["esc_closes_tray_settings"]
    lab.quit()
    return result


def idle(lab: Lab) -> dict:
    lab.reset()
    args = os.environ.get("PERRY_IDLE_WEBVIEW_ARGS")
    perry = lab.launch(reply=REPLY, extra={"WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": args} if args else None)
    backdrop_focus(lab)
    time.sleep(10)
    writes_before = RUN.joinpath("state.jsonl").stat().st_size
    probe = subprocess.run([sys.executable, str(HERE / "idle-probe.py"), "--pid", str(perry), "--seconds", "60", "--json"], capture_output=True, text=True)
    result = {"flow": "idle", "webview_args": args, "probe": json.loads(probe.stdout) if probe.stdout.strip().startswith("{") else probe.stdout[-400:] + probe.stderr[-400:],
              "state_bytes_written": RUN.joinpath("state.jsonl").stat().st_size - writes_before}
    result["passed"] = isinstance(result["probe"], dict) and result["probe"].get("passed", False)
    lab.quit()
    return result


def in_app_keys(lab: Lab) -> dict:
    lab.reset()
    lab.launch(reply=REPLY)
    backdrop_focus(lab)
    double_tap_ctrl(lab)
    opened = lab.wait(is_open, 8)
    time.sleep(1.0)
    shots = []
    for key, name in (("2", "routines"), ("3", "files"), ("4", "suggestions"), ("5", "history"), ("1", "tasks"), ("n", "new"), ("f", "search")):
        lab.input("keys", "lctrl", key)
        time.sleep(1.0)
        shots.append(lab.shot(f"in-app-{name}"))
    lab.input("keys", "lctrl", ",")
    settings = lab.wait(lambda s: "General" in json.dumps((s.get("settings") or {}), ensure_ascii=False) and is_open(s), 6)
    time.sleep(1.0)
    shots.append(lab.shot("in-app-settings"))
    result = {"flow": "in-app-keys", "opened": opened is not None, "settings_opened": settings is not None, "shots": shots}
    result["passed"] = opened is not None and settings is not None
    lab.quit()
    return result


def recording_pill(lab: Lab) -> dict:
    lab.reset()
    lab.launch(reply=REPLY)
    lab.editor("Pill test\n")
    lab.post({"type": "routine_toggle_recording"})
    time.sleep(2.0)
    lab.focus_editor()
    lab.input("click", "720", "450")
    closed = lab.wait(lambda s: not is_open(s), 6)
    recording = lab.wait(lambda s: (notch(s).get("status_pill") or {}).get("is_recording"), 6)
    time.sleep(1.5)
    pill = lab.shot("recording-pill")
    full = lab.shot("recording-pill-screen")
    lab.input("click", "960", "60")
    reopened = lab.wait(is_open, 6)
    time.sleep(1.0)
    card = lab.shot("recording-pill-clicked")
    lab.post({"type": "routine_stop_recording"})
    result = {"flow": "recording-pill", "recording": recording is not None, "closed": closed is not None,
              "pill": notch(lab.state()).get("status_pill"), "reopened_by_click": reopened is not None, "shots": [pill, full, card]}
    result["passed"] = recording is not None and closed is not None and reopened is not None
    lab.close_editor()
    lab.quit()
    return result


def target_chip(lab: Lab) -> dict:
    lab.reset()
    lab.launch(reply=REPLY)
    lab.editor("Target test\n")
    lab.focus_editor()
    double_tap_ctrl(lab)
    opened = lab.wait(is_open, 8)
    time.sleep(1.2)
    home = lab.state().get("home") or {}
    shot = lab.shot("target-chip")
    result = {"flow": "target-chip", "opened": opened is not None, "target": home.get("new_conversation_target"),
              "choices": home.get("target_choices"), "shots": [shot]}
    result["passed"] = opened is not None and "Lab Notes" in json.dumps(home.get("new_conversation_target"))
    lab.close_editor()
    lab.quit()
    return result


def fullscreen(lab: Lab) -> dict:
    lab.reset()
    lab.launch(reply=REPLY)
    cover = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(HERE / "win-bare.ps1"), "Lab fullscreen", "-Full"])
    lab.register(cover, "fullscreen")
    time.sleep(3)
    lab.input("click", "960", "700")
    time.sleep(0.5)
    resting = lab.shot("fullscreen-resting")
    double_tap_ctrl(lab)
    opened = lab.wait(is_open, 8)
    time.sleep(1.0)
    open_shot = lab.shot("fullscreen-open")
    lab.input("keys", "esc")
    closed = lab.wait(lambda s: not is_open(s), 6)
    time.sleep(0.8)
    after = lab.shot("fullscreen-closed")
    cover.terminate()
    cover.wait(timeout=10)
    result = {"flow": "fullscreen", "opened": opened is not None, "closed": closed is not None, "shots": [resting, open_shot, after]}
    result["passed"] = opened is not None and closed is not None
    lab.quit()
    return result


FLOWS = {"idle": idle, "feel": feel, "keys-open": keys_open, "wake-hotkey": wake_hotkey, "hover": hover, "second-launch": second_launch, "tray": tray,
         "settings-pages": settings_pages, "hold-talk": hold_talk, "tap-talk": tap_talk, "dictate-keys": dictate_keys,
         "circle": circle, "circle-far": lambda lab: circle(lab, (1500, 760)), "routine-record": routine_record, "hook-probe": hook_probe, "hook-baseline": hook_baseline,
         "in-app-keys": in_app_keys, "recording-pill": recording_pill, "target-chip": target_chip, "fullscreen": fullscreen}


def main() -> int:
    names = sys.argv[1:] or list(FLOWS)

    def walk() -> int:
        failed = 0
        for name in names:
            lab = Lab(f"walk-{name}")
            try:
                result = lab.record(FLOWS[name](lab))
            except Exception as error:
                result = lab.record({"flow": name, "passed": False, "error": repr(error)})
                lab.close_editor()
                lab.quit()
            for log in ("state.jsonl", "perry.log"):
                if (RUN / log).exists():
                    (lab.evidence / log).write_bytes((RUN / log).read_bytes())
            failed += not result.get("passed")
        return failed

    return 1 if guarded(walk) else 0


if __name__ == "__main__":
    sys.exit(main())
