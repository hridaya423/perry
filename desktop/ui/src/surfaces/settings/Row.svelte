<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, detail, children }: { title: string; detail?: string | null; children?: Snippet } = $props();
</script>

<div class="row">
  <div class="text">
    <span class="t-body">{title}</span>
    {#if detail}<span class="t-secondary secondary-text">{detail}</span>{/if}
  </div>
  {#if children}<div class="accessory">{@render children()}</div>{/if}
</div>

<style>
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: var(--space-section) var(--space-panel); }
  .text { flex: 1 0 120px; min-width: 0; display: flex; flex-direction: column; gap: 2px; overflow-wrap: anywhere; }
  .accessory { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; max-width: 100%; min-width: 0; }
  .accessory :global(select), .accessory :global(input) { min-width: 0; max-width: 100%; }
</style>
