/// <reference lib="deno.ns" />

const retired = [
  "Trust tier", "Read-back", "Cua", "agent runner", "Perrys", "Settings ›", "Settings →", "Watch & Learn",
  "Don’t allow", "Awaiting approval", "Approval needed", "Check needed", "Looks right", "Settings > Models",
];

function* sources(directory: URL): Generator<URL> {
  for (const entry of Deno.readDirSync(directory)) {
    const url = new URL(entry.name + (entry.isDirectory ? "/" : ""), directory);
    if (entry.isDirectory) yield* sources(url);
    else if (/\.(svelte|ts)$/.test(entry.name) && !/\.test\.ts$|^contract\.ts$/.test(entry.name)) yield url;
  }
}

const macOnly = /\bMac\b|\bnotch\b|\bNotch\b|\bFinder\b|\bKeychain\b|\bmenu bar\b|\bSystem Settings\b|engine event/;

export function copyHits(name: string, source: string): string[] {
  const hits: string[] = [];
  const texts = [...source.matchAll(/"((?:[^"\\\n]|\\.)*)"/g)].map((m) => m[1]);
  if (name.endsWith(".svelte")) {
    const markup = source.replace(/<script[\s\S]*?<\/script>|<style[\s\S]*?<\/style>/g, "");
    texts.push(...[...markup.matchAll(/>([^<>{}]+)</g)].map((m) => m[1].trim()).filter(Boolean));
    for (const m of markup.matchAll(/<button\b(?:=>|[^>])*?>([^<{]+)<\/button>/g)) {
      const title = m[1].trim();
      if (title.split(/\s+/).length > 3) hits.push(`${name} button title over three words: ${title}`);
    }
  }
  for (const text of texts) {
    const term = retired.find((t) => text.includes(t));
    if (term) hits.push(`${name} retired term ${term}: ${text}`);
    if (/[A-Za-z]'[A-Za-z]/.test(text)) hits.push(`${name} straight apostrophe: ${text}`);
    if (/\b(could not|cannot|will not)\b/i.test(text)) hits.push(`${name} stiff negation: ${text}`);
    if (text === "Allow") hits.push(`${name} Allow as a button title: ${text}`);
    if (name.endsWith(".svelte") && text.includes(" ") && macOnly.test(text)) hits.push(`${name} Mac wording: ${text}`);
    if (name.endsWith(".svelte") && /[⌃⌥⇧⌘]/.test(text)) hits.push(`${name} Mac key glyph: ${text}`);
  }
  return hits;
}

Deno.test("the UI copy follows Swift's CopyLintTests glossary", () => {
  const files = [...sources(new URL("./", import.meta.url))];
  const hits = files.flatMap((url) => copyHits(url.pathname, Deno.readTextFileSync(url)));
  if (files.length < 50) throw new Error(`only ${files.length} UI sources found`);
  if (hits.length) throw new Error("\n" + hits.join("\n"));
});

Deno.test("the copy lint catches each rule", () => {
  const sample = `<p>Don't wait</p><button onclick={() => go()}>Open the whole thing</button><script>const a = "Cannot save"; const b = "Allow"; const c = "Trust tier";</script>`;
  const reasons = copyHits("x.svelte", sample).map((hit) => hit.split(":")[0].replace("x.svelte ", ""));
  const want = ["button title over three words", "straight apostrophe", "stiff negation", "Allow as a button title", "retired term Trust tier"];
  for (const reason of want) if (!reasons.includes(reason)) throw new Error(`missed ${reason}: ${reasons.join(", ")}`);
});

Deno.test("the copy lint catches Mac leftovers", () => {
  const sample = `<p>Stored on this Mac</p><p>Click the notch</p><p>Press ⌘K</p><div class="notch"></div>`;
  const reasons = copyHits("x.svelte", sample).map((hit) => hit.split(":")[0].replace("x.svelte ", ""));
  if (reasons.join() !== "Mac wording,Mac wording,Mac key glyph") throw new Error(reasons.join(", "));
});
