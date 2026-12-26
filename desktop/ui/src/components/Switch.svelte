<script lang="ts">
  import type { Snippet } from "svelte";

  let { on, disabled = false, label, onchange, children }: { on: boolean; disabled?: boolean; label?: string; onchange?: (on: boolean) => void; children?: Snippet } = $props();
</script>

<button class="switch" role="switch" aria-checked={on} aria-label={label} {disabled} onclick={() => onchange?.(!on)}>
  <span class="label">{@render children?.()}</span>
  <span class="track" class:on><span class="knob"></span></span>
</button>

<style>
  .switch { display: flex; align-items: center; gap: 12px; width: 100%; text-align: left; }
  .switch:disabled { opacity: 0.45; }
  .label { flex: 1; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .track {
    width: 32px;
    height: 18px;
    border-radius: 9px;
    background: color-mix(in srgb, var(--text) 14%, transparent);
    position: relative;
    flex: none;
    transition: background-color var(--glide);
  }
  .track.on { background: var(--accent); }
  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--text);
    box-shadow: 0 0.5px 1px rgba(0, 0, 0, 0.25);
    transition: transform var(--glide);
  }
  .on .knob { background: var(--on-accent); transform: translateX(14px); }
  .switch:focus-visible { outline: none; }
  .switch:focus-visible .track { box-shadow: 0 0 0 2px var(--canvas), 0 0 0 4px var(--accent); }
</style>
