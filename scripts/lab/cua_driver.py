#!/usr/bin/env python3
"""Lab client for the Cua driver (cua-driver 0.82.1) over one persistent MCP stdio process.

Library:  import cua_driver as cua; cua.windows(pid=...); cua.nodes(window_id); cua.click(ref)
CLI:      cua_driver.py windows [--pid N] [--app NAME]
          cua_driver.py hotkey <combo e.g. cmd+option+p>
          cua_driver.py tool <name> [json-arguments]

The driver is the one Perry bundles. CUA_DRIVER overrides the binary. It runs in direct
mode, so macOS attributes Accessibility and Screen Recording to the process that runs the
lab script, the same as any lab drive. Nodes keep the shape the drills use: ref_id (an
element_token), role (AX role without the "AX" prefix, lower case), name, description,
value, bounds, depth.
"""

import json
import os
import queue
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
APP = os.environ.get("PERRY_APP", os.path.join(ROOT, "build/debug-p1/Build/Products/Debug/Perry.app"))
DRIVER_ARGUMENTS = ("mcp", "--direct", "--legacy-mcp")
REQUEST_TIMEOUT = 30
INTERACTIVE_ROLES = {"button", "textfield", "textarea", "searchfield", "checkbox", "radiobutton", "popupbutton",
                     "combobox", "menuitem", "menubutton", "link", "slider", "tab", "disclosuretriangle"}


def find_driver():
    candidates = [
        os.environ.get("CUA_DRIVER"),
        os.path.join(APP, "Contents/Resources/CuaDriver/bin/cua-driver"),
        os.path.join(ROOT, "App/Resources/CuaDriver/bin/cua-driver"),
        os.path.join(ROOT, "build/cua-experimental/out/cua-driver"),
    ]
    return next((path for path in candidates if path and os.access(path, os.X_OK)), candidates[1])


DRIVER = find_driver()


class DriverError(RuntimeError):
    def __init__(self, command, code, message):
        super().__init__(f"cua-driver {command}: {code} {message}")
        self.code = code


class Client:
    """One cua-driver MCP process. Requests are serial; a reader thread feeds the replies."""

    def __init__(self, binary=None):
        self.binary = binary or DRIVER
        env = dict(os.environ, CUA_DRIVER_RS_UPDATE_CHECK="0", CUA_DRIVER_RS_TELEMETRY_ENABLED="0")
        started = time.perf_counter()
        self.proc = subprocess.Popen([self.binary, *DRIVER_ARGUMENTS], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, text=True, bufsize=1)
        self.replies = queue.Queue()
        self.next_id = 0
        threading.Thread(target=self._read, daemon=True).start()
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": {"name": "perry-lab", "version": "1"}})
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        self.startup_ms = (time.perf_counter() - started) * 1000

    def _read(self):
        for line in self.proc.stdout:
            try:
                self.replies.put(json.loads(line))
            except ValueError:
                continue
        self.replies.put(None)

    def _send(self, message):
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params, timeout=REQUEST_TIMEOUT):
        self.next_id += 1
        wanted = self.next_id
        self._send({"jsonrpc": "2.0", "id": wanted, "method": method, "params": params})
        deadline = time.monotonic() + timeout
        while True:
            try:
                message = self.replies.get(timeout=max(0.0, deadline - time.monotonic()))
            except queue.Empty:
                raise DriverError(method, "TIMEOUT", f"no reply in {timeout}s")
            if message is None:
                raise DriverError(method, "EXITED", "cua-driver exited")
            if message.get("id") == wanted:
                if "error" in message:
                    error = message["error"]
                    raise DriverError(method, error.get("code", "RPC"), error.get("message", ""))
                return message.get("result") or {}

    def tool(self, name, arguments=None, timeout=REQUEST_TIMEOUT):
        """The raw tool result and the milliseconds the call took."""
        started = time.perf_counter()
        result = self.request("tools/call", {"name": name, "arguments": arguments or {}}, timeout)
        return (time.perf_counter() - started) * 1000, result

    def call(self, name, arguments=None, timeout=REQUEST_TIMEOUT):
        _, result = self.tool(name, arguments, timeout)
        structured = result.get("structuredContent")
        if result.get("isError"):
            text = " ".join(part.get("text", "") for part in result.get("content", []) if part.get("type") == "text")
            code = (structured or {}).get("error") if isinstance(structured, dict) else None
            raise DriverError(name, code if isinstance(code, str) else "TOOL_ERROR", text.strip())
        if structured is not None:
            return structured
        return {"text": " ".join(part.get("text", "") for part in result.get("content", []) if part.get("type") == "text")}

    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                self.proc.kill()


_client = None
_window_pids = {}
_snapshots = {}


