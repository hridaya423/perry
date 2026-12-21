<script lang="ts">
  import { app, dispatch, showNotice } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Card from "./Card.svelte";
  import Dialog from "./Dialog.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";
  import Toggle from "./Toggle.svelte";

  const memory = $derived(app.state!.settings.memory);
  let copied = $state(false);
  let pasted = $state("");
  let confirming = $state(false);
  const saved: Record<string, string> = {};

  async function copyRequest() {
    try {
      await navigator.clipboard.writeText(memory.import_request);
      copied = true;
    } catch {
      showNotice("I couldn’t copy that. Type the question into ChatGPT or Claude.");
    }
  }

  function save(field: string, value: string) {
    if (saved[field] === value) return;
    saved[field] = value;
    dispatch({ type: "set_profile_field", field, value });
  }
</script>

<Scroll>
  <Card title="Keep notes" footer="Stored on this PC, never synced.">
    <Toggle title="Remember between conversations" on={memory.enabled} onchange={(enabled) => dispatch({ type: "set_memory_enabled", enabled })} />
    {#each memory.categories as row (row.category)}
      <Toggle title={row.title} on={row.enabled} disabled={!memory.enabled} onchange={(enabled) => dispatch({ type: "set_memory_category", category: row.category, enabled })} />
    {/each}
  </Card>
  <Card title="Profile" footer="Perry reads this before every answer.">
    {#each memory.profile as entry (entry.field)}
      <label class="field">
        <span class="t-body secondary-text name">{entry.field}</span>
        <input
          class="t-body"
          placeholder="Not set"
          value={entry.value}
          onkeydown={(event) => event.key === "Enter" && save(entry.field, event.currentTarget.value)}
          onblur={(event) => save(entry.field, event.currentTarget.value)}
        />
      </label>
    {/each}
  </Card>
  <Card title="What Perry remembers">
    {#if memory.records.length === 0}
      <p class="t-body secondary-text empty">{memory.enabled ? "Nothing yet. Perry adds notes as you use it." : "Nothing. Memory is off."}</p>
    {:else}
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
  </Card>
  <Card title="Bring notes from ChatGPT or Claude" footer={memory.import_result ? pcKeys(memory.import_result) : null}>
    <Row title={`Ask: “${memory.import_request}”`}>
      <InkButton tier="secondary" size="small" label={copied ? "Copied" : "Copy"} onclick={copyRequest} />
    </Row>
    <div class="paste"><textarea class="t-body" placeholder="Paste the answer" aria-label="Paste the answer" bind:value={pasted}></textarea></div>
    <Row title="Add to memory" detail="Perry keeps the facts about you and drops the rest.">
      <InkButton
        tier="secondary"
        size="small"
        label={memory.importing ? "Reading…" : "Add notes"}
        disabled={memory.importing || !memory.can_import || !pasted.trim()}
        onclick={() => dispatch({ type: "import_memory_notes", text: pasted })}
      />
    </Row>
  </Card>
  <Card>
    <Row title="Erase memory" detail="Every note above and your profile. Settings, history and connections stay.">
      <InkButton tier="secondary" size="small" destructiveText label="Erase all…" disabled={memory.records.length === 0 && !memory.enabled} onclick={() => (confirming = true)} />
    </Row>
  </Card>
</Scroll>

{#if memory.error}
  <Dialog title="Perry couldn’t save that setting" message={memory.error} cancelTitle="Close" onclose={() => dispatch({ type: "dismiss_memory_error" })} />
{:else if confirming}
  <Dialog
    title="Erase memory?"
    message="I’ll forget every note and your profile. This can’t be undone."
    actions={[{ title: "Erase memory", destructive: true, onclick: () => dispatch({ type: "erase_memory" }) }]}
    onclose={() => (confirming = false)}
  />
{/if}

<style>
  .field { display: flex; align-items: center; gap: 12px; padding: var(--space-section) var(--space-panel); }
  .name { width: 110px; flex: none; }
  .field:focus-within { border-radius: var(--radius-control); box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--accent) 70%, transparent); }
  .field input { flex: 1; min-width: 0; background: none; border: none; outline: none; color: var(--text); user-select: text; -webkit-user-select: text; }
  .empty { margin: 0; padding: var(--space-section) var(--space-panel); }
  .record { display: flex; align-items: center; gap: 10px; padding: var(--space-section) var(--space-panel); }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .forget { width: 28px; height: 28px; display: grid; place-items: center; color: var(--icon); }
  .paste { padding: var(--space-section) var(--space-panel); }
  textarea { display: block; width: 100%; height: 64px; padding: 0 5px; background: none; border: 0; color: var(--text); user-select: text; -webkit-user-select: text; }
</style>
