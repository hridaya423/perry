<script lang="ts">
  import { appIcon } from "../lib/applications.svelte.ts";

  let { id, size = 16 }: { id: string | undefined; size?: number } = $props();
  const source = $derived(id ? appIcon(id) : null);
</script>

{#if source}
  <img class="icon" src={source} width={size} height={size} alt="" />
{:else}
  <span class="dot" style:width="{size}px" style:height="{size}px"></span>
{/if}

<style>
  .icon { flex: none; object-fit: contain; }
  .dot { flex: none; border-radius: 4px; background: var(--tint-blue); opacity: 0.8; }
</style>
