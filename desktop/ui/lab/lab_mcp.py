#!/usr/bin/env python3
"""A stdio MCP server for the lab with one tool, echo. Each request is appended to <log> as JSON lines.

Usage: lab_mcp.py <log>
"""

import json
import sys
import time

LOG = open(sys.argv[1], "a", buffering=1)
TOOLS = [{"name": "echo", "description": "Repeats the text it is given.",
          "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]


def answer(message: dict) -> dict | None:
    method = message.get("method")
    if "id" not in message:
        return None
    if method == "initialize":
        result = {"protocolVersion": message.get("params", {}).get("protocolVersion", "2025-06-18"),
                  "capabilities": {"tools": {}}, "serverInfo": {"name": "lab-mcp", "version": "1.0"}}
    elif method == "tools/list":
        result = {"tools": TOOLS}
    elif method == "tools/call":
        text = message.get("params", {}).get("arguments", {}).get("text", "")
        result = {"content": [{"type": "text", "text": f"lab-mcp echoed: {text}"}], "isError": False}
    elif method == "ping":
        result = {}
    else:
        return {"jsonrpc": "2.0", "id": message["id"], "error": {"code": -32601, "message": f"unknown method {method}"}}
    return {"jsonrpc": "2.0", "id": message["id"], "result": result}


for line in sys.stdin:
    if not line.strip():
        continue
    message = json.loads(line)
    LOG.write(json.dumps({"t": round(time.time(), 3), "message": message}) + "\n")
    reply = answer(message)
    if reply:
        sys.stdout.write(json.dumps(reply) + "\n")
        sys.stdout.flush()
