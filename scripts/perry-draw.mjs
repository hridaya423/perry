#!/usr/bin/env node
import { spawn } from "node:child_process";
import { isAbsolute, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

if (process.argv[2] === "--config") {
  const server = { command: process.execPath, args: [fileURLToPath(import.meta.url)] };
  console.log(JSON.stringify({ mcpServers: { "perry-draw": server } }, null, 2));
  process.exit(0);
}

const helper = process.env.PERRY_MCP_HELPER || {
  darwin: "/Applications/Perry.app/Contents/MacOS/perry-mcp",
  win32: join(process.env.LOCALAPPDATA || "", "PerryApp", "current", "perry-mcp.exe"),
  linux: "/opt/perry/perry-mcp",
}[process.platform];
const shapes = ["ring", "arrow", "point", "underline", "caption", "path"];
const string = { type: "string", maxLength: 256 };
const pixel = { type: "number", minimum: 0, maximum: 1568 };
const schema = (properties, required = []) => ({ type: "object", properties, required, additionalProperties: false });
const tools = [
  {
    name: "observe",
    description: "Read one window for drawing. Returns up to 60 control IDs and labels. Filter by label or role. Request an image only if needed. Observe again after a window changes or scrolls.",
    inputSchema: schema({
      bundleID: { ...string, minLength: 1, description: "Target app ID, e.g. com.apple.calculator on Mac, notepad.exe on Windows, org.gnome.TextEditor on Linux." },
      windowTitle: string, filter: string, image: { type: "boolean", default: false },
    }, ["bundleID"]),
  },
  {
    name: "draw",
    description: "Mark a control from the latest observation by elementID. With an image, use x and y from its top left, or points for a path. Marks fade after 15 seconds.",
    inputSchema: schema({
      shape: { type: "string", enum: shapes },
      elementID: string, label: { type: "string", maxLength: 80 }, x: pixel, y: pixel,
      points: { type: "array", minItems: 2, maxItems: 128, items: schema({ x: pixel, y: pixel }, ["x", "y"]) },
    }, ["shape"]),
  },
  { name: "clear", description: "Clear all of Perry’s drawn marks.", inputSchema: schema({}) },
];
const message = (text, isError = false) => ({ content: [{ type: "text", text }], isError });
const fail = (text) => message(text, true);
let session;
let idle;
let observed;

function disconnect() {
  clearTimeout(idle);
  session?.child.kill();
  session = observed = undefined;
}

async function exchange(method, params) {
  const { child, replies } = session;
  const id = ++session.id;
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  const { value, done } = await replies.next();
  if (done) throw new Error("Perry closed the connection");
  const reply = JSON.parse(value);
  if (reply.id !== id || !reply.result) throw new Error("Invalid reply from Perry");
  return reply.result;
}

async function call(name, args) {
  clearTimeout(idle);
  const timeout = setTimeout(disconnect, 60_000);
  try {
    if (!session) {
      if (!helper || !isAbsolute(helper)) return fail("Set PERRY_MCP_HELPER to the absolute path of Perry’s bundled helper.");
      const child = spawn(helper, [], { windowsHide: true, stdio: ["pipe", "pipe", "inherit"] });
      const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
      child.on("error", () => lines.close());
      child.stdin.on("error", () => lines.close());
      session = { child, id: 0, replies: lines[Symbol.asyncIterator]() };
      await exchange("initialize", { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "perry-draw", version: "1" } });
      child.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    }
    const result = await exchange("tools/call", { name, arguments: args });
    idle = setTimeout(disconnect, 60_000);
    return result;
  } catch {
    disconnect();
    return fail("Open Perry and try again. For a custom installation, check PERRY_MCP_HELPER.");
  } finally {
    clearTimeout(timeout);
  }
}

