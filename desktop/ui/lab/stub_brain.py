#!/usr/bin/env python3
"""A local OpenAI-compatible model for the lab: no account and no traffic off the machine.

Usage: stub_brain.py --port 8765 --log requests.jsonl [--rules rules.json] [--discovery]

Serves POST /v1/chat/completions (SSE or plain JSON) and GET /v1/models. With --discovery it also
answers Ollama's /api/tags on 11434 and LM Studio's /v1/models on 1234.

Rules are tried in order; the first whose "when" matches answers. "when" keys: "last_user", "system",
"any" (substrings), "tools" (bool: the request offers tools), "turn" (prior assistant tool calls).
"reply" keys: "text", "json" (sent as text), "tool" + "arguments", "status" + "body" (an HTTP error),
"guide" (control labels: answers the guide planner and next-step prompts the way perry-app's scripted
model does), "mark" (verb, label, text: an answer carrying an inline mark on the element whose listed
line names label), "tool_match" (calls the first offered tool whose name contains it, with "arguments"), "{element:Label}" in an argument becomes the id of the listed element with that label; "echo" (prefix: repeats the last user message), "delay" (seconds). "times" limits how often a rule answers. POST /stub/rules replaces the rules.
"""

from __future__ import annotations

import argparse
import json
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MODEL = "stub-brain"
LOCK = threading.Lock()
RULES: list[dict] = []
LOG: Path | None = None


def text_of(content: object) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(part.get("text", "") for part in content if isinstance(part, dict))
    return ""


def scrub(value: object) -> object:
    if isinstance(value, dict):
        return {key: ("<image>" if key == "url" and str(item).startswith("data:") else scrub(item)) for key, item in value.items()}
    if isinstance(value, list):
        return [scrub(item) for item in value]
    return value


def matches(when: dict, request: dict) -> bool:
    messages = request.get("messages", [])
    system = "\n".join(text_of(m.get("content")) for m in messages if m.get("role") == "system")
    users = [text_of(m.get("content")) for m in messages if m.get("role") == "user"]
    turn = sum(1 for m in messages if m.get("role") == "assistant" and m.get("tool_calls"))
    checks = {
        "last_user": lambda v: v.lower() in (users[-1] if users else "").lower(),
        "system": lambda v: v in system,
        "any": lambda v: v in json.dumps(request, ensure_ascii=False),
        "tools": lambda v: bool(request.get("tools")) == v,
        "turn": lambda v: turn == v,
    }
    return all(checks[key](value) for key, value in when.items())


def choose(request: dict) -> dict:
    with LOCK:
        for rule in RULES:
            if rule.get("times", 1) <= 0 or not matches(rule.get("when", {}), request):
                continue
            if "times" in rule:
                rule["times"] -= 1
            return rule["reply"]
    return {"text": "Stub reply."}


def guide_reply(labels: list[str], request: dict) -> dict:
    text = "\n".join(text_of(m.get("content")) for m in request.get("messages", []))
    controls = []
    for line in text.splitlines():
        if line.startswith("[") and "] " in line:
            ident, rest = line[1:].split("] ", 1)
            controls.append((ident, rest.split(" ", 1)[1].strip() if " " in rest else ""))
    find = {label.lower(): ident for ident, label in reversed(controls)}
    if "List, in order, the controls" in text:
        return {"steps": [{"instruction": f"Click {label}.", "target": find[label.lower()]} for label in labels if label.lower() in find]}
    verified = text.split("Independently verified steps:", 1)[1].split("Choose the single next control")[0] if "Independently verified steps:" in text else ""
    finished = sum(1 for line in map(str.strip, verified.splitlines()) if line and line != "none yet" and not line.endswith(":"))
    if finished >= len(labels):
        return {"done": True}
    label = labels[finished]
    if label.lower() not in find:
        return {"blocked": f"No control named {label} is on screen."}
    return {"step": {"instruction": f"Click {label}.", "target": find[label.lower()]}}


def element_ids(label: str, request: dict) -> list[str]:
    text = "\n".join(text_of(m.get("content")) for m in request.get("messages", []))
    escaped = re.escape(label)
    return re.findall(r"\[([A-Za-z]*\d+)\][^\n]*?" + escaped, text) + re.findall(r'"id":"([A-Za-z]*\d+)","label":"' + escaped + '"', text)


def fill_elements(arguments: dict, request: dict) -> dict:
    def fill(value: object) -> object:
        if isinstance(value, str) and value.startswith("{element:") and value.endswith("}"):
            found = element_ids(value[9:-1], request)
            return found[-1] if found else value
        return value
    return {key: fill(value) for key, value in arguments.items()}


def mark_reply(mark: dict, request: dict) -> str:
    found = element_ids(mark["label"], request)
    tag = f'\u27e6{mark.get("verb", "ring")} {found[-1]} "{mark["label"]}"\u27e7' if found else mark["label"]
    return mark.get("text", "It is here: {mark}.").replace("{mark}", tag)


