/// <reference lib="deno.ns" />

import { formatAnswer } from "./markdown.ts";

Deno.test("inline examples stay literal while surrounding prose is formatted", () => {
  const html = formatAnswer("Use `**literal**` and `[Docs](https://example.com)` as **text**.");
  if (html !== "Use <code>**literal**</code> and <code>[Docs](https://example.com)</code> as <strong>text</strong>.") throw new Error(html);
});

Deno.test("link destinations keep underscores and escaped query strings", () => {
  const html = formatAnswer("[**Docs**](https://example.com/__file__/a?a=1&b=2)");
  if (html !== '<a href="https://example.com/__file__/a?a=1&amp;b=2" target="_blank" rel="noreferrer"><strong>Docs</strong></a>') throw new Error(html);
});

Deno.test("formatting can span code and links without changing their contents", () => {
  const html = formatAnswer("**Use `x__y__` in [Docs](https://example.com)** <0>");
  if (html !== '<strong>Use <code>x__y__</code> in <a href="https://example.com" target="_blank" rel="noreferrer">Docs</a></strong> &lt;0&gt;') throw new Error(html);
});

Deno.test("prose, code and link labels all escape markup", () => {
  const html = formatAnswer('<img src=x> `<b>` [<i>](https://example.com/") [local](file:///tmp)');
  if (/<img|<b>|<i>|href="file|href="https:\/\/example.com\/""/.test(html) || !html.includes("&lt;b&gt;")) throw new Error(html);
});
