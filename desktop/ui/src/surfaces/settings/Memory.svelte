<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Card from "./Card.svelte";
  import Dialog from "./Dialog.svelte";
  import Row from "./Row.svelte";
  import Toggle from "./Toggle.svelte";

  const memory = $derived(app.state!.settings.memory);
  const count = $derived(memory.records.length);
  let showingNotes = $state(false);
  let confirming = $state(false);
</script>

<Card title="Memory" footer="Stored on this PC, never synced.">
  <Toggle title="Remember between conversations" on={memory.enabled} onchange={(enabled) => dispatch({ type: "set_memory_enabled", enabled })} />
  {#each memory.categories as row (row.category)}
    <Toggle title={row.title} on={row.enabled} disabled={!memory.enabled} onchange={(enabled) => dispatch({ type: "set_memory_category", category: row.category, enabled })} />
  {/each}
  {#if count > 0}
    <Row title={count === 1 ? "1 note" : `${count} notes`}>
      <InkButton tier="secondary" size="small" label={showingNotes ? "Hide" : "Show"} aria-expanded={showingNotes} onclick={() => (showingNotes = !showingNotes)} />
    </Row>
    {#if showingNotes}
      {#each memory.records as record, index (record.id)}
        <div class="record">
          <div class="text">
            <span class="t-body">{record.summary}</span>
            <span class="t-secondary secondary-text">{memory.record_notes[index] ?? ""}</span>
          </div>
          <button class="pressable forget" title="Forget this" aria-label="Forget: {record.summary}" onclick={() => dispatch({ type: "forget_memory", id: record.id })}><Icon name="xmark" size={11} /></button>
        </div>
      {/each}
    {/if}
  {/if}
  <Row title="Forget everything" detail="Forget your notes and profile. Keep settings and history.">
    <InkButton tier="secondary" size="small" destructiveText label="Forget everything…" onclick={() => (confirming = true)} />
  </Row>
</Card>

{#if memory.error}
  <Dialog title="Perry couldn’t save that setting" message={memory.error} cancelTitle="Close" onclose={() => dispatch({ type: "dismiss_memory_error" })} />
{:else if confirming}
  <Dialog
    title="Forget everything?"
    message="I’ll forget every note and your profile. This can’t be undone."
    actions={[{ title: "Forget everything", destructive: true, onclick: () => dispatch({ type: "erase_memory" }) }]}
    onclose={() => (confirming = false)}
  />
{/if}

<style>
  .record { display: flex; align-items: center; gap: 10px; padding: var(--space-section) var(--space-panel); }
  .text { flex: 1; min-width: 0; overflow-wrap: anywhere; display: flex; flex-direction: column; gap: 2px; }
  .forget { width: 28px; height: 28px; display: grid; place-items: center; color: var(--icon); }
</style>
