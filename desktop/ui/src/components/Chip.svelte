<script lang="ts">
  import Icon from "./Icon.svelte";

  let {
    icon,
    label,
    iconOnly = false,
    destructive = false,
    onclick,
    ...rest
  }: { icon?: string; label: string; iconOnly?: boolean; destructive?: boolean; onclick?: (event: MouseEvent) => void; [key: string]: unknown } = $props();
</script>

<button class="chip" class:icon-only={iconOnly} class:destructive {onclick} title={iconOnly ? label : undefined} aria-label={label} {...rest}>
  {#if icon}<Icon name={icon} size={11} />{/if}
  {#if !iconOnly}<span>{label}</span>{/if}
</button>

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 5px 9px;
    border-radius: 999px;
    background: var(--veil-hover);
    box-shadow: inset 0 0 0 1px var(--separator);
    font: 500 13px/1.25 var(--sans);
    color: var(--text-secondary);
    white-space: nowrap;
    transition: background-color var(--snap);
  }
  .icon-only { padding: 5px 7px; }
  .chip:hover { background: color-mix(in srgb, var(--text) 11%, transparent); }
  .chip:active { background: color-mix(in srgb, var(--text) 15%, transparent); }
  .chip:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--accent); }
  .destructive { color: var(--text-secondary); }
</style>
