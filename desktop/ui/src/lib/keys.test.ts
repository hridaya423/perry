/// <reference lib="dom" />
/// <reference lib="deno.ns" />

import { isSubmit, onControl } from "./keys.ts";

const enter = { key: "Enter", shiftKey: false, repeat: false, isComposing: false, keyCode: 13 };

Deno.test("only a plain first press of Enter submits", () => {
  if (!isSubmit(enter)) throw new Error("a plain Enter did not submit");
  const refused = { shift: { shiftKey: true }, held: { repeat: true }, composing: { isComposing: true }, webview: { keyCode: 229 }, space: { key: " " } };
  for (const [name, change] of Object.entries(refused)) if (isSubmit({ ...enter, ...change })) throw new Error(`${name} submitted`);
});

Deno.test("Enter on a focused control belongs to the control", () => {
  const element = (matches: boolean) => ({ closest: () => (matches ? {} : null) }) as unknown as EventTarget;
  if (!onControl(element(true))) throw new Error("a button was not a control");
  if (onControl(element(false)) || onControl(null)) throw new Error("the page counted as a control");
});
