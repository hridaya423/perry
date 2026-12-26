<script lang="ts">
  import type { Snippet } from "svelte";

  let { children }: { children: Snippet } = $props();
</script>

<div class="scroll outer"><div class="column">{@render children()}</div></div>

<style>
  .outer { flex: 1; min-height: 0; }
  .column { max-width: 560px; margin: 0 auto; padding: 20px 24px; display: flex; flex-direction: column; gap: 24px; }
  .column :global(.t-body) { line-height: 16px; }
  .column :global(.t-secondary), .column :global(.t-code) { line-height: 15px; }
  .column :global(.t-section), .column :global(.t-meta) { line-height: 13px; }
  .column :global(.t-row-title) { line-height: 17px; }
  .column :global(.t-title) { line-height: 18px; }
  @container (max-width: 375px) {
    .column { padding: 16px 12px; gap: 18px; --space-panel: 12px; }
  }
</style>
