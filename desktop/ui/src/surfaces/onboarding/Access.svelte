<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { permissions } from "../../lib/permissions.ts";
  import Icon from "../../components/Icon.svelte";
  import Character from "../../components/Character.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Beat from "./Beat.svelte";
  import Footer from "./Footer.svelte";
  import Primary from "./Primary.svelte";

  const rows = $derived(permissions(app.state!.onboarding.permissions, app.state!.settings.wayland));
  const granted = $derived(rows.every((row) => row.granted || row.unavailable));
  const icons: Record<string, string> = { screenRecording: "rectangle.dashed", accessibility: "cursorarrow.rays", microphone: "mic.fill", inputMonitoring: "keyboard" };
  onMount(() => {
    dispatch({ type: "onb_refresh_permissions" });
  });
</script>

<Beat title="App access">
  {#snippet art()}
    <svg width="74" height="45" viewBox="0 0 92 56" aria-hidden="true">
      <rect class="draw" pathLength="1" x=".75" y=".75" width="76.5" height="44.5" rx="8" stroke="var(--text-secondary)" stroke-width="1.5" fill="var(--surface)" />
      <g class="fade" fill="var(--text-tertiary)">
        <rect x="10" y="11" width="30" height="3" rx="1.5" />
        <rect x="10" y="18" width="20" height="3" rx="1.5" />
        <rect x="42" y="26" width="26" height="12" rx="6" fill={granted ? "var(--success)" : "var(--primary)"} />
      </g>
      <g transform="translate(52.8 30.4)"><Character size={26} fold={1} /></g>
    </svg>
  {/snippet}
  {#snippet detail()}
    <div class="rows">
      {#each rows as row (row.pane)}
        <div class="row">
          <span class="lead"><Icon name={icons[row.pane] ?? "lock.fill"} size={13} weight="semibold" /></span>
          <span class="text"><span class="name">{row.name}</span><span class="t-secondary secondary-text">{row.why}</span></span>
          {#if row.granted}<span class="granted t-chip"><StatusMark kind="ok" />On</span>{:else if row.unavailable}<span class="t-secondary secondary-text unavailable">{row.unavailable}</span>{:else}<InkButton size="small" label="Turn on" aria-label={`Turn on ${row.name}`} onclick={() => dispatch({ type: "onb_grant", pane: row.pane })} />{/if}
        </div>
      {/each}
    </div>
  {/snippet}
  {#snippet actions()}
    <Footer>
      {#snippet primary()}
        {#if granted}
          <Primary title="Continue" onclick={() => dispatch({ type: "onb_skip" })} />
        {:else}
          <button class="link link-text" onclick={() => dispatch({ type: "onb_skip" })}>Not now</button>
        {/if}
      {/snippet}
    </Footer>
  {/snippet}
</Beat>

<style>
  .draw { stroke-dasharray: 1; animation: draw 0.9s cubic-bezier(0.65, 0, 0.35, 1) both; }
  .fade { animation: fade 0.9s cubic-bezier(0.65, 0, 0.35, 1) both; }
  @keyframes draw { from { stroke-dashoffset: 1; opacity: 0; } 2% { opacity: 1; } to { stroke-dashoffset: 0; opacity: 1; } }
  @keyframes fade { from { opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .draw, .fade { animation: none; } }
  .rows { display: flex; flex-direction: column; gap: 8px; text-align: left; }
  .row { display: flex; align-items: center; gap: 12px; min-height: 48px; padding: 6px 14px; border-radius: var(--radius-card); background: color-mix(in srgb, var(--surface) 55%, transparent); box-shadow: inset 0 0 0 1px var(--separator); }
  .lead { width: 28px; height: 28px; border-radius: 8px; background: color-mix(in srgb, var(--text-secondary) 18%, transparent); display: grid; place-items: center; color: var(--text-secondary); flex: none; }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .name { font: 500 14px/1.3 var(--sans); }
  .granted { display: inline-flex; align-items: center; gap: 5px; color: var(--success); flex: none; }
  .unavailable { flex: none; max-width: 140px; text-align: right; }
  @media (max-width: 470px) {
    .lead { display: none; }
    .rows { gap: 6px; }
    .row { gap: 8px; padding: 5px 10px; }
    .unavailable { max-width: 35%; }
  }
</style>
