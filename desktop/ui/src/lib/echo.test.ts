/// <reference lib="deno.ns" />

import { Echoes } from "./echo.ts";

function typeWithLag(text: string, lag: number) {
  const echoes = new Echoes();
  let field = "";
  const inFlight: string[] = [];
  const seen: string[] = [];
  for (const key of text) {
    field += key;
    echoes.typed(field);
    inFlight.push(field);
    if (inFlight.length > lag) {
      const echo = inFlight.shift()!;
      if (!echoes.isEcho(echo)) field = echo;
    }
    seen.push(field);
  }
  for (const echo of inFlight) if (!echoes.isEcho(echo)) field = echo;
  return { field, seen };
}

Deno.test("typing faster than the state echo keeps every key", () => {
  const text = "mark the page in the browser as done";
  for (const lag of [0, 1, 2, 5, 12]) {
    const { field, seen } = typeWithLag(text, lag);
    if (field !== text) throw new Error(`lag ${lag}: field ended as ${JSON.stringify(field)}`);
    seen.forEach((value, index) => {
      if (value !== text.slice(0, index + 1)) throw new Error(`lag ${lag}: after key ${index} the field read ${JSON.stringify(value)}`);
    });
  }
});

Deno.test("a change the engine makes replaces the field", () => {
  const echoes = new Echoes();
  echoes.typed("h");
  echoes.typed("hi");
  if (!echoes.isEcho("h")) throw new Error("h is an echo");
  if (echoes.isEcho("")) throw new Error("the cleared draft after send is the engine's change");
});

Deno.test("retyping the same text after an engine change is still an echo", () => {
  const echoes = new Echoes();
  echoes.typed("a");
  if (echoes.isEcho("dropped file ")) throw new Error("engine text is not an echo");
  echoes.typed("a");
  if (!echoes.isEcho("a")) throw new Error("a is an echo of the new typing");
});
