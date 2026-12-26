import type { LayoutMode } from "../contract.ts";

export const CAMERA_INSET = 24;
export const TOP_INSET = 12;
export const BOTTOM_INSET = 16;
export const CONTENT_INSET = 18;
export const PEEK_INSET = 24;
export const INTERACTION_BAR = 30;
export const SHADOW_PADDING = 48;
export const CLOSED = { width: 120, height: 24 };
export const SHAPE_CLOSED = { top: 6, bottom: 14 };
export const SHAPE_OPEN = { top: 18, bottom: 22 };

export function cap(windowWidth: number, windowHeight: number, reserveShadow = false) {
  const padding = reserveShadow ? SHADOW_PADDING : Math.min(SHADOW_PADDING, Math.max(8, (windowWidth - 480) / 2));
  return { width: windowWidth - padding * 2, height: windowHeight - SHADOW_PADDING };
}

export type Surface = LayoutMode["kind"];

export function drawn(surface: Surface, engine: LayoutMode, measured: { surface: Surface; height: number } | null): LayoutMode {
  if (surface === "workspace") return { kind: surface };
  const content = engine.kind === surface ? engine.content : null;
  return { kind: surface, content: content ?? (measured?.surface === surface ? measured.height : null) };
}

export type Workspace = "home" | "settings" | null;

export function size(mode: LayoutMode, measured: number | null, limit: { width: number; height: number }, workspace: Workspace = null) {
  const content = mode.kind === "workspace" ? null : (mode.content ?? measured);
  let width: number;
  let height: number;
  switch (mode.kind) {
    case "peek":
      width = 480;
      height = content === null ? 320 : Math.min(Math.max(CAMERA_INSET + TOP_INSET + content + BOTTOM_INSET, 120), 440);
      break;
    case "focused":
      width = 440;
      height = content === null ? 340 : Math.min(Math.max(CAMERA_INSET + INTERACTION_BAR + content + BOTTOM_INSET, 120), 340);
      break;
    case "onboarding":
      width = 560;
      height = content === null ? 520 : Math.max(CAMERA_INSET + content + BOTTOM_INSET, 120);
      break;
    case "workspace":
      if (workspace === "home") {
        width = 560;
        height = measured === null ? 200 : Math.max(CAMERA_INSET + measured, 120);
      } else if (workspace === "settings") {
        width = 620;
        height = measured === null ? 520 : Math.min(Math.max(CAMERA_INSET + measured, 220), 520);
      } else {
        width = 780;
        height = 520;
      }
      break;
  }
  return { width: Math.min(width, limit.width), height: Math.min(height, limit.height) };
}

export function shapePath(width: number, height: number, top: number, bottom: number, x = 0): string {
  const l = x;
  const r = x + width;
  return [
    `M${l} 0`,
    `Q${l + top} 0 ${l + top} ${top}`,
    `L${l + top} ${height - bottom}`,
    `Q${l + top} ${height} ${l + top + bottom} ${height}`,
    `L${r - top - bottom} ${height}`,
    `Q${r - top} ${height} ${r - top} ${height - bottom}`,
    `L${r - top} ${top}`,
    `Q${r - top} 0 ${r} 0Z`,
  ].join("");
}
