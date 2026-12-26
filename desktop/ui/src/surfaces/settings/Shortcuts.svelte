<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { system } from "../../lib/platform.ts";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Card from "./Card.svelte";
  import Row from "./Row.svelte";

  const settings = $derived(app.state!.settings);
  const noPortal = $derived(settings.wayland && settings.permissions?.input_monitoring === false);
  const unheard = (role: string) => settings.wayland && role === "type";
  onMount(() => {
    dispatch({ type: "shortcut_recorders_shown" });
    return () => dispatch({ type: "shortcut_recorders_hidden" });
  });
</script>

{#if noPortal}
  <Card>
    <div class="line check t-secondary"><StatusMark kind="attention" /><span class="grow">Your desktop gives apps no global shortcuts, so these keys work only while Perry is in front. To open it, click the top of your screen or Perry’s {system === "windows" ? "tray" : "panel"} icon.</span></div>
  </Card>
{/if}
<Card title="Shortcuts">
  {#each settings.shortcuts as row (row.role)}
    <div class="recorder">
      <div class="line">
        <span class="t-row-title grow">{pcKeys(row.title)}</span>
        {#if unheard(row.role)}
          <span class="pill off t-keycap">Not on Wayland</span>
        {:else}
          <button class="pressable pill t-keycap" class:recording={row.recording} aria-pressed={row.recording} title={row.recording ? "Press the keys you want" : "Record a new shortcut"} aria-label="{pcKeys(row.title)} shortcut, {pcKeys(row.pill_text)}" onclick={() => dispatch({ type: "shortcut_record_toggle", role: row.role })}>{pcKeys(row.pill_text)}</button>
        {/if}
      </div>
      {#if unheard(row.role)}
        <div class="line t-secondary secondary-text">Wayland sends apps no double-tap. Open Perry and start typing instead.</div>
      {:else if row.notice}
        <div class="line t-secondary">
          <span class="caution grow">{pcKeys(row.notice)}</span>
          {#if row.conflict}
            <button class="pressable link" onclick={() => dispatch({ type: "shortcut_pick_another", role: row.role })}>Pick another</button>
            <button class="pressable link" onclick={() => dispatch({ type: "shortcut_use_anyway", role: row.role })}>Use anyway</button>
          {/if}
        </div>
      {/if}
      {#if row.presets.length && !unheard(row.role)}
        <div class="presets">
          {#each row.presets as preset}
            <button class="pill-chip preset t-meta" class:selected={preset.selected} onclick={() => dispatch({ type: "shortcut_choose_preset", role: row.role, gesture: preset.gesture })}>{pcKeys(preset.label)}</button>
          {/each}
          <button class="pill-chip preset t-meta" class:selected={row.custom_selected} onclick={() => dispatch({ type: "shortcut_record_toggle", role: row.role })}>Custom…</button>
        </div>
      {/if}
    </div>
  {/each}
</Card>
{#if settings.shortcut_error}
  <Card>
    <Row title={pcKeys(settings.shortcut_error)}><InkButton tier="secondary" size="small" label="OK" onclick={() => dispatch({ type: "shortcut_error_dismissed" })} /></Row>
  </Card>
{/if}

<style>
  .recorder { display: flex; flex-direction: column; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .line { display: flex; align-items: center; gap: 8px; }
  .check { padding: var(--space-section) var(--space-panel); min-height: 28px; }
  .grow { flex: 1; min-width: 0; }
  .pill { min-width: 120px; min-height: 30px; padding: 0 14px; border-radius: 999px; background: var(--chip); color: var(--text); box-shadow: inset 0 0 0 1.5px transparent; }
  .pill.off { display: inline-flex; align-items: center; justify-content: center; color: var(--text-secondary); background: transparent; box-shadow: inset 0 0 0 1px var(--separator); }
  .pill.recording { color: var(--text-secondary); box-shadow: inset 0 0 0 1.5px var(--accent); }
  .caution { color: var(--caution); }
  .link { color: var(--accent); min-height: 28px; display: inline-flex; align-items: center; }
  .presets { display: flex; flex-wrap: wrap; gap: 6px; }
  .preset { display: inline-flex; align-items: center; height: 24px; padding: 0 10px; border-radius: 999px; color: var(--text-secondary); white-space: nowrap; }
  .preset:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--accent); }
  .preset.selected, .preset.selected:hover, .preset.selected:active { background: var(--accent); color: var(--on-accent); opacity: 1; }
  @container (max-width: 375px) {
    .line { flex-wrap: wrap; }
    .grow { flex-basis: 100px; }
    .pill { min-width: 0; max-width: 100%; padding-inline: 10px; overflow-wrap: anywhere; }
  }
</style>
