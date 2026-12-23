<script lang="ts">
  import { glyphs } from "../lib/icons.ts";

  let { name, size = 13, weight = "medium" }: { name: string; size?: number; weight?: "regular" | "medium" | "semibold" } = $props();

  const glyph = $derived(glyphs[name] ?? glyphs["xmark"]);
  const stroke = $derived(weight === "semibold" ? 2.4 : weight === "medium" ? 2.1 : 1.8);
  const box = $derived(Math.round(size * 1.18));
</script>

<svg
  width={box}
  height={box}
  viewBox="0 0 24 24"
  aria-hidden="true"
  fill={glyph.filled ? "currentColor" : "none"}
  stroke={glyph.filled ? "none" : "currentColor"}
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
>
  {#each glyph.paths as d}<path {d} fill-rule="evenodd" />{/each}
  {#each glyph.circles ?? [] as [cx, cy, r]}<circle {cx} {cy} {r} />{/each}
  {#each glyph.rects ?? [] as [x, y, width, height, rx]}<rect {x} {y} {width} {height} {rx} />{/each}
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }
</style>
