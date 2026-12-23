/// <reference lib="dom" />
/// <reference lib="deno.ns" />

import { gestureVerb, pcKeys } from "./gesture.ts";

Deno.test("the engine's Mac key glyphs read as PC keys", () => {
  const cases: [string, string][] = [
    ["⌃⌥", "Ctrl+Alt"],
    ["Hold right ⌥", "Hold Right Alt"],
    ["2× ⌃", "2× Ctrl"],
    ["Hold ⌥⌘Space", "Hold Alt+Super+Space"],
    ["Press ⌃⌘O", "Press Ctrl+Super+O"],
    ["⇧⌘W is already a shortcut in most apps.", "Shift+Super+W is already a shortcut in most apps."],
    ["Double-tap Caps Lock", "Double-tap Caps Lock"],
    ["⌘Delete", "Super+Delete"],
    ["⌥⌘F12", "Alt+Super+F12"],
    ["⌘,", "Super+,"],
    ["Hold ⌃⌥, then speak.", "Hold Ctrl+Alt, then speak."],
    ["Hold ⌃⌥.", "Hold Ctrl+Alt."],
    ["fn⌃⌥", "Fn+Ctrl+Alt"],
    ["Caps Lock⌃Space", "Caps Lock+Ctrl+Space"],
    ["fn", "Fn"],
    ["Hold fn", "Hold Fn"],
    ["2× fn", "2× Fn"],
    ["Press ⎋ twice, then ↩.", "Press Esc twice, then Enter."],
    ["⌘↩", "Super+Enter"],
    ["fn main() { run(fn) }", "fn main() { run(fn) }"],
    ["Rename the fn keyword", "Rename the fn keyword"],
  ];
  for (const [glyphs, named] of cases) {
    if (pcKeys(glyphs) !== named) throw new Error(`${glyphs} read as ${pcKeys(glyphs)}, not ${named}`);
  }
});

Deno.test("a hint names how the gesture is made", () => {
  const cases = { "hold:control+option": "Hold", "doubleTap:control": "Double-tap", "chord:command:49": "Press", "": "Hold" };
  for (const [raw, want] of Object.entries(cases)) if (gestureVerb(raw) !== want) throw new Error(`${raw}: ${gestureVerb(raw)}, not ${want}`);
});
