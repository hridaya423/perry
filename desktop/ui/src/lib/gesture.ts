import { system } from "./platform.ts";

const names: [string, string][] = [
  ["capsLock", "Caps Lock"],
  ["fn", "Fn"],
  ["control", "Ctrl"],
  ["rightOption", "Right Alt"],
  ["option", "Alt"],
  ["shift", "Shift"],
  ["command", system === "windows" ? "Win" : "Super"],
];

const keyNames: Record<number, string> = {
  49: "Space", 36: "Enter", 53: "Esc", 48: "Tab", 0: "A", 11: "B", 8: "C", 2: "D", 14: "E", 3: "F", 5: "G", 4: "H", 34: "I",
  38: "J", 40: "K", 37: "L", 46: "M", 45: "N", 31: "O", 35: "P", 12: "Q", 15: "R", 1: "S", 17: "T", 32: "U", 9: "V", 13: "W",
  7: "X", 16: "Y", 6: "Z", 29: "0", 18: "1", 19: "2", 20: "3", 21: "4", 23: "5", 22: "6", 26: "7", 28: "8", 25: "9",
};

type Parsed = { kind: "hold" | "doubleTap" | "chord"; modifiers: string; key: number | null };

function parse(raw: string): Parsed | null {
  const parts = raw.split(":").filter(Boolean);
  if (parts[0] === "chord" && parts.length === 3) return { kind: "chord", modifiers: parts[1], key: Number(parts[2]) };
  if ((parts[0] === "hold" || parts[0] === "doubleTap") && parts.length === 2) return { kind: parts[0], modifiers: parts[1], key: null };
  return null;
}

function modifierNames(token: string): string[] {
  const members = new Set(token.split("+"));
  return names
    .filter(([member]) => members.has(member) && !(member === "option" && members.has("rightOption")))
    .map(([, name]) => name);
}

export function keys(raw: string): string {
  const gesture = parse(raw);
  if (!gesture) return raw;
  const mods = modifierNames(gesture.modifiers);
  if (gesture.kind === "chord") return [...mods, keyNames[gesture.key ?? -1] ?? `Key ${gesture.key}`].join("+");
  return mods.join("+");
}

export function spoken(raw: string): string {
  const gesture = parse(raw);
  if (!gesture) return raw;
  switch (gesture.kind) {
    case "hold": return `Hold ${keys(raw)}`;
    case "doubleTap": return `Double-tap ${keys(raw)}`;
    case "chord": return `Press ${keys(raw)}`;
  }
}

const spelled: Record<string, string> = {
  "⌃": "Ctrl", "⌥": "Alt", "⇧": "Shift", "⌘": system === "windows" ? "Win" : "Super", "right ⌥": "Right Alt", "fn": "Fn", "Caps Lock": "Caps Lock",
  "Return": "Enter", "↩": "Enter", "⏎": "Enter", "⎋": "Esc", "⌫": "Backspace", "⇥": "Tab",
};
const modifier = String.raw`right ⌥|Caps Lock(?=right ⌥|fn|[⌃⌥⇧⌘])|\bfn(?=right ⌥|Space\b|[⌃⌥⇧⌘])|[⌃⌥⇧⌘]`;
const key = String.raw`Space|Return|Enter|Esc|Tab|Delete|Backspace|F\d{1,2}|[↩⏎⎋⌫⇥]|[A-Z0-9](?![a-z])|[,/;\[\]\\=-](?=$)`;
const glyphRun = new RegExp(`((?:${modifier})+)(${key})?`, "g");
const spokenFn = /^fn$|(?<=\b(?:[Hh]old|[Pp]ress|[Dd]ouble-tap) |2× |\+)fn\b|\bfn(?=\+)/g;

/** The engine names keys with the Mac's glyphs (`⌥⌘Space`); this reads them as PC keys (`Alt+Win+Space`). */
export function pcKeys(text: string): string {
  return text
    .replace(glyphRun, (_run: string, modifiers: string, last: string | undefined) => {
      const names = modifiers.match(/right ⌥|Caps Lock|fn|[⌃⌥⇧⌘]/g)!;
      return [...names, ...(last ? [last] : [])].map((name) => spelled[name] ?? name).join("+");
    })
    .replace(spokenFn, "Fn")
    .replace(/[↩⏎⎋⌫⇥]/g, (glyph) => spelled[glyph]);
}

/** The verb a hint puts before a keycap: "Hold", "Double-tap" or "Press". */
export function gestureVerb(raw: string): string {
  const kind = parse(raw)?.kind;
  return kind === "doubleTap" ? "Double-tap" : kind === "chord" ? "Press" : "Hold";
}
