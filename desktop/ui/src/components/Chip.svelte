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
    background: rgba(255, 255, 255, 0.05);
    box-shadow: inset 0 0 0 1px var(--separator);
    font: 500 13px/1.25 var(--sans);
    color: var(--text-secondary);
    white-space: nowrap;
    transition: background-color var(--snap);
  }
  .icon-only { padding: 5px 7px; }
  .chip:hover { background: rgba(255, 255, 255, 0.11); }
  .chip:active { background: rgba(255, 255, 255, 0.15); }
  .chip:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--accent); }
  .destructive { color: var(--text-secondary); }
</style>
