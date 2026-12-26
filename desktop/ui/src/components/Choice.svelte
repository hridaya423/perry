<script lang="ts">
  import Icon from "./Icon.svelte";

  let { label, isDefault = false, onclick }: { label: string; isDefault?: boolean; onclick?: () => void } = $props();
</script>

<button class="choice" class:default={isDefault} {onclick}>
  <span class="label">{label}</span>
  {#if isDefault}<span class="return"><Icon name="return" size={11} /></span>{/if}
</button>

<style>
  .choice {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 40px;
    padding: 10px 14px;
    border-radius: var(--radius-control);
    background: var(--veil-hover);
    box-shadow: inset 0 0 0 1px var(--separator);
    font: 400 13px/1.35 var(--sans);
    color: var(--text);
    text-align: left;
    transition: background-color var(--snap);
  }
  .default { box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 50%, transparent); }
  .choice:hover { background: color-mix(in srgb, var(--text) 9%, transparent); }
  .choice:active { background: color-mix(in srgb, var(--text) 12%, transparent); }
  .choice:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--accent); }
  .label { flex: 1; }
  .return { opacity: 0.55; }
</style>
