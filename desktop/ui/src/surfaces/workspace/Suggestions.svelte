<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { modal } from "../../lib/dismiss.ts";
  import EmptyState from "../../components/EmptyState.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Switch from "../../components/Switch.svelte";
  import SymbolTile from "../../components/SymbolTile.svelte";

  const appState = $derived(app.state!);
  const enabled = $derived(appState.settings.preferences.suggestions_enabled);
  const suggestions = $derived(appState.home.suggestions);
  let editing = $state<{ id: string; title: string; body: string; source: string | null } | null>(null);
</script>

<div class="page scroll">
  <div class="intro">
    <div class="column">
      <div class="t-title">Morning suggestions</div>
      <div class="t-body secondary-text">Each morning Perry reads recent activity in your connected apps and suggests tasks. It doesn’t read your screen.</div>
    </div>
    <div class="toggle"><Switch label="Morning suggestions" on={enabled} onchange={(on) => dispatch({ type: "set_preference", key: "perry.suggestions.enabled", value: on })} /></div>
  </div>
  {#if !enabled}
    {@render card("example", "Reply to Maya about the launch date", "She asked in Slack yesterday and the thread is still open.", null, true)}
  {:else if suggestions.length === 0}
    <div class="empty"><EmptyState title="Nothing yet today" message="New suggestions show up here after Perry’s morning check." /></div>
  {:else}
    {#each suggestions as suggestion (suggestion.id)}
      {@render card(suggestion.id, suggestion.title, suggestion.body, suggestion.source_service_name, false)}
    {/each}
  {/if}
</div>

{#snippet card(id: string, title: string, body: string, source: string | null, example: boolean)}
  <div class="card">
    <div class="source"><SymbolTile icon="lightbulb.fill" tint="var(--tint-peach)" size={20} /><span class="t-secondary secondary-text">{example ? "Example" : source ? `From ${source}` : "Suggestion"}</span></div>
    <div class="t-row-title">{title}</div>
    <div class="t-body secondary-text">{body}</div>
    {#if !example}
      <div class="actions t-body">
        <button class="pressable act" onclick={() => dispatch({ type: "suggestion_act", id })}>Do it</button>
        <button class="pressable" onclick={() => (editing = { id, title, body, source })}>Adjust</button>
        <button class="pressable secondary-text" onclick={() => dispatch({ type: "suggestion_dismiss", id })}>Dismiss</button>
      </div>
    {/if}
  </div>
{/snippet}

{#if editing}
  <div class="sheet">
    <div class="editor" role="dialog" aria-modal="true" aria-label="Adjust suggestion" use:modal={() => (editing = null)}>
      <div class="t-title">Adjust suggestion</div>
      <div class="t-row-title">{editing.title}</div>
      {#if editing.source}<div class="secondary-text">From {editing.source}</div>{/if}
      <textarea class="t-body" aria-label="Suggestion" bind:value={editing.body}></textarea>
      <div class="t-body secondary-text">Saving changes the suggestion. Choose Do it when you’re ready to run it.</div>
      <div class="buttons">
        <InkButton tier="secondary" size="small" label="Cancel" onclick={() => (editing = null)} />
        <InkButton size="small" label="Save" onclick={() => { dispatch({ type: "suggestion_adjust", id: editing!.id, body: editing!.body }); editing = null; }} />
      </div>
    </div>
  </div>
{/if}

<style>
  .page { flex: 1; min-height: 0; padding: 20px; display: flex; flex-direction: column; gap: 10px; }
  .intro { display: flex; gap: 14px; padding: 16px; border-radius: var(--radius-card); background: var(--surface); margin-bottom: 6px; }
  .column { flex: 1; display: flex; flex-direction: column; gap: 4px; }
  .toggle { width: 32px; }
  .empty { padding-top: 48px; display: flex; }
  .card { display: flex; flex-direction: column; gap: 6px; padding: 16px; border-radius: var(--radius-card); background: var(--surface); }
  .source { display: flex; align-items: center; gap: 8px; }
  .actions { display: flex; gap: 16px; padding-top: 6px; }
  .act { color: var(--accent); font-weight: 600; }
  .sheet { position: absolute; inset: 0; display: grid; place-items: center; background: rgba(0, 0, 0, 0.4); z-index: 6; }
  .editor { width: 420px; max-width: calc(100% - 48px); max-height: calc(100% - 32px); overflow-y: auto; padding: 24px; border-radius: var(--radius-card); background: var(--canvas); box-shadow: 0 0 0 1px var(--separator); display: flex; flex-direction: column; gap: 16px; }
  textarea { min-height: 120px; padding: 8px; border-radius: 8px; background: var(--surface); border: 1px solid var(--separator); user-select: text; -webkit-user-select: text; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; }
</style>
