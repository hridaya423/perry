<script lang="ts">
  import { app, dispatch, showNotice } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Dialog from "../settings/Dialog.svelte";

  let { expanded = false }: { expanded?: boolean } = $props();
  const home = $derived(app.state!.home);
  let opened = $state(false);
  let copied = $state<string | null>(null);
  let discarding = $state<string | null>(null);
  const shown = $derived(expanded || opened);

  async function copy(id: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = id;
    } catch {
      showNotice("I couldn’t copy that. Select the text and press Ctrl+C.");
    }
  }
</script>

{#if home.unsaved_inputs.length}
  <section class="unsaved" aria-label="Messages not saved">
    {#if !expanded}
      <button class="pressable toggle t-secondary secondary-text" aria-expanded={opened} onclick={() => (opened = !opened)}>
        <StatusMark kind="attention" /> {opened ? "Hide unsaved messages" : `Messages not saved (${home.unsaved_inputs.length})`}
      </button>
    {/if}
    {#if shown}
      <div class="panel">
        <div class="t-row-title">Messages not saved</div>
        <div class="t-secondary secondary-text">Keep Perry open or copy your text. Saving again won’t send it.</div>
        <div class="list scroll">
          {#each home.unsaved_inputs as input (input.request.id)}
            {@const id = input.request.id}
            {@const saving = home.saving_inputs.includes(id)}
            <div class="item">
              <div class="t-body text">{input.request.text}</div>
              <div class="t-secondary secondary-text">{pcKeys(input.error)}</div>
              <div class="row">
                <InkButton tier="secondary" size="small" label={saving ? "Saving…" : "Save again"} disabled={saving} onclick={() => dispatch({ type: "retry_input_save", input: id })} />
                <InkButton tier="secondary" size="small" label={copied === id ? "Copied" : "Copy"} onclick={() => copy(id, input.request.text)} />
                <span class="grow"></span>
                <InkButton tier="secondary" size="small" destructiveText label="Discard…" disabled={saving} onclick={() => (discarding = id)} />
              </div>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  </section>
{/if}

{#if discarding}
  <Dialog
    title="Discard this unsaved message?"
    message="This text hasn’t been saved. You won’t be able to recover it from Perry."
    actions={[{ title: "Discard", destructive: true, onclick: () => dispatch({ type: "discard_unsaved_input", input: discarding! }) }]}
    onclose={() => (discarding = null)}
  />
{/if}

<style>
  .unsaved { display: flex; flex-direction: column; align-items: center; gap: 8px; width: 100%; }
  .toggle { display: inline-flex; align-items: center; gap: 6px; min-height: 28px; }
  .panel { width: 100%; max-width: 500px; display: flex; flex-direction: column; gap: 8px; padding: 14px; border-radius: var(--radius-card); background: var(--surface); }
  .list { max-height: 160px; display: flex; flex-direction: column; gap: 14px; }
  .item { display: flex; flex-direction: column; gap: 6px; }
  .text { white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; -webkit-user-select: text; }
  .row { display: flex; gap: 8px; }
  .grow { flex: 1; }
</style>
