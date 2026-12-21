<script lang="ts">
  import type { TargetHint } from "../../contract.ts";
  import { dispatch } from "../../lib/bridge.svelte.ts";
  import { targetName } from "../../lib/applications.svelte.ts";
  import Icon from "../../components/Icon.svelte";

  let { target, disabled = false, choose }: {
    target: TargetHint | null;
    disabled?: boolean;
    choose: () => void;
  } = $props();
  const label = $derived(targetName(target) || (target ? "Selected window" : "Choose window"));
</script>

<div class="target" class:selected={target} class:disabled>
  <button class="choose rail" {disabled} title={target ? `Change window · ${label}` : "Choose a window for this conversation"} aria-haspopup="dialog" onclick={choose}>
    <Icon name="macwindow" size={12} />
    <span class="t-secondary">{label}</span>
  </button>
  {#if target}
    <button class="clear rail" {disabled} title="Remove window" aria-label="Remove window" onclick={() => dispatch({ type: "choose_target", target: null })}>
      <Icon name="xmark" size={10} />
    </button>
  {/if}
</div>

<style>
  .target { display: flex; align-items: center; min-width: 0; max-width: 100%; color: var(--text-secondary); border-radius: var(--radius-card); }
  .selected { background: color-mix(in srgb, var(--accent) 10%, transparent); color: var(--accent); }
  .disabled { opacity: 0.7; }
  button { display: flex; gap: 6px; align-items: center; border-radius: inherit; height: 28px; }
  .choose { padding: 0 10px; min-width: 0; }
  .selected .choose { padding-right: 4px; }
  .clear { flex: none; width: 28px; justify-content: center; }
  span { min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .choose :global(svg) { flex: none; }
</style>
