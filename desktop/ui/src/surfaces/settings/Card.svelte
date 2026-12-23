<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, footer, children }: { title?: string; footer?: string | null; children: Snippet } = $props();
</script>

<section class="card-block">
  {#if title}<h3 class="t-section secondary-text">{title}</h3>{/if}
  <div class="card">{@render children()}</div>
  {#if footer}<p class="t-secondary secondary-text footer">{footer}</p>{/if}
</section>

<style>
  .card-block { display: flex; flex-direction: column; gap: 8px; }
  h3 { margin: 0; padding-left: 4px; font-weight: 600; }
  .card { display: flex; flex-direction: column; padding: 4px 0; border-radius: var(--radius-card); background: var(--surface); box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.05); }
  .card > :global(* + *) { border-top: 1px solid transparent; border-image: linear-gradient(to right, transparent var(--space-panel), var(--separator) var(--space-panel)) 1; }
  .footer { margin: 0; padding: 0 4px; }
</style>
