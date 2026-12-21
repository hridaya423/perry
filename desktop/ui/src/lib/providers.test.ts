/// <reference lib="deno.ns" />

import { byteSize, chatGptModels, customAgent, percentDone, knownAgents, presets, realtimeProtocols, realtimeProviders, safeEndpoint, signInLabel } from "./providers.ts";

const crates = new URL("../../../crates/perry-brain/src/", import.meta.url);

Deno.test("the API key services match perry-brain's ProviderPreset::all", async () => {
  const source = await Deno.readTextFile(new URL("providers/provider_preset.rs", crates));
  const catalog = await Deno.readTextFile(new URL("brain_model_defaults.rs", crates));
  const defaults = new Map([...catalog.matchAll(/entry!\((\w+), \w+, \w+, "([^"]+)", "([^"]+)"\)/g)].map((m) => [m[1], { fast: m[2], deep: m[3] }]));
  const rust = [...source.matchAll(/(cloud|local)\(\s*"([^"]+)",\s*"([^"]+)",\s*(?:Wire::\w+,\s*)?"([^"]+)"(?:,\s*(None|Some\(catalog::(\w+)\(\)\)))?/g)].map((m) => {
    const suggested = m[6] ? defaults.get(m[6]) : undefined;
    return { id: m[2], name: m[3], base_url: m[4], key_required: m[1] === "cloud", deep: suggested?.deep ?? "", fast: suggested?.fast ?? "" };
  });
  rust.push({ id: "custom", name: "Custom OpenAI-compatible", base_url: null as unknown as string, key_required: false, deep: "", fast: "" });
  const want = JSON.stringify(rust);
  const got = JSON.stringify(presets);
  if (rust.length < 10 || got !== want) throw new Error(`UI presets drifted from Rust:\nRust ${want}\nUI   ${got}`);
});

Deno.test("an endpoint is HTTPS, or plain HTTP only to this machine", () => {
  const cases: [string, string | null][] = [
    ["https://api.example.com/v1/", "https://api.example.com/v1"],
    ["http://127.0.0.1:11434", "http://127.0.0.1:11434"],
    ["http://localhost:1234/", "http://localhost:1234"],
    ["http://api.example.com", null],
    ["ftp://example.com", null],
    ["not a url", null],
  ];
  for (const [text, want] of cases) {
    const got = safeEndpoint(text);
    if (got !== want) throw new Error(`${text}: ${got}, not ${want}`);
  }
});

Deno.test("the coding agents match perry-brain's AcpAgent::known", async () => {
  const source = await Deno.readTextFile(new URL("providers/acp_agent.rs", crates));
  const known = source.slice(source.indexOf("pub fn known()"), source.indexOf(".collect()", source.indexOf("pub fn known()")));
  const rust = [...known.matchAll(/\("([^"]+)", "([^"]+)", "([^"]+)", "([^"]+)"\)/g)].map((m) => ({ id: m[1], name: m[2], command: m[3], arguments: [m[4]], environment: {} }));
  const want = JSON.stringify(rust);
  const got = JSON.stringify(knownAgents);
  if (rust.length < 4 || got !== want) throw new Error(`UI agents drifted from Rust:\nRust ${want}\nUI   ${got}`);
});

Deno.test("a custom agent command splits into program and arguments", () => {
  const got = JSON.stringify([customAgent("", "  /opt/agent  acp --quiet "), customAgent("Mine", "agent"), customAgent("x", "  ")]);
  const want = JSON.stringify([
    { id: "custom", name: "/opt/agent", command: "/opt/agent", arguments: ["acp", "--quiet"], environment: {} },
    { id: "custom", name: "Mine", command: "agent", arguments: [], environment: {} },
    null,
  ]);
  if (got !== want) throw new Error(`${got}\nnot ${want}`);
});

