/// <reference lib="deno.ns" />

Deno.test("index.html has no inline style or script, so Tauri adds no CSP hash that blocks Svelte's injected styles", () => {
  const page = Deno.readTextFileSync(new URL("../index.html", import.meta.url));
  if (/<style[\s>]/i.test(page)) throw new Error("index.html has an inline <style>");
  if (/<script(?![^>]*\bsrc=)[^>]*>/i.test(page)) throw new Error("index.html has an inline <script>");
});
