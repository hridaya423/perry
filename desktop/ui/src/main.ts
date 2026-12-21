/// <reference lib="dom" />
import { mount } from "svelte";
import App from "./App.svelte";
import { connect, SLICES } from "./lib/bridge.svelte.ts";

type Internals = { metadata?: { currentWindow?: { label?: string } } };
const internals = (globalThis as { __TAURI_INTERNALS__?: Internals }).__TAURI_INTERNALS__;
const kind = internals?.metadata?.currentWindow?.label ?? (location.hash.replace("#", "") || "notch");
document.documentElement.dataset.window = kind;
connect(SLICES).catch((error) => console.error("perry: the bridge did not connect", error));
mount(App, { target: document.getElementById("app")!, props: { window: kind } });