Deno.test("the realtime voice providers match perry-voice's RealtimeProvider::new", async () => {
  const voice = new URL("../../../crates/perry-voice/src/realtime/", import.meta.url);
  const source = await Deno.readTextFile(new URL("provider.rs", voice));
  const models = await Deno.readTextFile(new URL("models.rs", voice));
  const openai = models.match(/OPENAI_MODEL: &str = "([^"]+)"/)![1];
  const rust = [...source.matchAll(/name: "([^"]+)",[\s\S]*?model: ([^,]+),[\s\S]*?voices: &\[([^\]]*)\],[\s\S]*?cost_note: "([^"]+)"/g)].map((m) => ({
    name: m[1],
    model: m[2].includes("OPENAI_MODEL") ? openai : m[2].replace(/"/g, ""),
    voices: [...m[3].matchAll(/"([^"]+)"/g)].map((v) => v[1]),
    cost: m[4],
  }));
  const ids = [...source.matchAll(/Self::\w+ => "(\w+)",/g)].map((m) => m[1]).slice(0, 3);
  const want = JSON.stringify(rust.map((entry, index) => ({ id: ids[index], ...entry })));
  const got = JSON.stringify(realtimeProviders.map(({ id, name, model, voices, cost }) => ({ id, name, model, voices, cost })));
  if (rust.length !== 3 || got !== want) throw new Error(`UI realtime providers drifted from Rust:\nRust ${want}\nUI   ${got}`);
  const modes = await Deno.readTextFile(new URL("models.rs", voice));
  const titles = [...modes.slice(modes.indexOf("pub fn title")).matchAll(/Self::\w+ => "([^"]+)",/g)].map((m) => m[1]).slice(0, 5);
  const raws = [...modes.slice(modes.indexOf("pub fn raw_value")).matchAll(/Self::\w+ => "([^"]+)",/g)].map((m) => m[1]).slice(0, 5);
  const protocols = JSON.stringify(raws.map((id, index) => ({ id, title: titles[index] })));
  if (JSON.stringify(realtimeProtocols) !== protocols) throw new Error(`UI protocols drifted:\nRust ${protocols}\nUI   ${JSON.stringify(realtimeProtocols)}`);
});

Deno.test("the ChatGPT models are perry-brain's Codex fast and deep defaults", async () => {
  const catalog = await Deno.readTextFile(new URL("brain_model_defaults.rs", crates));
  const codex = catalog.match(/entry!\(codex, \w+, \w+, "([^"]+)", "([^"]+)"\)/);
  const want = JSON.stringify([null, codex?.[1], codex?.[2]]);
  const got = JSON.stringify(chatGptModels.map((option) => option.id));
  if (!codex || got !== want) throw new Error(`ChatGPT models drifted: Rust ${want}, UI ${got}`);
});

Deno.test("the sign-in button shows the Codex download until the sign-in page opens", () => {
  const cases: [Parameters<typeof signInLabel>[0], string][] = [
    [{ kind: "downloading", received: 0, total: 0 }, "Downloading…"],
    [{ kind: "downloading", received: 42_500_000, total: 85_000_000 }, "Downloading, 50%…"],
    [{ kind: "downloading", received: 84_999_999, total: 85_000_000 }, "Downloading, 99%…"],
    [{ kind: "unpacking" }, "Unpacking…"],
    [{ kind: "starting" }, "Starting ChatGPT…"],
    [null, "Waiting for sign-in…"],
  ];
  for (const [download, want] of cases) {
    const got = signInLabel(download);
    if (got !== want) throw new Error(`${JSON.stringify(download)}: ${got}, want ${want}`);
  }
});

Deno.test("download sizes and percentages stay readable at their edges", () => {
  const sizes: [number, string][] = [[0, "0 KB"], [999_400, "999 KB"], [999_600, "1 MB"], [85_000_000, "85 MB"], [999_600_000, "1.00 GB"], [5_230_000_000, "5.23 GB"]];
  for (const [count, want] of sizes) if (byteSize(count) !== want) throw new Error(`${count}: ${byteSize(count)}, not ${want}`);
  const done: [number, number, number | null][] = [[0, 0, null], [999, 1000, 99], [1000, 1000, 100], [1100, 1000, 100]];
  for (const [received, total, want] of done) if (percentDone(received, total) !== want) throw new Error(`${received}/${total}: ${percentDone(received, total)}`);
});
