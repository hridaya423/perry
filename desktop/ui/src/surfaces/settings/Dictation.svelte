<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import type { Snippet } from "svelte";
  import Advanced from "./Advanced.svelte";
  import Toggle from "./Toggle.svelte";
  import Card from "./Card.svelte";
  import Row from "./Row.svelte";

  let { children }: { children: Snippet } = $props();
  const appState = $derived(app.state!);
  const preferences = $derived(appState.settings.preferences);
  const replacements = $derived(appState.settings.replacements);
  let spoken = $state("");
  let replacement = $state("");
  const ready = $derived(spoken.trim() !== "" && replacement.trim() !== "");

  function add() {
    if (!ready) return;
    dispatch({ type: "add_replacement", spoken: spoken.trim(), replacement: replacement.trim() });
    spoken = replacement = "";
  }
  const languages = [
    ["automatic", "Automatic"], ["en", "English"], ["es", "Spanish"], ["fr", "French"], ["de", "German"], ["it", "Italian"],
    ["pt", "Portuguese"], ["nl", "Dutch"], ["ja", "Japanese"], ["zh", "Chinese"], ["ko", "Korean"], ["hi", "Hindi"],
  ];
</script>

<Card title="Listening">
  <Toggle title="Say “hey Perry” to wake" detail="Listens on this PC for the phrase and keeps no transcript." on={preferences.wake_word_enabled} key="perry.wakeWord.enabled" />
  <Row title="Language">
    <select class="t-body popup" aria-label="Language" value={preferences.dictation_language} onchange={(event) => dispatch({ type: "set_preference", key: "perry.dictation.language", value: event.currentTarget.value })}>
      {#each languages as [code, name]}<option value={code}>{name}</option>{/each}
    </select>
  </Row>
</Card>
<Advanced>
  <Card title="Replacements" footer="When you say the first phrase, Perry types the second.">
    {#each replacements as entry (entry.spoken)}
      <div class="entry t-body">
        <span>{entry.spoken}</span>
        <span class="secondary-text arrow"><Icon name="arrow.right" size={11} /></span>
        <span class="replacement">{entry.replacement}</span>
        <InkButton tier="secondary" size="small" label="Remove" aria-label="Remove replacement for {entry.spoken}" onclick={() => dispatch({ type: "remove_replacement", spoken: entry.spoken })} />
      </div>
    {/each}
    <form class="add" onsubmit={(event) => { event.preventDefault(); add(); }}>
      <input class="t-body text-field" placeholder="When you say" aria-label="Spoken phrase" bind:value={spoken} />
      <input class="t-body text-field" placeholder="Type" aria-label="Replacement phrase" bind:value={replacement} />
      <InkButton tier="secondary" size="small" label="Add" type="submit" disabled={!ready} />
    </form>
  </Card>

  {@render children()}
</Advanced>
<style>
  .add { display: flex; align-items: center; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .add input { flex: 1; min-width: 0; }
  .entry { display: flex; align-items: center; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .arrow { display: inline-flex; }
  .replacement { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
