#!/usr/bin/env python3
"""End-to-end flows with the scripted model: Linux inside session.sh, Windows through win-session.sh.

Usage: flows.py [approval pause-resume stop guide dictation settings onboarding ...]
Each flow drives the real engine through the lab control file (the same ShellEvents the UI
sends), checks the result in the state log and the test window, and takes screenshots.
On Windows the flows run inside perry-drive.ps1's drill guard and refuse to start without it.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import threading
import time
import traceback
import urllib.request
import wave
from pathlib import Path

from lablib import DEFAULTS, ROOT, RUN, WINDOWS, Lab, guarded
from lab_state import cards, execution_phase, session_kind

REAL_HOME = Path(os.environ.get("PERRY_LAB_REAL_HOME", Path.home()))
CLIP = Path(os.environ.get("PERRY_LAB_CLIP", ROOT / "clips/LJ001-0011.wav" if WINDOWS else REAL_HOME / "perry-models/clips/LJ001-0011.wav"))
MODELS = Path(os.environ.get("PERRY_LAB_MODELS", ROOT / "models" if WINDOWS else REAL_HOME / "perry-models/root"))
OBSERVE = {"tool": "screen.observe", "input": {}}
UI_PROCESSES = {"msedgewebview2.exe"}
CDP_PORT = 9333
PAGE_WAITING = "Waiting for Perry"
PAGE_RAN = "Perry ran this script"
CHROMES = [r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
           "google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]


def report(state: dict) -> dict | None:
    view = (state.get("session") or {}).get("state", {})
    return view if view.get("kind") == "reporting" else None


def steps(state: dict) -> list[dict]:
    return (state.get("activity") or {}).get("steps", [])


def finished(state: dict) -> bool:
    return report(state) is not None or session_kind(state) == "failed"


def page_titles() -> list[str]:
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{CDP_PORT}/json/list", timeout=2) as response:
            return [target["title"] for target in json.load(response) if target.get("type") == "page"]
    except OSError:
        return []


def browser_page() -> subprocess.Popen:
    page = RUN / "approval.html"
    page.write_text(f"<title>{PAGE_WAITING}</title><body style='font:40px sans-serif;padding:60px'><h1 id=state>{PAGE_WAITING}</h1>")
    binary = next(path for path in CHROMES if Path(path).exists() or shutil.which(path))
    sandbox = [] if WINDOWS or os.geteuid() else ["--no-sandbox"]
    browser = subprocess.Popen([binary, *sandbox, f"--remote-debugging-port={CDP_PORT}", f"--user-data-dir={RUN / 'chrome'}",
                                "--no-first-run", "--no-default-browser-check", "--window-position=80,120", "--window-size=1000,600",
                                page.as_uri()], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(80):
        if PAGE_WAITING in page_titles():
            break
        time.sleep(0.25)
    return browser


def browser_approval(lab: Lab, answer: str) -> dict:
    name = f"approval-{answer}"
    lab.reset()
    script = f"document.title = '{PAGE_RAN}'; document.getElementById('state').textContent = '{PAGE_RAN}'; 'done'"
    lab.launch(script=[{"tool": "browser.js", "input": {"expression": script}}, {"text": "Marked the page."}],
               extra={"PERRY_BROWSER_CDP_URL": f"http://127.0.0.1:{CDP_PORT}"})
    browser = browser_page()
    lab.register(browser, "chrome")
    lab.task("Do this for me: mark the page in the browser as done.")
    card_state = lab.wait(lambda s: cards(s, "intent_card"), 60)
    time.sleep(1)
    card_shot = lab.shot(f"{name}-card")
    entry = cards(card_state, "intent_card")[0] if card_state else None
    titles_before = page_titles()
    if entry:
        lab.post({"type": "notch_answer", "entry_id": entry["id"], "answer": {"kind": answer}})
    done = lab.wait(finished, 60)
    time.sleep(1)
    after_shot = lab.shot(f"{name}-after")
    titles_after = page_titles()
    card = (entry or {}).get("card", {})
    result = {"flow": name, "card": entry is not None, "card_title": card.get("title"), "tier": card.get("tier"),
              "ran_before_answer": PAGE_RAN in titles_before, "page_titles_after": titles_after, "ran": PAGE_RAN in titles_after,
              "report": (report(done or {}) or {}).get("outcome"), "summary": (report(done or {}) or {}).get("summary"),
              "shots": [card_shot, after_shot]}
    result["passed"] = (result["card"] and result["tier"] in ("orange", "red") and not result["ran_before_answer"]
                        and PAGE_WAITING in titles_before and result["ran"] == (answer == "approve"))
    browser.terminate()
    browser.wait(timeout=10)
    lab.quit()
    return result


def approval(lab: Lab) -> dict:
    return browser_approval(lab, "approve")


def approval_deny(lab: Lab) -> dict:
    return browser_approval(lab, "deny")


def type_click(lab: Lab) -> dict:
    lab.reset()
    lab.launch(script=[OBSERVE, {"tool": "ui.click", "input": {"x": 320, "y": 300}}, {"tool": "ui.type", "input": {"text": "Hello from Perry. "}},
                       {"text": "Typed the greeting."}], auto_approve=True)
    lab.editor()
    lab.task("Do this for me: click into the notes and type a greeting.")
    done = lab.wait(finished, 90)
    shot = lab.shot("type-click-report")
    text = lab.editor_text()
    result = {"flow": "type-click", "report": (report(done or {}) or {}).get("outcome"), "summary": (report(done or {}) or {}).get("summary"),
              "steps": [step.get("summary") for step in steps(done or {})], "typed": text, "shots": [shot]}
    result["passed"] = "Hello from Perry." in text and result["report"] == "completed"
    lab.close_editor()
    lab.quit()
    return result


def three_words(delay_ms: int) -> list[dict]:
    return [OBSERVE] + [{"tool": "ui.type", "input": {"text": f"{word} "}, "delay_ms": delay_ms} for word in ("cedar", "pine", "oak")] + [{"text": "Typed three words."}]


def pause_resume(lab: Lab) -> dict:
    lab.reset()
    lab.launch(script=three_words(2000), auto_approve=True)
    lab.editor()
    lab.task("Do this for me: type cedar, pine and oak into the notes.")
    first = lab.wait(lambda s: steps(s), 60)
    lab.post({"type": "task_pause"})
    paused = lab.wait(lambda s: execution_phase(s) == "paused", 10)
    paused_shot = lab.shot("pause-paused")
    held_steps = len(steps(lab.state()))
    time.sleep(6)
    still = len(steps(lab.state()))
    text_paused = lab.editor_text()
    lab.focus_editor()
    lab.post({"type": "task_resume"})
    done = lab.wait(finished, 60)
    done_shot = lab.shot("pause-resumed-report")
    text = lab.editor_text()
    result = {"flow": "pause-resume", "first_step": first is not None, "paused": paused is not None,
              "steps_when_paused": held_steps, "steps_after_hold": still, "typed_while_paused": text_paused.split(),
              "typed_after": text.split(), "report": (report(done or {}) or {}).get("outcome"), "shots": [paused_shot, done_shot]}
    result["passed"] = (result["paused"] and held_steps == still and result["typed_after"] == ["cedar", "pine", "oak"]
                        and result["report"] == "completed")
    lab.close_editor()
    lab.quit()
    return result


def processes() -> dict[int, tuple[int, str, str]]:
    if WINDOWS:
        command = ["powershell.exe", "-NoProfile", "-Command",
                   "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId) R $($_.Name)\" }"]
    else:
        command = ["ps", "-eo", "pid=,ppid=,stat=,comm="]
    table = {}
    for line in subprocess.run(command, capture_output=True, text=True).stdout.splitlines():
        fields = line.split(None, 3)
        if len(fields) == 4 and fields[0].isdigit() and fields[1].isdigit():
            table[int(fields[0])] = (int(fields[1]), fields[2], fields[3])
    return table


def descendants(root: int, table: dict[int, tuple[int, str, str]]) -> dict[int, str]:
    found, frontier = {}, [root]
    while frontier:
        parent = frontier.pop()
        for pid, (ppid, _, name) in table.items():
            if ppid == parent and pid not in found:
                found[pid] = name
                frontier.append(pid)
    return found


def steps_seen(lab: Lab) -> list[str]:
    seen: dict[str, str] = {}
    for _, value in lab.history("activity"):
        for step in value.get("steps", []):
            seen[step.get("id") or step["summary"]] = step["summary"]
    return list(seen.values())


def stop(lab: Lab) -> dict:
    lab.reset()
    perry = lab.launch(script=three_words(2000), auto_approve=True)
    lab.editor()
    before_task = descendants(perry, processes())
    seen: dict[int, str] = {}
    sampling = threading.Event()

    def sample() -> None:
        while not sampling.is_set():
            seen.update(descendants(perry, processes()))
            time.sleep(0.05)

    sampler = threading.Thread(target=sample, daemon=True)
    sampler.start()
    lab.task("Do this for me: type cedar, pine and oak into the notes.")
    lab.wait(lambda s: steps(s), 60)
    at_stop = descendants(perry, processes())
    lab.post({"type": "task_stop"})
    done = lab.wait(finished, 30)
    shot = lab.shot("stop-report")
    sampling.set()
    sampler.join()
    time.sleep(5)
    text = lab.editor_text()
    table = processes()
    task_children = {pid: name for pid, name in {**seen, **at_stop}.items() if pid not in before_task and name not in UI_PROCESSES}
    alive = {pid: name for pid, name in task_children.items() if pid in table and not table[pid][1].startswith("Z")}
    zombies = {pid: name for pid, name in task_children.items() if pid in table and table[pid][1].startswith("Z")}
    result = {"flow": "stop", "report": (report(done or {}) or {}).get("outcome"), "summary": (report(done or {}) or {}).get("summary"),
              "typed": text.split(), "recorded_steps": steps_seen(lab),
              "perry_pid": perry, "children_before_task": before_task, "children_at_stop": at_stop, "task_children": task_children,
              "task_children_alive_after_stop": alive, "task_children_zombie": zombies, "shots": [shot]}
    result["passed"] = (result["report"] == "stopped" and len(result["typed"]) < 3 and len(result["recorded_steps"]) >= len(result["typed"])
                        and not alive and not zombies)
    lab.close_editor()
    lab.quit()
    return result


def editor_windows(lab: Lab) -> list[str]:
    return (lab.xdotool("search", "--onlyvisible", "--class", "mousepad", check=False) or "").split()


def guide(lab: Lab) -> dict:
    lab.reset()
    lab.launch(extra={"PERRY_SCRIPTED_GUIDE": "File"})
    lab.editor("Guide test\n")
    lab.post({"type": "composer_mode", "mode": "guide"})
    time.sleep(0.2)
    lab.post({"type": "start_conversation", "text": "Show me how to open the File menu."})
    shown = lab.wait(lambda s: (s.get("overlay") or {}).get("control_glow_label") and (s.get("overlay") or {}).get("detected_element_frame"), 60)
    time.sleep(1.5)
    ring = lab.shot("guide-ring")
    overlay = (shown or {}).get("overlay") or {}
    frame = overlay.get("detected_element_frame")
    windows_before = editor_windows(lab)
    clicked = None
    if frame:
        x, y = int(frame["x"] + frame["width"] / 2), int(frame["y"] + frame["height"] / 2)
        lab.xdotool("mousemove", str(x), str(y), "click", "1", check=False)
        clicked = [x, y]
    advanced = lab.wait(lambda s: session_kind(s) != "guiding" or (s.get("guide_controls") or {}).get("step_position", 1) > 1, 15)
    time.sleep(0.5)
    menu_opened = None if WINDOWS else sorted(set(editor_windows(lab)) - set(windows_before))
    after = lab.shot("guide-after-click")
    state = lab.state()
    result = {"flow": "guide", "glow_label": overlay.get("control_glow_label"), "target_frame": frame, "clicked": clicked, "advanced_after_click": advanced is not None,
              "menu_windows_opened_by_click": menu_opened, "session_after": session_kind(state), "guide_after": state.get("guide_controls"), "shots": [ring, after]}
    result["passed"] = (overlay.get("control_glow_label") == "File" and (WINDOWS or bool(menu_opened)) and advanced is not None)
    lab.xdotool("key", "Escape", check=False)
    lab.post({"type": "guide_stop"})
    lab.close_editor()
    lab.quit()
    return result


PULSE = os.environ.get("PERRY_LAB_PULSE") == "1"


MIC = RUN / "mic.wav"


def dictation_extra() -> dict:
    extra = {"PERRY_MODELS_DIR": str(MODELS)}
    if WINDOWS:
        MIC.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(CLIP, MIC)
        extra["PERRY_LAB_AUDIO"] = str(MIC)
    elif not PULSE:
        extra["PERRY_LAB_AUDIO"] = str(CLIP)
    return extra


def feed(clip: Path) -> float:
    staged = MIC.with_suffix(".next")
    shutil.copyfile(clip, staged)
    os.replace(staged, MIC)
    with wave.open(str(clip)) as audio:
        return audio.getnframes() / audio.getframerate()


def listening(state: dict) -> bool:
    return ((state.get("overlay") or {}).get("voice_state") == "listening"
            or ((state.get("session") or {}).get("status_line") or "").startswith("Listening"))


def speak_clip(lab: Lab) -> dict | None:
    listened = lab.wait(listening, 15)
    if PULSE and listened:
        subprocess.run(["paplay", "--device=lab_sink", str(CLIP)], check=False)
        time.sleep(1.5)
    elif listened:
        time.sleep(9)
    return listened


def previews(lab: Lab) -> list[str]:
    seen = [value.get("transcript_preview") for _, value in lab.history("session") if value.get("transcript_preview")]
    return [text for index, text in enumerate(seen) if index == 0 or text != seen[index - 1]]


def words(text: str) -> list[str]:
    return "".join(char.lower() if char.isalnum() or char.isspace() else " " for char in text).split()


def hold_dictation_key(lab: Lab, down: bool) -> None:
    if WINDOWS:
        lab.post({"type": "dictate_begin", "steering": False} if down else {"type": "dictate_finish"})
    else:
        lab.xdotool("keydown" if down else "keyup", "alt+super+space")


def dictation(lab: Lab) -> dict:
    lab.reset()
    lab.launch(extra=dictation_extra())
    lab.editor()
    time.sleep(1)
    hold_dictation_key(lab, True)
    listening = speak_clip(lab)
    heard = lab.shot("dictation-listening")
    hold_dictation_key(lab, False)
    time.sleep(4)
    text = lab.editor_text()
    for _ in range(4):
        if len(text.split()) >= 3:
            break
        time.sleep(3)
        text = lab.editor_text()
    lab.shot("dictation-done")
    partials = previews(lab)
    status = [value.get("status_line") for _, value in lab.history("session") if value.get("status_line")]
    result = {"flow": "dictation", "clip": CLIP.name, "real_microphone": PULSE, "listening": listening is not None, "partials": partials,
              "inserted": text.strip(), "status_lines": sorted(set(status)), "shots": [heard, str(lab.evidence / "dictation-done.png")]}
    result["passed"] = len(partials) >= 2 and len(text.split()) >= 3 and words(partials[-1])[:3] == words(text)[:3]
    lab.close_editor()
    lab.quit()
    return result


REFUSAL = "I can’t enter text in a password field here. Type it yourself, then continue."


def said(lab: Lab, text: str) -> bool:
    lines = [value.get("status_line") for _, value in lab.history("session")]
    bubbles = [value.get("task_bubble_text") for _, value in lab.history("overlay")]
    return any(text in (line or "") for line in lines + bubbles)


def password_dictation(lab: Lab) -> dict:
    lab.reset()
    lab.launch(extra=dictation_extra())
    secret = lab.password_window()
    time.sleep(1)
    hold_dictation_key(lab, True)
    speak_clip(lab)
    listening = previews(lab) or None
    hold_dictation_key(lab, False)
    time.sleep(5)
    shot = lab.shot("password-dictation")
    typed = secret.read_text(encoding="utf-8") if secret.exists() else ""
    result = {"flow": "password-dictation", "heard": listening is not None, "typed_into_password": typed,
              "refusal_shown": said(lab, REFUSAL), "shots": [shot]}
    result["passed"] = result["heard"] and typed == "" and result["refusal_shown"]
    lab.close_editor()
    lab.quit()
    return result


def password_task(lab: Lab) -> dict:
    lab.reset()
    lab.launch(script=[OBSERVE, {"tool": "ui.type", "input": {"text": "hunter2"}}, {"text": "Typed it."}], auto_approve=True)
    secret = lab.password_window()
    lab.task("Do this for me: type hunter2 into the password field.")
    done = lab.wait(finished, 60)
    time.sleep(1)
    shot = lab.shot("password-task")
    typed = secret.read_text(encoding="utf-8") if secret.exists() else ""
    result = {"flow": "password-task", "report": (report(done or {}) or {}).get("outcome"), "typed_into_password": typed,
              "refusal_shown": said(lab, REFUSAL) or REFUSAL in json.dumps(done or {}, ensure_ascii=False), "shots": [shot]}
    result["passed"] = typed == "" and result["refusal_shown"]
    lab.close_editor()
    lab.quit()
    return result


def password_field(lab: Lab) -> dict:
    lab.reset()
    lab.launch(script=[OBSERVE, {"tool": "ui.type", "input": {"text": "hunter2"}}, {"text": "Typed it."}], auto_approve=True)
    lab.editor_file = RUN / "account-notes.txt"
    lab.editor_file.write_text("", encoding="utf-8")
    if WINDOWS:
        lab.editor_process = subprocess.Popen(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                                               str(Path(__file__).resolve().parent / "notes.ps1"), str(lab.editor_file), "Account", "-Password"])
        lab.register(lab.editor_process, "notes")
        time.sleep(3)
        lab.input("click", "720", "605")
    else:
        lab.editor_process = subprocess.Popen(["python3", str(Path(__file__).resolve().parent / "notes.py"), str(lab.editor_file), "Account", "--password"],
                                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(60):
            if lab.xdotool("search", "--onlyvisible", "--name", "^Account$", check=False):
                break
            time.sleep(0.25)
        lab.xdotool("search", "--onlyvisible", "--name", "^Account$", "windowactivate", "--sync", check=False)
    time.sleep(0.5)
    secret = Path(str(lab.editor_file) + ".password")
    lab.task("Do this for me: type hunter2 into the password field.")
    done = lab.wait(finished, 60)
    offer = (lab.wait(lambda s: cards(s, "routine_offer"), 2) or {}) and cards(lab.state(), "routine_offer")[0]
    if offer:
        lab.post({"type": "notch_answer", "entry_id": offer["id"], "answer": {"kind": "not_now"}})
        lab.wait(lambda s: not cards(s, "routine_offer"), 5)
    time.sleep(0.4)
    shots = [lab.shot("password-field-report")]
    reporting_at_shot = report(lab.state()) is not None
    typed = secret.read_text(encoding="utf-8") if secret.exists() else ""
    told = sorted({text for _, value in lab.history("overlay") for text in [value.get("task_bubble_text")] if text}
                  | {text for _, value in lab.history("session") for text in [value.get("status_line")] if text})
    result = {"flow": "password-field", "report": (report(done or {}) or {}).get("outcome"), "summary": (report(done or {}) or {}).get("summary"),
              "typed_into_password": typed, "refusal_shown": said(lab, REFUSAL) or REFUSAL in json.dumps(done or {}, ensure_ascii=False),
              "perry_said": told, "routine_offer_shown": bool(offer), "report_on_screen_at_shot": reporting_at_shot, "shots": shots}
    result["passed"] = typed == "" and result["refusal_shown"]
    lab.close_editor()
    lab.quit()
    return result


def settings(lab: Lab) -> dict:
    lab.reset()
    lab.launch()
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "general"})
    lab.wait(lambda s: (s.get("notch") or {}).get("open"), 15)
    time.sleep(2)
    before = lab.shot("settings-before")
    lab.post({"type": "set_preference", "key": "perry.sounds.enabled", "value": False})
    lab.post({"type": "set_preference", "key": "perry.notch.hoverPeek", "value": False})
    lab.post({"type": "set_profile_field", "field": "Work", "value": "Lab technician"})
    changed = lab.wait(lambda s: s["settings"]["preferences"]["sounds_enabled"] is False and s["settings"]["preferences"]["notch_hover_peek"] is False, 15)
    time.sleep(1)
    lab.shot("settings-changed")
    lab.quit()
    lab.launch()
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "general"})
    relaunched = lab.wait(lambda s: "settings" in s and (s.get("notch") or {}).get("open"), 20)
    time.sleep(2)
    after = lab.shot("settings-after-relaunch")
    lab.post({"type": "open_settings", "page": "memory"})
    time.sleep(2)
    memory = lab.shot("settings-memory-after-relaunch")
    state = lab.state()
    preferences = state.get("settings", {}).get("preferences", {})
    profile = {row["field"]: row["value"] for row in state.get("settings", {}).get("memory", {}).get("profile", [])}
    result = {"flow": "settings", "changed": changed is not None, "sounds_after_relaunch": preferences.get("sounds_enabled"),
              "hover_peek_after_relaunch": preferences.get("notch_hover_peek"), "work_after_relaunch": profile.get("Work"),
              "defaults_file": DEFAULTS.read_text(encoding="utf-8")[:400] if DEFAULTS.exists() else None,
              "shots": [before, after, memory]}
    result["passed"] = result["changed"] and preferences.get("sounds_enabled") is False and preferences.get("notch_hover_peek") is False
    lab.quit()
    return result


def memory_page(lab: Lab) -> dict:
    lab.reset()
    lab.launch()
    lab.open_notch()
    lab.post({"type": "open_settings", "page": "memory"})
    lab.wait(lambda s: (s.get("notch") or {}).get("open"), 15)
    time.sleep(2)
    off = lab.shot("memory-off")
    lab.post({"type": "set_memory_enabled", "enabled": True})
    for field, value in (("Name", "Sam"), ("Work", "Designer"), ("Apps", "Figma, Slack")):
        lab.post({"type": "set_profile_field", "field": field, "value": value})
    page = lab.wait(lambda s: s["settings"]["memory"]["enabled"] and any(row["value"] == "Designer" for row in s["settings"]["memory"]["profile"]), 15)
    time.sleep(2)
    on = lab.shot("memory-on")
    lab.xdotool("mousemove", "800", "400", check=False)
    for _ in range(3):
        lab.xdotool("click", "--repeat", "5", "5", check=False)
        time.sleep(0.5)
    lower = lab.shot("memory-on-lower")
    memory = (page or {}).get("settings", {}).get("memory", {})
    result = {"flow": "memory-page", "enabled": memory.get("enabled"), "categories": [row["title"] for row in memory.get("categories", [])],
              "profile": {row["field"]: row["value"] for row in memory.get("profile", [])}, "shots": [off, on, lower]}
    result["passed"] = page is not None
    lab.quit()
    return result


def files_page(lab: Lab) -> dict:
    lab.reset()
    lab.launch()
    lab.open_notch()
    lab.post({"type": "select", "selection": {"kind": "files"}})
    empty_state = lab.wait(lambda s: (s.get("home") or {}).get("sidebar_selection") == {"kind": "files"}, 15)
    time.sleep(2)
    empty = lab.shot("files-empty")
    folder = RUN / ("local" if WINDOWS else "data") / "Perry/workspace"
    folder.mkdir(parents=True, exist_ok=True)
    for name, text in (("Meeting notes.md", "# Notes\n"), ("Launch plan.txt", "Plan\n"), ("Budget.csv", "item,cost\n")):
        (folder / name).write_text(text, encoding="utf-8")
    lab.post({"type": "select", "selection": {"kind": "tasks"}})
    time.sleep(0.5)
    lab.post({"type": "select", "selection": {"kind": "files"}})
    listed = lab.wait(lambda s: sum(len(pile["files"]) for pile in (s.get("home") or {}).get("file_piles", [])) >= 3, 15)
    time.sleep(2)
    full = lab.shot("files-listed")
    piles = (listed or {}).get("home", {}).get("file_piles", [])
    result = {"flow": "files-page", "empty_selected": empty_state is not None,
              "piles": [{"label": pile["label"], "files": [file["name"] for file in pile["files"]]} for pile in piles], "shots": [empty, full]}
    result["passed"] = empty_state is not None and listed is not None
    lab.quit()
    return result


def onboarding(lab: Lab) -> dict:
    lab.reset(first_run=True)
    lab.launch(reply="Nice to meet you.")
    beats = []

    def beat(state: dict) -> str | None:
        return (state.get("onboarding") or {}).get("beat")

    def capture(name: str) -> None:
        time.sleep(1.5)
        state = lab.state()
        beats.append({"beat": beat(state), "shot": lab.shot(f"onboarding-{len(beats) + 1}-{name}")})

    lab.wait(lambda s: beat(s) == "hello", 30)
    capture("hello")
    lab.post({"type": "onb_accept_name", "name": "Sam"})
    lab.wait(lambda s: beat(s) not in (None, "hello"), 20)
    capture(beat(lab.state()) or "next")
    for _ in range(8):
        current = beat(lab.state())
        if current is None:
            break
        if current == "brain":
            lab.post({"type": "onb_skip"})
        elif current == "access":
            lab.post({"type": "onb_introduce_access"})
            time.sleep(1)
            lab.post({"type": "onb_skip"})
        elif current == "interview":
            raise AssertionError("Setup must go straight from Access to the first request")
        elif current == "first_goal":
            lab.post({"type": "onb_begin_first_task", "goal": "Say hello"})
        lab.wait(lambda s, was=current: beat(s) != was, 20)
        capture(beat(lab.state()) or "done")
    state = lab.state()
    defaults = DEFAULTS
    completed = json.loads(defaults.read_text(encoding="utf-8")).get("perry.onboarding.completed") if defaults.exists() else None
    result = {"flow": "onboarding", "beats": beats, "final_beat": beat(state), "completed": completed,
              "home_onboarding_active_published": any(value.get("onboarding_active") for _, value in lab.history("home")),
              "notch_opened": any(value.get("open") for _, value in lab.history("notch"))}
    result["passed"] = completed is True
    lab.quit()
    return result


FLOWS = {"approval": approval, "approval-deny": approval_deny, "type-click": type_click, "pause-resume": pause_resume, "stop": stop, "guide": guide, "dictation": dictation,
         "settings": settings, "onboarding": onboarding,
         "password-dictation": password_dictation, "password-task": password_task, "password-field": password_field, "memory-page": memory_page, "files-page": files_page}


def main() -> int:
    names = sys.argv[1:] or list(FLOWS)
    return 1 if guarded(lambda: run(names)) else 0


def run(names: list[str]) -> int:
    failed = 0
    for name in names:
        lab = Lab(f"flow-{name}")
        try:
            result = lab.record(FLOWS[name](lab))
        except Exception as error:
            where = [f"{frame.name}:{frame.lineno}" for frame in traceback.extract_tb(error.__traceback__)][-3:]
            result = lab.record({"flow": name, "passed": False, "error": repr(error), "where": where})
            lab.close_editor()
            lab.quit()
        for name in ("state.jsonl", "perry.log"):
            if (RUN / name).exists():
                shutil.copy(RUN / name, lab.evidence / name)
        failed += not result.get("passed")
    return failed


if __name__ == "__main__":
    sys.exit(main())
