<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Card from "./Card.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";

  const state = $derived(app.state!);
  const preferences = $derived(state.settings.preferences);
  const meter = $derived(state.settings.mic_meter);
  const replacements = $derived(state.settings.replacements);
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

<Scroll>
  <Card title="Input" footer={meter.problem ? pcKeys(meter.problem) : null}>
    <Row title="Microphone" detail="Perry listens on your system’s default microphone.">
      <span class="t-body secondary-text">Automatic</span>
    </Row>
    <Row title="Level">
      <div class="bars" role="img" aria-label={meter.is_running ? `Microphone level, ${Math.round(meter.level * 100)} percent` : "Microphone level, not testing"}>{#each Array(18) as _, index}<span class="bar" class:lit={index < meter.level * 18}></span>{/each}</div>
      <InkButton tier="secondary" size="small" label={meter.is_running ? "Stop" : "Test"} onclick={() => dispatch(meter.is_running ? { type: "mic_meter_stop" } : { type: "mic_meter_start", device_id: preferences.dictation_input_device_id })} />
    </Row>
    <Row title="Language">
      <select class="t-body popup" aria-label="Language" value={preferences.dictation_language} onchange={(event) => dispatch({ type: "set_preference", key: "perry.dictation.language", value: event.currentTarget.value })}>
        {#each languages as [code, name]}<option value={code}>{name}</option>{/each}
      </select>
    </Row>
  </Card>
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
</Scroll>

<style>
  .bars { display: flex; gap: 3px; margin-right: 4px; }
  .bar { width: 4px; height: 14px; border-radius: 2px; background: rgba(255, 255, 255, 0.14); transition: background-color 60ms linear; }
  .bar.lit { background: var(--accent); }
  .add { display: flex; align-items: center; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .add input { flex: 1; min-width: 0; }
  .entry { display: flex; align-items: center; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .arrow { display: inline-flex; }
  .replacement { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