def client():
    global _client
    if _client is None or _client.proc.poll() is not None:
        _client = Client()
    return _client


def close():
    global _client
    if _client is not None:
        _client.close()
        _client = None


def call(tool, **arguments):
    return client().call(tool, arguments)


def windows(pid=None, app_name=None):
    arguments = {"on_screen_only": False}
    if pid is not None:
        arguments["pid"] = pid
    if app_name is not None:
        arguments["app"] = app_name
    found = []
    for row in call("list_windows", **arguments).get("windows", []):
        if row.get("kind") == "window_sharing_indicator":
            continue
        if app_name is not None and str(row.get("app_name", "")).casefold() != app_name.casefold():
            continue
        _window_pids[row["window_id"]] = row["pid"]
        found.append({**row, "id": row["window_id"], "visible": row.get("is_on_screen", True), "minimized": False})
    return found


def window_pid(window_id):
    if window_id not in _window_pids:
        windows()
    if window_id not in _window_pids:
        raise DriverError("window", "WINDOW_NOT_FOUND", f"no window {window_id}")
    return _window_pids[window_id]


def role_of(raw):
    raw = str(raw or "")
    return (raw[2:] if raw.startswith("AX") else raw).lower()


def bounds_of(frame):
    if not isinstance(frame, dict):
        return None
    x, y = frame.get("x"), frame.get("y")
    width, height = frame.get("width", frame.get("w")), frame.get("height", frame.get("h"))
    if None in (x, y, width, height):
        return None
    return {"x": x, "y": y, "width": width, "height": height}


def state(window_id, screenshot=False, max_elements=2000, timeout_ms=3000):
    pid = window_pid(window_id)
    data = call("get_window_state", pid=pid, window_id=window_id, tree_format="elements", include_screenshot=screenshot,
                max_elements=max_elements, timeout_ms=timeout_ms)
    if data.get("snapshot_id"):
        _snapshots[data["snapshot_id"]] = (pid, window_id)
    return data


def nodes(window_id, interactive=True):
    """Flat element list for a window. interactive keeps elements that carry a token and an action or an input role."""
    flat = []
    for element in state(window_id).get("elements", []):
        token = element.get("element_token") or None
        role = role_of(element.get("role"))
        actionable = bool(token) and (bool(element.get("actions")) or role in INTERACTIVE_ROLES)
        if interactive and not actionable:
            continue
        flat.append({"ref_id": token, "role": role, "name": element.get("label"), "description": element.get("description"),
                     "value": element.get("value"), "bounds": bounds_of(element.get("frame")),
                     "depth": element.get("depth", 0), "actions": element.get("actions") or []})
    return flat


def text(node):
    return " ".join(str(node.get(key) or "") for key in ("name", "description", "value")).strip()


def find(window_id, needle=None, role=None):
    for node in nodes(window_id):
        if not node.get("ref_id"):
            continue
        if needle and needle not in text(node):
            continue
        if role and node.get("role") != role:
            continue
        return node
    return None


def target_of(ref):
    pid, window_id = _snapshots.get(str(ref).split(":")[0], (None, None))
    return {k: v for k, v in (("pid", pid), ("window_id", window_id)) if v is not None}


def click(ref):
    return call("click", element_token=ref, delivery_mode="background", **target_of(ref))


def type_text(ref, value):
    return call("type_text", element_token=ref, text=value, delivery_mode="background", **target_of(ref))


def press(combo, window_id=None):
    """A key or chord such as "return" or "cmd+shift+4". Without a window it goes to the frontmost app."""
    keys = [part for part in combo.split("+") if part]
    arguments = {"delivery_mode": "background"}
    if window_id is not None:
        arguments.update(pid=window_pid(window_id), window_id=window_id)
    else:
        arguments["scope"] = "desktop"
    if len(keys) == 1:
        return call("press_key", key=keys[0], **arguments)
    return call("hotkey", keys=keys, **arguments)


def main(argv):
    if argv[:1] == ["windows"]:
        pid = int(argv[argv.index("--pid") + 1]) if "--pid" in argv else None
        app = argv[argv.index("--app") + 1] if "--app" in argv else None
        print(json.dumps(windows(pid=pid, app_name=app), indent=2))
    elif len(argv) == 2 and argv[0] == "hotkey":
        press(argv[1])
    elif len(argv) >= 2 and argv[0] == "tool":
        print(json.dumps(call(argv[1], **(json.loads(argv[2]) if len(argv) > 2 else {})), indent=2))
    else:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    try:
        code = main(sys.argv[1:])
    except DriverError as error:
        print(error, file=sys.stderr)
        code = 1
    close()
    sys.exit(code)