async function observe({ bundleID, windowTitle, filter = "", image = false }) {
  observed = undefined;
  if (typeof bundleID !== "string" || !bundleID.trim()) return fail("Specify the target app’s bundleID. A window title alone cannot identify an app.");
  if (![bundleID, windowTitle, filter].every((s) => s === undefined || (typeof s === "string" && s.length <= 256)) || typeof image !== "boolean") {
    return fail("Use text for the window and filter, and a boolean for image.");
  }
  const result = await call("screen.observe", { bundleID: bundleID.trim(), windowTitle });
  if (result.isError) return fail(result.content.find((part) => part.type === "text")?.text || "Perry couldn’t read this window.");
  const summary = JSON.parse(result.content[0].text);
  const screenshot = image && result.content.find((part) => part.type === "image");
  const needle = filter.trim().toLowerCase();
  const matches = summary.elements.filter(({ role, label }) => `${role} ${label}`.toLowerCase().includes(needle));
  const controls = matches.slice(0, 60).map(({ id, role, label }) => ({ id, role, label: label.slice(0, 120) }));
  const response = message(JSON.stringify({
    app: summary.app, window: summary.window, onScreen: summary.onScreen, controls,
    more: matches.length > controls.length, incomplete: summary.complete?.startsWith("no:") ?? false,
  }));
  if (screenshot) response.content.push(screenshot);
  observed = { ids: new Set(controls.map((c) => c.id)), image: !!screenshot };
  return response;
}

const coordinate = (value) => Number.isFinite(value) && value >= pixel.minimum && value <= pixel.maximum;
const point = (p) => coordinate(p?.x) && coordinate(p?.y);

async function draw({ shape, elementID, label, x, y, points }) {
  if (!shapes.includes(shape)) return fail("Choose a supported drawing shape.");
  if (!observed) return fail("Observe the window first. Observations expire after one minute of inactivity.");
  if (label !== undefined && (typeof label !== "string" || label.length > 80)) return fail("Use a label of 80 characters or fewer.");
  if (shape === "path") {
    if (!observed.image || !Array.isArray(points) || points.length < 2 || points.length > 128 || !points.every(point)) {
      return fail("Observe with image enabled, then supply 2 to 128 pixel points.");
    }
    return call("path", { label, points: points.map(({ x, y }) => ({ x, y })) });
  }
  if (elementID !== undefined) {
    if (!observed.ids.has(elementID)) return fail("Use a control ID from the latest observation.");
    return call(shape, { elementID, label });
  }
  if (!observed.image || !point({ x, y })) return fail("Use a control ID, or observe with image enabled and supply pixel coordinates.");
  return call(shape, { x, y, label });
}

async function respond({ method, params }) {
  switch (method) {
    case "initialize": {
      const requested = params?.protocolVersion;
      const protocolVersion = ["2024-11-05", "2025-03-26"].includes(requested) ? requested : "2025-06-18";
      return { protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "perry-draw", version: "1" } };
    }
    case "ping": return {};
    case "tools/list": return { tools };
    case "tools/call": {
      const args = params?.arguments ?? {};
      if (params?.name === "observe") return observe(args);
      if (params?.name === "draw") return draw(args);
      if (params?.name === "clear") return call("clear", {});
      throw { code: -32602, message: "Unknown drawing tool" };
    }
    default: throw { code: -32601, message: "Method not found" };
  }
}

for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  const reply = { jsonrpc: "2.0", id: null };
  try {
    const request = JSON.parse(line);
    if (!request || request.jsonrpc !== "2.0" || typeof request.method !== "string") throw { code: -32600, message: "Invalid request" };
    if (!("id" in request)) continue;
    reply.id = request.id;
    reply.result = await respond(request);
  } catch (error) {
    if (error instanceof SyntaxError && reply.id === null) reply.error = { code: -32700, message: "Parse error" };
    else if (Number.isInteger(error.code)) reply.error = error;
    else reply.error = { code: -32603, message: "Couldn’t read Perry’s response" };
  }
  console.log(JSON.stringify(reply));
}
disconnect();
