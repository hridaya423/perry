<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  let {
    tier = "primary",
    size = "regular",
    disabled = false,
    destructiveText = false,
    full = false,
    icon,
    label,
    onclick,
    children,
    ...rest
  }: {
    tier?: "primary" | "secondary" | "destructive";
    size?: "small" | "regular" | "large";
    disabled?: boolean;
    destructiveText?: boolean;
    full?: boolean;
    icon?: string;
    label?: string;
    onclick?: () => void;
    children?: Snippet;
    [key: string]: unknown;
  } = $props();
</script>

<button class="ink {tier} {size}" class:full class:danger-text={destructiveText} {disabled} {onclick} {...rest}>
  {#if icon}<Icon name={icon} size={size === "large" ? 15 : 13} />{/if}
  {#if label}{label}{/if}
  {@render children?.()}
</button>

<style>
  .ink {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    border-radius: 999px;
    font: 600 13px/1.25 var(--sans);
    max-width: 100%;
    overflow-wrap: anywhere;
    padding: 8px 16px;
    position: relative;
    transition: opacity var(--snap), transform var(--snap), background-color var(--snap), box-shadow var(--snap);
  }
  .small { padding: 6px 14px; }
  .large { padding: 11px 24px; font-size: 15px; }
  .full { width: 100%; }
  .primary { background: var(--primary); color: var(--on-primary); }
  .secondary { background: var(--chip); color: var(--text); box-shadow: inset 0 0 0 1px var(--separator); }
  .destructive { background: var(--danger); color: var(--on-primary); }
  .danger-text { color: var(--danger); }
  .ink::after {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: currentColor;
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--snap);
  }
  .ink:not(:disabled):hover::after { opacity: 0.06; }
  .ink:not(:disabled):active { opacity: 0.85; transform: scale(0.97); }
  .primary:disabled { background: var(--chip); color: var(--text-tertiary); }
  .secondary:disabled, .destructive:disabled { opacity: 0.45; }
</style>
