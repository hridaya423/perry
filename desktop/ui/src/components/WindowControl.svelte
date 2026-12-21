<script lang="ts">
  import Icon from "./Icon.svelte";

  let { icon, label, onclick, ...rest }: { icon: string; label: string; onclick?: (event: MouseEvent) => void; [key: string]: unknown } = $props();
</script>

<button class="control" title={label} aria-label={label} {onclick} {...rest}><Icon name={icon} size={13} /></button>

<style>
  .control {
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    border-radius: var(--radius-control);
    color: var(--icon);
    flex: none;
    transition: background-color var(--snap);
  }
  .control:hover { background: rgba(255, 255, 255, 0.05); }
  .control:active { background: rgba(255, 255, 255, 0.1); }
  .control:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--accent); }
</style>
