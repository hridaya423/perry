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
  .row { display: flex; align-items: center; gap: 12px; padding: var(--space-section) var(--space-panel); }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; overflow-wrap: anywhere; }
  .accessory { display: flex; align-items: center; gap: 8px; flex: none; }
</style>
