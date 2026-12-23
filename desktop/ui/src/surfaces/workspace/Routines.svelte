<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import AppIcon from "../../components/AppIcon.svelte";
  import EmptyState from "../../components/EmptyState.svelte";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Dialog from "../settings/Dialog.svelte";

  const routines = $derived(app.state!.home.routines);
  let chosen = $state<string | null>(null);
  let deleting = $state<string | null>(null);
  const routine = $derived(routines.find((entry) => entry.id === chosen) ?? routines[0] ?? null);
  const appName = (id: string) => id.split(/[\\/]/).at(-1)!.replace(/\.(exe|desktop)$/i, "").split(".").at(-1)!;
</script>

{#if !routine}
  <div class="empty">
    <EmptyState title="Teach Perry a routine" message="Show Perry once. You check every step before it’s saved." action="Record a routine" onaction={() => dispatch({ type: "routine_toggle_recording" })} />
  </div>
{:else}
  <div class="split">
    <div class="list scroll">
      {#each routines as entry (entry.id)}
        <button class="rail item t-body" class:selected={entry.id === routine.id} onclick={() => (chosen = entry.id)}>
          <span class="app"><AppIcon id={entry.app_bundle_ids[0]} /></span>{entry.name}
        </button>
      {/each}
    </div>
    <div class="divider"></div>
    <div class="detail scroll">
      <div class="title-block">
        <div class="t-heading">{routine.name}</div>
        <div class="meta t-body secondary-text">
          {#if routine.app_bundle_ids.length}<AppIcon id={routine.app_bundle_ids[0]} />{/if}
          {[routine.app_bundle_ids.map(appName).join(", "), `${routine.step_summaries.length} ${routine.step_summaries.length === 1 ? "step" : "steps"}`].filter(Boolean).join(" · ")}
        </div>
      </div>
      <div class="steps">
        {#each routine.step_summaries as summary, index}
          <div class="step"><span class="number t-section">{index + 1}</span><span class="t-body">{summary}</span></div>
        {/each}
      </div>
      <div class="t-secondary secondary-text">Perry checks the current app before each step.</div>
      <div class="actions">
        <InkButton size="small" icon="play.fill" label="Run now" onclick={() => dispatch({ type: "routine_run_library", id: routine.id })} />
        <button class="pressable delete t-body" onclick={() => (deleting = routine.id)}><Icon name="trash" size={13} /> Delete…</button>
      </div>
    </div>
  </div>
{/if}

{#if deleting}
  <Dialog
    title="Delete this routine?"
    message="I’ll delete the saved routine from this PC."
    actions={[{ title: "Delete routine", destructive: true, onclick: () => dispatch({ type: "routine_remove", id: deleting! }) }]}
    onclose={() => (deleting = null)}
  />
{/if}

<style>
  .empty { flex: 1; display: flex; }
  .split { flex: 1; min-height: 0; display: flex; }
  .list { width: 160px; flex: none; padding: 12px; display: flex; flex-direction: column; gap: 4px; }
  .item { display: flex; align-items: flex-start; gap: 8px; padding: 8px 10px; border-radius: var(--radius-control); text-align: left; }
  .item.selected, .item.selected:hover, .item.selected:active { background: var(--surface); }
  .app { display: flex; margin-top: 1px; }
  .meta { display: flex; align-items: center; gap: 6px; }
  .divider { width: 1px; background: var(--separator); }
  .detail { flex: 1; padding: 20px; display: flex; flex-direction: column; gap: 16px; }
  .title-block { display: flex; flex-direction: column; gap: 6px; }
  .steps { display: flex; flex-direction: column; gap: 10px; }
  .step { display: flex; align-items: baseline; gap: 10px; }
  .number { width: 20px; height: 20px; flex: none; border-radius: 50%; background: var(--surface); display: grid; place-items: center; color: var(--text-secondary); }
  .actions { display: flex; align-items: center; gap: 14px; padding-top: 4px; }
  .delete { display: inline-flex; align-items: center; gap: 6px; color: var(--text-secondary); }
</style>
