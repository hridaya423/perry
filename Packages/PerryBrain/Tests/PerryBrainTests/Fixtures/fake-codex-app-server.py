#!/usr/bin/env python3
import json
import os
import signal
import sys
import threading
import time

SCENARIO = os.environ.get("SCENARIO", "b")
STATE_FILE = os.environ.get("FAKE_STATE", "")


def effective_scenario():
    if SCENARIO == "d" and STATE_FILE:
        if os.path.exists(STATE_FILE):
            return "b"
        open(STATE_FILE, "w").write("once")
        return "d"
    return SCENARIO
LOG_PATH = os.environ.get("FAKE_LOG", "")
LOG_LOCK = threading.Lock()


def log(message):
    if not LOG_PATH:
        return
    with LOG_LOCK:
        parent = os.path.dirname(LOG_PATH)
        if parent:
            os.makedirs(parent, exist_ok=True)
        with open(LOG_PATH, "a") as fh:
            fh.write(json.dumps(message) + "\n")


def send(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def read_line():
    line = sys.stdin.readline()
    if not line:
        return None
    return json.loads(line)


def respond(request_id, result):
    send({"id": request_id, "result": result})


def respond_error(request_id, message):
    send({"id": request_id, "error": {"code": -32000, "message": message}})


def notify(method, params):
    send({"method": method, "params": params})


def handle_request(message):
    method = message.get("method")
    request_id = message.get("id")
    params = message.get("params") or {}
    log(message)

    if method == "initialize":
        if SCENARIO == "delayed-initialize":
            time.sleep(0.3)
        if SCENARIO == "blocked-initialize":
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            log({"blocked_pid": os.getpid()})
            time.sleep(60)
        respond(request_id, {"userAgent": "fake-codex/0.0.0"})
        return

    if method == "account/read":
        if SCENARIO == "a":
            respond(request_id, {"requiresOpenaiAuth": True, "account": None})
        else:
            respond(request_id, {
                "requiresOpenaiAuth": True,
                "account": {"type": "chatgpt", "email": "tester@example.com", "planType": "pro"},
            })
        return

    if method == "account/login/start":
        respond(request_id, {
            "type": "chatgpt",
            "authUrl": "https://example.invalid/auth?loginId=login-1",
            "loginId": "login-1",
        })
        if SCENARIO == "a":
            def complete():
                time.sleep(0.2)
                notify("account/login/completed", {"success": True, "loginId": "login-1"})
            threading.Thread(target=complete, daemon=True).start()
        return

    if method == "account/login/cancel":
        respond(request_id, {"status": "canceled"})
        return

    if method == "account/logout":
        respond(request_id, {})
        return

    if method == "account/rateLimits/read":
        respond(request_id, {
            "rateLimits": {
                "planType": "pro",
                "primary": {"usedPercent": 42, "windowDurationMins": 300, "resetsAt": 1893456000},
                "secondary": {"usedPercent": 10, "windowDurationMins": 10080, "resetsAt": 1894060800},
            },
            "rateLimitsByLimitId": None,
        })
        return

    if method == "model/list":
        respond(request_id, {
            "data": [{
                "id": "gpt-5.5",
                "model": "gpt-5.5",
                "displayName": "GPT-5.5",
                "description": "fake",
                "hidden": False,
                "isDefault": True,
                "defaultReasoningEffort": "medium",
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "medium"}],
                "inputModalities": ["text", "image"],
            }],
            "nextCursor": None,
        })
        return

    if method == "thread/start" and SCENARIO == "mute-thread" or method == "turn/start" and SCENARIO == "mute-turn":
        return

    if method == "thread/start":
        state["seq"] = state.get("seq", 0) + 1
        tid = "thr_%d" % state["seq"]
        state["dynamicTools"] = params.get("dynamicTools")
        state["threadId"] = tid
        respond(request_id, {
            "approvalPolicy": "never",
            "approvalsReviewer": "user",
            "cwd": params.get("cwd") or "/tmp",
            "model": params.get("model") or "gpt-5.5",
            "modelProvider": "openai",
            "sandbox": {"type": "readOnly"},
            "thread": {"id": tid},
        })
        return

    if method == "turn/start":
        tid = params.get("threadId", "thr_1")
        state["turnId"] = "turn_1"
        state["turnThread"] = tid
        state["threadTurns"][tid] = state["threadTurns"].get(tid, 0) + 1
        if SCENARIO == "stale-turn" and tid == "thr_1" and state["threadTurns"][tid] > 1:
            respond_error(request_id, "unknown thread %s" % tid)
            return
        reply = {"turn": {"id": "turn_1", "status": "inProgress", "items": []}}
        if SCENARIO != "stale-turn":
            respond(request_id, reply)
        scenario = effective_scenario()
        if scenario in ("missing-status", "unknown-status"):
            turn = {"id": "turn_1", "items": []}
            if scenario == "unknown-status":
                turn["status"] = "unexpected"
            notify("turn/completed", {"threadId": tid, "turn": turn})
        elif scenario in ("b", "stale-turn"):
            for delta in ["Hello", " from", " fake-codex"]:
                notify("item/agentMessage/delta", {
                    "threadId": tid, "turnId": "turn_1", "itemId": "it_1", "delta": delta,
                })
            notify("thread/tokenUsage/updated", {
                "threadId": tid, "turnId": "turn_1",
                "tokenUsage": {
                    "total": {"cachedInputTokens": 0, "inputTokens": 30, "outputTokens": 9,
                              "reasoningOutputTokens": 0, "totalTokens": 39},
                    "last": {"cachedInputTokens": 0, "inputTokens": 30, "outputTokens": 9,
                             "reasoningOutputTokens": 0, "totalTokens": 39},
                },
            })
            notify("turn/completed", {
                "threadId": tid,
                "turn": {"id": "turn_1", "status": "completed", "items": []},
            })
            if scenario == "stale-turn":
                # Completion can reach the provider before the turn/start reply resumes its caller.
                time.sleep(0.025)
                respond(request_id, reply)
        elif scenario == "twice":
            for item in ["it_1", "it_2"]:
                for delta in ["press Grid", "\nsay Done."]:
                    notify("item/agentMessage/delta", {
                        "threadId": tid, "turnId": "turn_1", "itemId": item, "delta": delta,
                    })
            notify("turn/completed", {
                "threadId": tid,
                "turn": {"id": "turn_1", "status": "completed", "items": []},
            })
        elif scenario == "c":
            send({
                "id": 9001, "method": "item/tool/call",
                "params": {
                    "threadId": tid, "turnId": "turn_1", "callId": "call_1",
                    "tool": state["dynamicTools"][0]["name"], "arguments": {"city": "Paris"},
                },
            })
        elif scenario == "f":
            names = {t["description"]: t["name"] for t in state["dynamicTools"]}
            for request_id_, call_id, tool in [
                (9101, "r1", "read"), (9102, "r2", "read"), (9103, "w1", "write"), (9104, "r3", "read"),
            ]:
                send({
                    "id": request_id_, "method": "item/tool/call",
                    "params": {
                        "threadId": tid, "turnId": "turn_1", "callId": call_id,
                        "tool": names[tool], "arguments": {},
                    },
                })
        elif scenario == "d":
            notify("item/agentMessage/delta", {
                "threadId": tid, "turnId": "turn_1", "itemId": "it_1", "delta": "partial",
            })
            sys.stdout.flush()
            os._exit(0)
        elif scenario == "e":
            pass
        elif scenario in ("reconnecting", "recovers", "usage", "idle"):
            turn = {"threadId": tid, "turnId": "turn_1"}
            def error(message, info, retry, detail="Connection failed: error sending request"):
                notify("error", dict(turn, willRetry=retry, error={
                    "message": message, "codexErrorInfo": info, "additionalDetails": detail,
                }))
            def reason():
                notify("item/started", dict(turn, item={"type": "reasoning", "id": "rs_1"}))
            def finish():
                time.sleep(0.24)
                notify("item/agentMessage/delta", dict(turn, itemId="it_1", delta="Recovered."))
                notify("turn/completed", {"threadId": tid, "turn": {"id": "turn_1", "status": "completed", "items": []}})
            if scenario == "usage":
                error("You\u2019ve hit your usage limit.", "usageLimitExceeded", False)
            elif scenario == "idle":
                error("Reconnecting... 1/5", {"responseStreamDisconnected": {}}, True,
                      "stream disconnected before completion: idle timeout waiting for SSE")
                reason()
            else:
                error("Reconnecting... waiting for network", {"responseStreamDisconnected": {}}, True)
                if scenario == "recovers":
                    time.sleep(0.04)
                    reason()
                    finish()
        return

    if method == "turn/interrupt":
        respond(request_id, {})
        notify("turn/completed", {
            "threadId": params.get("threadId", "thr_1"),
            "turn": {"id": params.get("turnId", "turn_1"), "status": "interrupted", "items": []},
        })
        return

    respond(request_id, {})


