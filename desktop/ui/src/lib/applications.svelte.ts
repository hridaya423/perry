/// <reference types="svelte" />
import type { TargetHint } from "../contract.ts";
import { invoke } from "./bridge.svelte.ts";

const names = $state<Record<string, string>>({});
const pending = new Set<string>();

export function applicationName(hint: TargetHint): string | null {
  const key = `${hint.process_id ?? ""}|${hint.bundle_id ?? ""}`;
  if (key in names) return names[key];
  if (!pending.has(key)) {
    pending.add(key);
    queueMicrotask(() => {
      invoke<string | null>("perry_application_name", { processId: hint.process_id, bundleId: hint.bundle_id })
        ?.then((name) => (names[key] = name ?? ""))
        .catch(() => (names[key] = ""))
        .finally(() => pending.delete(key));
    });
  }
  return null;
}

export function targetName(hint: TargetHint | null | undefined): string | null {
  if (!hint) return null;
  return hint.window_title || applicationName(hint) || null;
}

const icons = $state<Record<string, string>>({});

const loading = new Set<string>();

export function appIcon(id: string): string | null {
  if (id in icons) return icons[id] || null;
  if (!loading.has(id)) {
    loading.add(id);
    queueMicrotask(() => {
      invoke<[string, number[]] | null>("perry_app_icon", { id })
        ?.then((icon) => (icons[id] = icon ? `data:${icon[0]};base64,${btoa(String.fromCharCode(...icon[1]))}` : ""))
        .catch(() => (icons[id] = ""))
        .finally(() => loading.delete(id));
    });
  }
  return null;
}
