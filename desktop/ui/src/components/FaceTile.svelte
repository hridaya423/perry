<script lang="ts">
  import type { Face } from "../lib/character.ts";
  import Character from "./Character.svelte";

  let { tint = "var(--accent)", face = "open", size = 38 }: { tint?: string; face?: Face; size?: number } = $props();
</script>

<span class="tile" style="--tint: {tint}; width: {size}px; height: {size}px; border-radius: {size * 0.29}px">
  <Character size={size * 0.63} {face} {tint} />
</span>

<style>
  .tile {
    display: grid;
    place-items: center;
    flex: none;
    background: color-mix(in srgb, var(--tint) 16%, transparent);
  }
</style>
