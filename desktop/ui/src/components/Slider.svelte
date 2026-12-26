<script lang="ts">
  let { value, min, max, step, label, onchange }: { value: number; min: number; max: number; step: number; label: string; onchange?: (value: number) => void } = $props();
  const fraction = $derived(Math.min(Math.max((value - min) / (max - min), 0), 1));
</script>

<div class="slider" style="--f: {fraction}">
  <div class="track"><div class="fill"></div></div>
  <input type="range" {min} {max} {step} {value} aria-label={label} oninput={(event) => onchange?.(Number(event.currentTarget.value))} />
</div>

<style>
  .slider { position: relative; height: 20px; width: 100%; }
  .track { position: absolute; left: 0; right: 0; top: 8px; height: 4px; border-radius: 2px; background: color-mix(in srgb, var(--text) 14%, transparent); }
  .fill { height: 100%; border-radius: 2px; background: var(--accent); width: calc(8px + (100% - 16px) * var(--f)); }
  input { position: absolute; inset: 0; width: 100%; margin: 0; appearance: none; -webkit-appearance: none; background: transparent; outline: none; }
  input::-webkit-slider-thumb { -webkit-appearance: none; width: 16px; height: 16px; border-radius: 50%; background: var(--text); box-shadow: 0 0.5px 1.5px rgba(0, 0, 0, 0.3); }
  input::-moz-range-thumb { width: 16px; height: 16px; border-radius: 50%; background: var(--text); border: 0; }
  input:focus-visible::-moz-range-thumb { box-shadow: 0 0 0 1px var(--surface), 0 0 0 3px var(--accent); }
  input:focus-visible::-webkit-slider-thumb { box-shadow: 0 0 0 1px var(--surface), 0 0 0 3px var(--accent); }
</style>
