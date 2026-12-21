/// <reference types="svelte" />
/// <reference lib="dom" />
import type { AppState, ShellEvent, SliceId, Snapshot, StateUpdate, UiCommand } from "../contract.ts";
import { Mirror } from "../mirror.ts";

type Tauri = {
  core: { invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> };
  event: { listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void> };
};

const tauri = (globalThis as { __TAURI__?: Tauri }).__TAURI__;

export const SLICES: SliceId[] = [
  "session", "notch", "activity", "guide_controls", "routine_review", "talk", "overlay", "home",
  "background_tasks", "brain", "onboarding", "permission_guide", "connectors", "settings",
];

export const app = $state<{ state: AppState | null }>({ state: null });

export const notice = $state<{ text: string | null }>({ text: null });
let noticeTimer: ReturnType<typeof setTimeout> | undefined;

export function showNotice(text: string) {
  notice.text = text;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => (notice.text = null), 4000);
}

const uiHandlers = new Set<(command: UiCommand) => void>();

export function onUi(handler: (command: UiCommand) => void): () => void {
  uiHandlers.add(handler);
  return () => uiHandlers.delete(handler);
}

export function dispatch(event: ShellEvent): void {
  if (!tauri) {
    console.info("perry: event", event);
    return;
  }
  tauri.core.invoke("perry_dispatch", { event }).catch((error) => console.error("perry: dispatch failed", error));
}

export function invoke<T>(command: string, args: Record<string, unknown>): Promise<T> | undefined {
  return tauri?.core.invoke<T>(command, args);
}

export async function connect(slices: SliceId[]): Promise<void> {
  if (!tauri) {
    const name = new URLSearchParams(location.search).get("fixture") ?? "empty";
    app.state = await (await fetch(`fixtures/${name}.json`)).json();
    return;
  }
  const early: StateUpdate[] = [];
  let mirror: Mirror | null = null;
  await tauri.event.listen<StateUpdate>("perry:state", ({ payload }) => {
    if (mirror) mirror.apply(payload);
    else early.push(payload);
  });
  await tauri.event.listen<UiCommand>("perry:ui", ({ payload }) => uiHandlers.forEach((handler) => handler(payload)));
  await tauri.event.listen<string>("perry:notice", ({ payload }) => showNotice(payload));
  const snapshot = await tauri.core.invoke<Snapshot>("perry_snapshot", { slices });
  app.state = {} as AppState;
  mirror = new Mirror(app.state, snapshot);
  for (const update of early) mirror.apply(update);
}
