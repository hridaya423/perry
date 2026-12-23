<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { permissions } from "../../lib/permissions.ts";
  import { system } from "../../lib/platform.ts";
  import Icon from "../../components/Icon.svelte";
  import Character from "../../components/Character.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Beat from "./Beat.svelte";
  import Footer from "./Footer.svelte";
  import Primary from "./Primary.svelte";

  const rows = $derived(permissions(app.state!.onboarding.permissions, app.state!.settings.wayland));
  const granted = $derived(rows.every((row) => row.granted || row.unavailable));
  const needed = $derived(rows.filter((row) => !row.unavailable));
  const title = $derived(
    needed.length === 1 ? "I need one permission." : `I need ${["", "one", "two", "three", "four"][needed.length]} permissions.`,
  );
  const message = system === "linux" ? undefined : "Windows asks once. I’ll show you where.";
  const icons: Record<string, string> = { screenRecording: "rectangle.dashed", accessibility: "cursorarrow.rays", microphone: "mic.fill", inputMonitoring: "keyboard" };
  onMount(() => {
    dispatch({ type: "onb_refresh_permissions" });
    dispatch({ type: "onb_introduce_access" });
  });
</script>

<Beat {title} {message}>
  {#snippet art()}
    <svg class="sketch" class:lit={granted} width="95" height="46" viewBox="0 0 290 140" overflow="visible" aria-hidden="true">
      <rect class="draw" pathLength="1" x="30" y="14" width="210" height="112" rx="4" stroke-width="2.2" />
      <path class="draw soft" pathLength="1" d="M31 34L239 34" stroke-width="1.6" />
      {#each [0, 1, 2] as index}<circle class="fade" cx={44 + index * 11} cy="24" r="2.8" stroke-width="1.4" />{/each}
      <path class="draw faint" pathLength="1" d="M48 54L130 53" stroke-width="3" />
      <path class="draw faint" pathLength="1" d="M48 68L168 67.5" stroke-width="3" />
      <path class="draw faint" pathLength="1" d="M48 82L110 82.5" stroke-width="3" />
      <rect class="fade strong" x="184" y="97" width="46" height="18" rx="9" stroke-width="1.6" />
      <ellipse class="draw mark" pathLength="1" cx="208" cy="107" rx="32" ry="17" stroke-width="2.6" />
      <g transform="translate(228 112)"><Character size={40} face={granted ? "happy" : "focused"} gaze={[-0.7, -0.4]} /></g>
    </svg>
  {/snippet}
  {#snippet detail()}
    <div class="rows">
      {#each rows as row (row.pane)}
        <div class="row">
          <span class="lead"><Icon name={icons[row.pane] ?? "lock.fill"} size={13} weight="semibold" /></span>
          <span class="text"><span class="name">{row.name}</span><span class="t-secondary secondary-text">{row.access}</span></span>
          {#if row.granted}<span class="granted t-chip"><StatusMark kind="ok" />On</span>{:else if row.unavailable}<span class="t-secondary secondary-text unavailable">{row.unavailable}</span>{:else}<InkButton size="small" label="Turn on" onclick={() => dispatch({ type: "onb_grant", pane: row.pane })} />{/if}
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
  .sketch { fill: none; stroke: var(--text); stroke-linecap: round; stroke-linejoin: round; }
  .sketch .soft { stroke-opacity: 0.5; }
  .sketch .faint { stroke-opacity: 0.35; }
  .sketch .strong { stroke-opacity: 0.8; }
  .sketch .fade { stroke-opacity: 0.55; }
  .sketch .strong.fade { stroke-opacity: 0.8; }
  .sketch .mark { stroke: var(--accent); stroke-opacity: 0.85; transition: stroke-opacity var(--panel-state); }
  .sketch.lit .mark { stroke-opacity: 1; }
  .draw { stroke-dasharray: 1; animation: draw 0.9s cubic-bezier(0.65, 0, 0.35, 1) both; }
  .mark.draw { animation-duration: 0.5625s; animation-delay: 0.3375s; }
  .fade { animation: fade 0.9s cubic-bezier(0.65, 0, 0.35, 1) both; }
  @keyframes draw { from { stroke-dashoffset: 1; opacity: 0; } 2% { opacity: 1; } to { stroke-dashoffset: 0; opacity: 1; } }
  @keyframes fade { from { opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .draw, .fade { animation: none; } }
  .rows { display: flex; flex-direction: column; gap: 8px; text-align: left; }
  .row { display: flex; align-items: center; gap: 12px; min-height: 48px; padding: 6px 14px; border-radius: var(--radius-card); background: color-mix(in srgb, var(--surface) 55%, transparent); box-shadow: inset 0 0 0 1px var(--separator); }
  .lead { width: 28px; height: 28px; border-radius: 50%; background: color-mix(in srgb, var(--icon) 18%, transparent); display: grid; place-items: center; color: var(--icon); flex: none; }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .name { font: 500 14px/1.3 var(--sans); }
  .granted { display: inline-flex; align-items: center; gap: 5px; color: var(--success); flex: none; }
  .unavailable { flex: none; max-width: 140px; text-align: right; }
</style>
