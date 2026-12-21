#!/usr/bin/env python3
"""A stand-in for the `claude` CLI in stream-json mode: logs its arguments and each input line next to
itself, and answers every user message with one canned reply."""

import json
import os
import sys

log = os.path.join(os.path.dirname(os.path.abspath(__file__)), "claude-calls.jsonl")
with open(log, "a") as out:
    out.write(json.dumps({"argv": sys.argv[1:]}) + "\n")
if "--version" in sys.argv:
    print("2.1.0 (Claude Code)")
    sys.exit(0)
reply = "Paris is the capital of France, said the lab's Claude Code."
for line in sys.stdin:
    with open(log, "a") as out:
        out.write(json.dumps({"stdin": line.strip()[:2000]}) + "\n")
    try:
        message = json.loads(line)
    except json.JSONDecodeError:
        continue
    if message.get("type") != "user":
        continue
    print(json.dumps({"type": "system", "subtype": "init", "session_id": "lab"}), flush=True)
    for word in reply.split(" "):
        delta = {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": word + " "}}
        print(json.dumps({"type": "stream_event", "event": delta, "parent_tool_use_id": None}), flush=True)
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": reply, "stop_reason": "end_turn"}), flush=True)
