<script lang="ts">
  import type { Snippet } from "svelte";

  let { leading, primary, trailing }: { leading?: Snippet; primary?: Snippet; trailing?: Snippet } = $props();
</script>

<div class="footer">
  <div class="side lead">{#if leading}{@render leading()}{/if}</div>
  {#if primary}{@render primary()}{/if}
  <div class="side trail">{#if trailing}{@render trailing()}{/if}</div>
</div>

<style>
  .footer { display: flex; align-items: center; justify-content: center; gap: 8px; height: 40px; padding-bottom: 4px; }
  .side { width: 128px; display: flex; gap: 2px; }
  .lead { justify-content: flex-end; }
  .trail { justify-content: flex-start; }
  .footer :global(.link) { padding: 6px 10px; font-size: 13px; font-weight: 500; border-radius: 999px; }
  .footer :global(.link:focus-visible) { outline-offset: -2px; }
  @media (max-width: 545px) {
    .footer { flex-wrap: wrap; height: auto; gap: 4px; }
    .footer :global(.primary) { order: -1; width: 100%; }
    .side { width: auto; }
  }
</style>
