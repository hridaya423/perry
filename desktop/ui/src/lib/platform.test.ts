/// <reference lib="dom" />
/// <reference lib="deno.ns" />

import { isAbsoluteFolder } from "./platform.ts";

Deno.test("a typed work folder must be an absolute path on this system", () => {
  const cases: [string, "windows" | "linux", boolean][] = [
    ["/home/sam/Projects", "linux", true],
    ["Projects", "linux", false],
    ["~/Projects", "linux", false],
    ["C:\\Users\\sam", "windows", true],
    ["d:/work", "windows", true],
    ["\\\\server\\share", "windows", true],
    ["Users\\sam", "windows", false],
    ["/home/sam", "windows", false],
  ];
  for (const [path, on, want] of cases) if (isAbsoluteFolder(path, on) !== want) throw new Error(`${on} ${path}: not ${want}`);
});