state = {"dynamicTools": None, "threadId": None, "turnId": None, "turnThread": None,
        "seq": 0, "threadTurns": {}}


def main():
    log({"fake": "started", "scenario": SCENARIO})
    while True:
        message = read_line()
        if message is None:
            return
        if "id" in message and "result" in message or "id" in message and "error" in message:
            log(message)
            if SCENARIO == "f" and message.get("id") in (9101, 9102, 9103, 9104):
                state["answered"] = state.get("answered", 0) + 1
                if state["answered"] == 4:
                    notify("turn/completed", {
                        "threadId": state["turnThread"] or "thr_1",
                        "turn": {"id": "turn_1", "status": "completed", "items": []},
                    })
                continue
            if message.get("id") == 9001 and SCENARIO == "c":
                result = message.get("result", {})
                items = result.get("contentItems", [])
                ok = bool(result.get("success")) and items and items[0].get("text") == "sunny"
                if not ok:
                    sys.stderr.write("tool call response assertion failed: %s\n" % message)
                    os._exit(3)
                notify("item/agentMessage/delta", {
                    "threadId": state["turnThread"] or "thr_1", "turnId": "turn_1",
                    "itemId": "it_2", "delta": "It is sunny.",
                })
                notify("turn/completed", {
                    "threadId": state["turnThread"] or "thr_1",
                    "turn": {"id": "turn_1", "status": "completed", "items": []},
                })
            continue
        if "method" in message and "id" not in message:
            log(message)
            continue
        if "method" in message and "id" in message:
            handle_request(message)


if __name__ == "__main__":
    main()
