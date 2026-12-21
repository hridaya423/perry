#!/usr/bin/env python3
"""A stand-in for Anthropic's Messages API, for running the real Claude Code with ANTHROPIC_BASE_URL.
The first turn that offers Perry's MCP tools calls one; the turn that carries its result answers
"Perry's tool said: <result>". Every request is appended to --log as JSON.
Usage: python3 stub_anthropic.py --port 8766 --log requests.jsonl"""

from __future__ import annotations

import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PREFERRED = ("perry_list", "integrations_list")


def perry_tool(tools: list[dict]) -> dict | None:
    offered = [tool for tool in tools if tool.get("name", "").startswith("mcp__perry__")
               and not (tool.get("input_schema") or {}).get("required")]
    for word in PREFERRED:
        for tool in offered:
            if word in tool["name"]:
                return tool
    return offered[0] if offered else None


def tool_result(messages: list[dict]) -> str | None:
    for message in reversed(messages):
        content = message.get("content")
        if message.get("role") != "user" or not isinstance(content, list):
            continue
        for block in content:
            if block.get("type") == "tool_result":
                inner = block.get("content")
                if isinstance(inner, list):
                    inner = " ".join(part.get("text", f"[{part.get('type')}]") for part in inner)
                return ("error: " if block.get("is_error") else "") + str(inner)
    return None


def reply(body: dict) -> tuple[list[dict], str]:
    result = tool_result(body.get("messages") or [])
    if result is not None:
        return [{"type": "text", "text": f"Perry's tool said: {result[:160]}"}], "end_turn"
    tool = perry_tool(body.get("tools") or [])
    if tool is not None:
        return [{"type": "tool_use", "id": "toolu_lab_1", "name": tool["name"], "input": {}}], "tool_use"
    return [{"type": "text", "text": "The lab model has no Perry tool to call."}], "end_turn"


def events(content: list[dict], stop: str, model: str) -> list[tuple[str, dict]]:
    out = [("message_start", {"type": "message_start", "message": {
        "id": "msg_lab", "type": "message", "role": "assistant", "model": model, "content": [],
        "stop_reason": None, "stop_sequence": None, "usage": {"input_tokens": 10, "output_tokens": 1}}})]
    for index, block in enumerate(content):
        if block["type"] == "text":
            out.append(("content_block_start", {"type": "content_block_start", "index": index, "content_block": {"type": "text", "text": ""}}))
            out.append(("content_block_delta", {"type": "content_block_delta", "index": index, "delta": {"type": "text_delta", "text": block["text"]}}))
        else:
            out.append(("content_block_start", {"type": "content_block_start", "index": index, "content_block": dict(block, input={})}))
            out.append(("content_block_delta", {"type": "content_block_delta", "index": index, "delta": {"type": "input_json_delta", "partial_json": json.dumps(block["input"])}}))
        out.append(("content_block_stop", {"type": "content_block_stop", "index": index}))
    out.append(("message_delta", {"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": None}, "usage": {"output_tokens": 5}}))
    out.append(("message_stop", {"type": "message_stop"}))
    return out


class Handler(BaseHTTPRequestHandler):
    log_path = ""

    def log_message(self, *_: object) -> None:
        pass

    def send(self, status: int, payload: dict) -> None:
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self) -> None:
        self.send(200, {"data": [], "has_more": False})

    def do_HEAD(self) -> None:
        self.send_response(200)
        self.end_headers()

    def do_POST(self) -> None:
        raw = self.rfile.read(int(self.headers.get("content-length") or 0))
        try:
            body = json.loads(raw or b"{}")
        except json.JSONDecodeError:
            body = {}
        path = self.path.split("?")[0]
        content, stop = reply(body) if path.endswith("/messages") else ([], "end_turn")
        with open(self.log_path, "a", encoding="utf-8") as log:
            log.write(json.dumps({"path": self.path, "stream": body.get("stream"),
                                  "tools": [tool.get("name") for tool in body.get("tools") or []],
                                  "messages": body.get("messages"), "reply": content}) + "\n")
        if path.endswith("/count_tokens"):
            self.send(200, {"input_tokens": 10})
            return
        if not path.endswith("/messages"):
            self.send(404, {"type": "error", "error": {"type": "not_found_error", "message": path}})
            return
        model = body.get("model") or "lab"
        if not body.get("stream"):
            self.send(200, {"id": "msg_lab", "type": "message", "role": "assistant", "model": model, "content": content,
                            "stop_reason": stop, "stop_sequence": None, "usage": {"input_tokens": 10, "output_tokens": 5}})
            return
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.end_headers()
        for name, data in events(content, stop, model):
            self.wfile.write(f"event: {name}\ndata: {json.dumps(data)}\n\n".encode())
            self.wfile.flush()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8766)
    parser.add_argument("--log", required=True)
    arguments = parser.parse_args()
    Handler.log_path = arguments.log
    ThreadingHTTPServer(("127.0.0.1", arguments.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
