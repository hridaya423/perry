<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "../../components/Icon.svelte";

  let { title = "Advanced", children }: { title?: string; children: Snippet } = $props();
  let expanded = $state(false);
</script>

<section class="advanced">
  <button class="pressable toggle t-section secondary-text" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
    <span class="chevron" class:expanded><Icon name="chevron.right" size={10} /></span>{title}
  </button>
  {#if expanded}{@render children()}{/if}
</section>

<style>
  .advanced { display: flex; flex-direction: column; gap: 8px; }
  .toggle { display: flex; align-items: center; gap: 6px; min-height: 28px; padding-left: 4px; font-weight: 600; text-align: left; align-self: flex-start; }
  .chevron { display: inline-flex; transition: transform var(--snap); }
  .chevron.expanded { transform: rotate(90deg); }
</style>
