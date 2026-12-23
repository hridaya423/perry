/// <reference lib="deno.ns" />

import { cap, drawn, size } from "./notch.ts";

const screen = { width: 1376, height: 540 };

function sized(...args: Parameters<typeof drawn>) {
  const { width, height } = size(drawn(...args), null, screen);
  return `${width}x${height}`;
}

Deno.test("the workspace keeps its own size when the engine still reports onboarding or a focused card", () => {
  const cases: [string, string][] = [
    [sized("workspace", { kind: "onboarding", content: 256 }, { surface: "onboarding", height: 256 }), "780x520"],
    [sized("workspace", { kind: "focused", content: 86 }, { surface: "focused", height: 86 }), "780x520"],
    [sized("workspace", { kind: "peek", content: 40 }, null), "780x520"],
  ];
  for (const [got, want] of cases) if (got !== want) throw new Error(`workspace sized ${got}, not ${want}`);
});

Deno.test("a surface uses only a height measured for that surface", () => {
  const card = sized("focused", { kind: "workspace" }, { surface: "peek", height: 40 });
  if (card !== "440x340") throw new Error(`a focused card took the peek height: ${card}`);
  const measured = sized("focused", { kind: "workspace" }, { surface: "focused", height: 85 });
  if (measured !== "440x155") throw new Error(`a focused card ignored its own height: ${measured}`);
  const engine = sized("onboarding", { kind: "onboarding", content: 300 }, { surface: "onboarding", height: 100 });
  if (engine !== "560x340") throw new Error(`onboarding ignored the engine's height: ${engine}`);
});

Deno.test("small displays give the workspace room before reserving its full shadow", () => {
  for (const [width, expected] of [[320, 304], [390, 374], [540, 480], [704, 608], [1440, 780]]) {
    const actual = size({ kind: "workspace" }, null, cap(width, 680));
    if (actual.width !== expected || actual.height !== 520) throw new Error(`${width}: ${JSON.stringify(actual)}`);
  }
});
