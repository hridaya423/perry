<script lang="ts">
  import { byteSize, percentDone } from "../lib/providers.ts";

  let { received, total, label = "Downloading" }: { received: number; total: number; label?: string } = $props();
  const done = $derived(percentDone(received, total));
</script>

<div class="download">
  <div class="bar" role="progressbar" aria-label={label} aria-valuemin="0" aria-valuemax="100" aria-valuenow={done ?? undefined}>
    <div class="fill" class:unknown={done === null} style:width={done === null ? undefined : `${(Math.min(received, total) / total) * 100}%`}></div>
  </div>
  <div class="line t-secondary secondary-text">
    <span>{done === null ? "Starting download…" : `${byteSize(received)} of ${byteSize(total)}`}</span>
    {#if done !== null}<span>{done}%</span>{/if}
  </div>
</div>

<style>
  .download { width: 100%; display: flex; flex-direction: column; gap: 6px; font-variant-numeric: tabular-nums; text-align: left; }
  .bar { height: 4px; border-radius: 2px; background: color-mix(in srgb, var(--text) 14%, transparent); overflow: hidden; }
  .fill { height: 100%; border-radius: 2px; background: var(--accent); transition: width var(--panel-state); }
  .unknown { width: 30%; animation: sweep 1.2s var(--ease-in-out) infinite alternate; }
  .line { display: flex; justify-content: space-between; gap: 8px; white-space: nowrap; }
  @keyframes sweep { from { transform: translateX(0); } to { transform: translateX(233%); } }
</style>
