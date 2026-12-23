import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { once } from "node:events";
import { chmodSync, mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { createInterface } from "node:readline";
import test from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("perry-draw.mjs", import.meta.url));

function client(t, env) {
  const child = spawn(process.execPath, [script], { env: { ...process.env, ...env } });
  t.after(() => child.kill());
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  let id = 0;
  const request = async (method, params) => {
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
    const reply = JSON.parse((await lines.next()).value);
    assert.equal(reply.id, id);
    return reply;
  };
  const call = async (name, args) => (await request("tools/call", { name, arguments: args })).result;
  return { child, request, call };
}

test("Claude config uses absolute paths and carries no token", () => {
  const config = JSON.parse(execFileSync(process.execPath, [script, "--config"]));
  assert.deepEqual(config.mcpServers["perry-draw"], { command: process.execPath, args: [script] });
});

test("discovery needs no worker and an unavailable app is recoverable", { timeout: 5000 }, async (t) => {
  const { request, call } = client(t, { PERRY_MCP_HELPER: join(script, "missing") });
  const handshake = (await request("initialize", { protocolVersion: "2025-03-26" })).result;
  assert.deepEqual(handshake.capabilities, { tools: {} });
  assert.equal(handshake.protocolVersion, "2025-03-26");
  const tools = (await request("tools/list")).result.tools;
  assert.deepEqual(tools.map((tool) => tool.name), ["observe", "draw", "clear"]);
  assert.deepEqual(tools[0].inputSchema.required, ["bundleID"]);
  assert.equal((await request("tools/call", { name: "ui.click" })).error.code, -32602);
  assert.equal((await call("draw", { shape: "ring", elementID: "e1" })).isError, true);
  assert.match((await call("observe", { windowTitle: "Draft" })).content[0].text, /bundleID/);
  assert.match((await call("observe", { bundleID: "editor" })).content[0].text, /Open Perry/);
  assert.deepEqual((await request("ping")).result, {});
});

test("the bundled perry-mcp forwards only observation and drawing calls", { timeout: 10000 }, async (t) => {
  const dir = mkdtempSync(join(process.cwd(), ".draw-"));
  const endpoint = process.platform === "win32" ? `\\\\.\\pipe\\perry-draw-${process.pid}` : join(dir, "test.sock");
  const calls = [];
  const image = { type: "image", data: "aGVsbG8=", mimeType: "image/png" };
  const elements = Array.from({ length: 65 }, (_, i) => ({
    id: `e${i}`, role: "button", label: i === 64 ? "Save" : "Tab", value: "omit this", x: 20, y: 40, w: 20, h: 20,
  }));
  const summary = { app: "editor", window: "Draft", onScreen: true, elements };
  const server = createServer((socket) => {
    createInterface({ input: socket }).on("line", (line) => {
      const { token, method, id, params } = JSON.parse(line);
      if (token) return assert.equal(token, "test");
      if (method === "notifications/initialized") return;
      let result = {};
      if (method === "tools/call") {
        calls.push(params);
        const content = params.name === "screen.observe"
          ? [{ type: "text", text: JSON.stringify(summary) }, image, { type: "text", text: "private context" }]
          : [{ type: "text", text: "done" }];
        result = { content, isError: false };
      }
      socket.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n");
    });
  });
  server.listen(endpoint);
  await once(server, "listening");
  t.after(() => { server.close(); rmSync(dir, { recursive: true, force: true }); });
  if (process.platform !== "win32") chmodSync(endpoint, 0o600);
  const { child, call } = client(t, { PERRY_MCP_SOCKET: endpoint, PERRY_MCP_TOKEN: "test" });
  const result = await call("observe", { bundleID: "editor", windowTitle: "Draft", filter: "savE" });
  assert.equal(result.isError, false, result.content[0].text);
  assert.equal(result.content.length, 1);
  assert.deepEqual(JSON.parse(result.content[0].text).controls, [{ id: "e64", role: "button", label: "Save" }]);
  assert.doesNotMatch(JSON.stringify(result), /omit this|private context|aGVsbG8/);
  assert.deepEqual(calls[0], { name: "screen.observe", arguments: { bundleID: "editor", windowTitle: "Draft" } });
  for (const args of [{ shape: "ui.click" }, { shape: "ring", elementID: "e1" }, { shape: "point", x: 1, y: 2 }]) {
    assert.equal((await call("draw", args)).isError, true);
  }
  assert.equal(calls.length, 1);
  assert.equal((await call("draw", { shape: "ring", elementID: "e64", duration: 800 })).isError, false);
  assert.deepEqual(calls[1], { name: "ring", arguments: { elementID: "e64" } });
  summary.complete = "no: the window's accessibility tree was cut short";
  const next = await call("observe", { bundleID: "editor", image: true });
  assert.equal(JSON.parse(next.content[0].text).incomplete, true);
  assert.equal(JSON.parse(next.content[0].text).controls.length, 60);
  assert.deepEqual(next.content[1], image);
  assert.equal((await call("draw", { shape: "ring", elementID: "e64" })).isError, true);
  const points = [{ x: 1, y: 2 }, { x: 3, y: 4 }];
  assert.equal((await call("draw", { shape: "path", points })).isError, false);
  assert.deepEqual(calls.at(-1), { name: "path", arguments: { points } });
  await call("clear", { name: "clipboard.read" });
  assert.deepEqual(calls.at(-1), { name: "clear", arguments: {} });
  child.stdin.end();
  assert.equal((await once(child, "exit"))[0], 0);
});