def chunk(delta: dict, finish: str | None = None, usage: bool = False) -> bytes:
    choice: dict = {"index": 0, "delta": delta}
    if finish:
        choice["finish_reason"] = finish
    body: dict = {"choices": [choice]}
    if usage:
        body["usage"] = {"prompt_tokens": 100, "completion_tokens": 10}
    return f"data: {json.dumps(body)}\n\n".encode()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_: object) -> None:
        pass

    def send(self, status: int, body: object, kind: str = "application/json") -> None:
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def record(self, request: object, reply: object) -> None:
        if LOG:
            with LOCK, LOG.open("a", encoding="utf-8") as out:
                out.write(json.dumps({"t": round(time.time(), 3), "port": self.server.server_port, "path": self.path,
                                      "via": {"cf_ray": bool(self.headers.get("Cf-Ray")), "proto": self.headers.get("X-Forwarded-Proto")},
                                      "request": scrub(request), "reply": reply}, ensure_ascii=False) + "\n")

    def do_GET(self) -> None:
        port = self.server.server_port
        if port == 11434 and self.path.rstrip("/") == "/api/tags":
            body: object = {"models": [{"name": "stub-llama:8b", "model": "stub-llama:8b", "digest": "0123456789ab"}]}
        elif self.path.rstrip("/") == "/v1/models":
            body = {"object": "list", "data": [{"id": "stub-studio-7b" if port == 1234 else MODEL, "object": "model"}]}
        else:
            self.record(None, 404)
            self.send(404, {"error": {"message": "not found"}})
            return
        self.record(None, body)
        self.send(200, body)

    def do_POST(self) -> None:
        raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        request = json.loads(raw or b"{}")
        if self.path == "/stub/rules" and self.headers.get("Cf-Ray"):
            self.send(403, {"error": {"message": "the lab sets rules locally"}})
            return
        if self.path == "/stub/rules":
            with LOCK:
                RULES[:] = request
            self.send(200, {"rules": len(request)})
            return
        if not self.path.rstrip("/").endswith("/chat/completions"):
            self.record(request, 404)
            self.send(404, {"error": {"message": "not found"}})
            return
        reply = choose(request)
        self.record(request, reply)
        time.sleep(reply.get("delay", 0))
        if "status" in reply:
            self.send(reply["status"], {"error": {"message": reply.get("body", "stub failure")}})
            return
        if "guide" in reply:
            reply = {"json": guide_reply(reply["guide"], request)}
        if "tool_match" in reply:
            names = [t.get("function", {}).get("name", "") for t in request.get("tools", [])]
            reply = dict(reply, tool=next((n for n in names if reply["tool_match"] in n), reply["tool_match"]))
        if "mark" in reply:
            reply = {"text": mark_reply(reply["mark"], request)}
        if "echo" in reply:
            users = [text_of(m.get("content")) for m in request.get("messages", []) if m.get("role") == "user"]
            reply = {"text": reply["echo"] + (users[-1].strip().splitlines()[-1] if users else "")}
        text = json.dumps(reply["json"]) if "json" in reply else reply.get("text", "")
        call = {"id": f"call_{int(time.time() * 1000)}", "type": "function",
                "function": {"name": reply["tool"], "arguments": json.dumps(fill_elements(reply.get("arguments", {}), request))}} if "tool" in reply else None
        if not request.get("stream"):
            message: dict = {"role": "assistant", "content": text}
            if call:
                message["tool_calls"] = [call]
            self.send(200, {"id": "stub", "object": "chat.completion", "model": request.get("model", MODEL),
                            "choices": [{"index": 0, "message": message, "finish_reason": "tool_calls" if call else "stop"}],
                            "usage": {"prompt_tokens": 100, "completion_tokens": 10}})
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        parts = [chunk({"role": "assistant", "content": ""})]
        words = text.split(" ")
        parts += [chunk({"content": word if i == 0 else " " + word}) for i, word in enumerate(words) if text]
        if call:
            parts.append(chunk({"tool_calls": [{"index": 0, "id": call["id"], "type": "function",
                                                "function": {"name": call["function"]["name"], "arguments": ""}}]}))
            parts.append(chunk({"tool_calls": [{"index": 0, "function": {"arguments": call["function"]["arguments"]}}]}))
        parts.append(chunk({}, "tool_calls" if call else "stop", usage=True))
        parts.append(b"data: [DONE]\n\n")
        for part in parts:
            self.wfile.write(part)
            self.wfile.flush()


def serve(port: int) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer(("0.0.0.0", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def main() -> None:
    global LOG
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--rules", type=Path)
    parser.add_argument("--discovery", action="store_true")
    args = parser.parse_args()
    LOG = args.log
    if args.rules:
        RULES[:] = json.loads(args.rules.read_text())
    serve(args.port)
    if args.discovery:
        serve(11434)
        serve(1234)
    print(f"stub brain on port {args.port}", flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main()
