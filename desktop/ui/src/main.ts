/// <reference lib="dom" />
import { mount } from "svelte";
import App from "./App.svelte";

type Internals = { metadata?: { currentWindow?: { label?: string } } };
const internals = (globalThis as { __TAURI_INTERNALS__?: Internals }).__TAURI_INTERNALS__;
const kind = internals?.metadata?.currentWindow?.label ?? (location.hash.replace("#", "") || "notch");
document.documentElement.dataset.window = kind;
mount(App, { target: document.getElementById("app")!, props: { window: kind } });
