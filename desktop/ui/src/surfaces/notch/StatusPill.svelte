<script lang="ts">
  import { fade } from "svelte/transition";
  import type { StatusPill } from "../../contract.ts";
  import { dispatch } from "../../lib/bridge.svelte.ts";
  import { CAMERA_INSET } from "../../lib/notch.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import Icon from "../../components/Icon.svelte";

  let { pill, size = $bindable() }: { pill: StatusPill; size: { width: number; height: number } } = $props();
  let width = $state(0);
  let height = $state(0);
  $effect(() => {
    size = { width, height };
  });
</script>

<button
  out:fade={{ duration: 180 }}
  class="pressable pill t-meta"
  bind:clientWidth={width}
  bind:clientHeight={height}
  aria-label={pcKeys(pill.accessibility_label)}
  aria-live="polite"
  title={pill.line?.text ?? "Open Perry"}
  style:padding-top="{CAMERA_INSET + 7}px"
  onclick={() => dispatch(pill.line ? { type: "open_status_line", id: pill.line.id } : { type: "open_conversation" })}
>
  {#if pill.line}
    <span class="reply">{pill.line.text}</span>
  {:else if pill.listening_for_wake}
    <span class="accent"><Icon name="waveform" size={11} weight="semibold" /></span>
    <span>Listening for “Hey Perry”</span>
    {#if pill.is_recording || pill.count_label || pill.review_label}<span class="sep">·</span>{/if}
  {/if}
  {#if pill.is_recording}
    <span class="metric"><span class="dot"></span>Recording</span>
    {#if pill.count_label || pill.review_label}<span class="sep">·</span>{/if}
  {/if}
  {#if pill.count_label}
    <span class="metric"><Icon name="gearshape" size={11} weight="semibold" />{pill.count_label}</span>
    {#if pill.review_label}<span class="sep">·</span>{/if}
  {/if}
  {#if pill.review_label}
    <span class="metric"><Icon name="exclamationmark.triangle" size={11} weight="semibold" />{pill.review_label}</span>
  {/if}
</button>

<style>
  .pill {
    position: fixed;
    top: 0;
    left: 50%;
    transform: translateX(-50%);
    max-width: 100%;
    width: max-content;
    flex-wrap: wrap;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
    padding: 0 16px 9px;
    background: #000;
    color: var(--text);
    border-radius: 0 0 14px 14px;
    animation: in 0.18s var(--ease-out);
  }
  .pill:has(.reply) { max-width: 100%; width: max-content; flex-wrap: wrap; }
  .reply { max-width: 100%; overflow: hidden; text-overflow: ellipsis; }
  .metric { display: inline-flex; align-items: center; gap: 6px; }
  @media (max-width: 480px) {
    .reply { flex-basis: 100%; }
  }
  .pill.pill:not(:disabled):active { transform: translateX(-50%) scale(0.97); }
  .accent { color: var(--accent); display: inline-flex; }
  .sep { color: var(--text-secondary); }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--danger); }
  @keyframes in { from { opacity: 0; } }
</style>
