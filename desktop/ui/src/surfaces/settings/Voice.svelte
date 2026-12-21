<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import type { PreferenceKey, VoiceService } from "../../../contract.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Slider from "../../components/Slider.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Card from "./Card.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";
  import Toggle from "./Toggle.svelte";
  import Advanced from "./Advanced.svelte";
  import { realtimeProtocols, realtimeProviders } from "../../lib/providers.ts";
  import { pcKeys } from "../../lib/gesture.ts";

  const state = $derived(app.state!);
  const preferences = $derived(state.settings.preferences);
  const kokoro = $derived(state.brain.kokoro);
  const cloud: { id: VoiceService; name: string }[] = [
    { id: "elevenLabs", name: "ElevenLabs" },
    { id: "openAI", name: "OpenAI" },
    { id: "cartesia", name: "Cartesia" },
  ];
  const service = $derived(cloud.find((entry) => entry.id === preferences.speech_engine) ?? null);
  const engine = $derived(service ? service.id : preferences.speech_engine === "kokoro" ? "kokoro" : "system");
  const natural = $derived(engine === "kokoro");
  const capture = $derived(state.settings.voice_key_capture);
  const keySaved = $derived(service !== null && ((state.settings.voice_keys ?? []).includes(service.id) || (capture.kind === "saved" && capture.service === service.id)));
  const voices = $derived(state.settings.voices ?? []);
  let realtimeKey = $state("");
  function saveRealtimeKey() {
    if (realtimeKey.trim() === "") return;
    dispatch({ type: "realtime_key_save", key: realtimeKey.trim() });
    realtimeKey = "";
  }
  const keyDetail = $derived(
    capture.kind === "waiting" && capture.service === service?.id
      ? "Sign in, press Create key, then Copy. Perry picks it up."
      : capture.kind === "checking"
        ? "Checking the key…"
        : capture.kind === "failed"
          ? pcKeys(capture.message)
          : "Perry opens the page and picks up the key when you copy it.",
  );
  let pasted = $state("");
  const realtime = $derived(realtimeProviders.find((entry) => entry.id === preferences.realtime_voice_provider) ?? null);
  const realtimeVoice = $derived(realtime && realtime.voices.includes(preferences.realtime_voice_voice) ? preferences.realtime_voice_voice : (realtime?.voices[0] ?? ""));
  const capitalized = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
  const setPreference = (key: PreferenceKey, value: string | number) => dispatch({ type: "set_preference", key, value });
  onMount(() => () => dispatch({ type: "voice_key_stop" }));

  function submitKey() {
    if (pasted.trim() === "") return;
    dispatch({ type: "voice_key_submit", text: pasted });
    pasted = "";
  }
  const pronunciations = $derived(state.settings.pronunciations);
  let written = $state("");
  let spoken = $state("");
  const ready = $derived(written.trim() !== "" && spoken.trim() !== "");

  function add() {
    if (!ready) return;
    const name = written.trim();
    dispatch({ type: "add_pronunciation", written: name, spoken: spoken.trim() });
    dispatch({ type: "say_pronunciation", written: name });
    written = spoken = "";
  }
</script>

<Scroll>
  <Card title="Spoken replies">
    <Toggle title="Speak replies" on={preferences.speech_output_enabled} key="perry.speech.outputEnabled" />
    {#if preferences.speech_output_enabled}
      <Row title="Voice" detail={service ? `${service.name} speaks your replies. Uses your own key.` : natural ? "Private and free. Runs on this PC." : "Private and free. Uses the voices installed on this PC."}>
        <select class="t-body popup" aria-label="Voice" value={engine} onchange={(event) => dispatch({ type: "set_preference", key: "perry.speech.engine", value: event.currentTarget.value })}>
          <option value="kokoro">Natural voice on this PC</option>
          <option value="system">System voice</option>
          <hr />
          {#each cloud as entry (entry.id)}<option value={entry.id}>{entry.name}</option>{/each}
        </select>
      </Row>
      {#each voices as voice (voice.id)}
        <div class="option">
          <button class="pressable say" aria-label="Preview {voice.name}" onclick={() => dispatch({ type: "voice_preview", voice_id: voice.id })}><span class="disc"><Icon name="play.fill" size={9} /></span></button>
          <button class="pressable voice t-body" aria-pressed={voice.selected} aria-label={voice.name} onclick={() => dispatch({ type: "voice_select", id: voice.id })}>
            <span>{voice.name}</span>
            {#if voice.detail}<span class="secondary-text detail">{voice.detail}</span>{/if}
            <span class="grow"></span>
            {#if voice.selected}<StatusMark kind="ok" />{/if}
          </button>
        </div>
      {/each}
      {#if service}
        {#if keySaved}
          <Row title="{service.name} key" detail="Saved in this PC’s credential store.">
            <InkButton tier="secondary" size="small" label="Remove" onclick={() => dispatch({ type: "voice_key_remove", service: service.id })} />
          </Row>
        {:else}
          <Row title="Get your {service.name} key" detail={keyDetail}>
            <InkButton tier="secondary" size="small" label="Get key" onclick={() => dispatch({ type: "voice_key_get", service: service.id })} />
          </Row>
          <form class="paste" onsubmit={(event) => { event.preventDefault(); submitKey(); }}>
            <input class="t-body text-field" type="password" autocomplete="off" placeholder="Or paste a key" aria-label="Or paste a key" bind:value={pasted} />
            <InkButton tier="secondary" size="small" label="Save" type="submit" disabled={pasted === ""} />
          </form>
        {/if}
      {/if}
      {#if natural && !voices.length}
        <Row title="Download the natural voice" detail={kokoro.failure ? pcKeys(kokoro.failure) : "About 380 MB. It never leaves this PC."}>
          <InkButton tier="secondary" size="small" label={kokoro.downloading ? "Downloading…" : kokoro.failure ? "Try again" : "Download"} disabled={kokoro.downloading} onclick={() => dispatch({ type: "install_kokoro" })} />
        </Row>
      {/if}
      <Row title="Speed">
        <div class="slider wide"><Slider value={preferences.speech_rate} min={0.5} max={1.5} step={0.1} label="Speech speed" onchange={(value) => dispatch({ type: "set_preference", key: "perry.speech.rate", value })} /></div>
        <span class="t-secondary value" style:width="40px">{preferences.speech_rate.toFixed(1)}×</span>
      </Row>
    {/if}
  </Card>
  <Card title="Pronunciations" footer="Perry says these names your way and hears them better too.">
    {#each pronunciations as entry (entry.written)}
      <div class="entry t-body">
        <button class="pressable say" aria-label="Say {entry.written}" onclick={() => dispatch({ type: "say_pronunciation", written: entry.written })}><span class="disc"><Icon name="play.fill" size={9} /></span></button>
        <span>{entry.written}</span>
        <span class="secondary-text spoken">says “{entry.spoken}”</span>
        <button class="pressable remove" aria-label="Remove {entry.written}" onclick={() => dispatch({ type: "remove_pronunciation", written: entry.written })}><Icon name="minus.circle" size={13} weight="regular" /></button>
      </div>
    {/each}
    <form class="add" onsubmit={(event) => { event.preventDefault(); add(); }}>
      <input class="t-body text-field" placeholder="Name" aria-label="Name" bind:value={written} />
      <input class="t-body text-field" placeholder="Say it like" aria-label="Say it like" bind:value={spoken} />
      <InkButton tier="secondary" size="small" label="Add" type="submit" disabled={!ready} />
    </form>
  </Card>
  <Card title="Captions">
    <Row title="Caption opacity">
      <div class="slider wide"><Slider value={preferences.voice_response_caption_opacity} min={0.55} max={1} step={0.05} label="Caption opacity" onchange={(value) => dispatch({ type: "set_preference", key: "perry.captionOpacity.default", value })} /></div>
      <span class="t-secondary value" style:width="44px">{Math.round(preferences.voice_response_caption_opacity * 100)}%</span>
    </Row>
  </Card>
  <Advanced title="Realtime voice">
    <Card footer={realtime ? `Audio and replies stream through ${realtime.id === "custom" ? "your endpoint" : realtime.name} under its data policies.` : "Perry speaks with on-device voices. Pick a provider for faster, more natural speech."}>
      <Row title="Provider">
        <select class="t-body popup" aria-label="Provider" value={realtime?.id ?? "off"} onchange={(event) => setPreference("perry.realtimeVoice.provider", event.currentTarget.value)}>
          <option value="off">Off</option>
          {#each realtimeProviders as entry (entry.id)}<option value={entry.id}>{entry.name}</option>{/each}
        </select>
      </Row>
      {#if realtime}
        <p class="note t-secondary secondary-text">{realtime.cost}</p>
        {#if realtime.id === "custom"}
          <Row title="Endpoint"><input class="t-body text-field field" aria-label="Endpoint" placeholder="wss://…" value={preferences.realtime_voice_endpoint ?? ""} onchange={(event) => setPreference("perry.realtimeVoice.endpoint", event.currentTarget.value)} /></Row>
          <Row title="Model"><input class="t-body text-field field" aria-label="Model" placeholder="Model name" value={preferences.realtime_voice_model ?? ""} onchange={(event) => setPreference("perry.realtimeVoice.model", event.currentTarget.value)} /></Row>
          <Row title="Voice"><input class="t-body text-field field" aria-label="Realtime voice" placeholder="Voice" value={preferences.realtime_voice_voice} onchange={(event) => setPreference("perry.realtimeVoice.voice", event.currentTarget.value)} /></Row>
          <Row title="Protocol">
            <select class="t-body popup" aria-label="Protocol" value={preferences.realtime_voice_protocol} onchange={(event) => setPreference("perry.realtimeVoice.protocol", event.currentTarget.value)}>
              {#each realtimeProtocols as mode (mode.id)}<option value={mode.id}>{mode.title}</option>{/each}
            </select>
          </Row>
        {:else}
          <Row title="Voice">
            <select class="t-body popup" aria-label="Realtime voice" value={realtimeVoice} onchange={(event) => setPreference("perry.realtimeVoice.voice", event.currentTarget.value)}>
              {#each realtime.voices as voice (voice)}<option value={voice}>{capitalized(voice)}</option>{/each}
            </select>
          </Row>
          <Row title="Model"><input class="t-body text-field field" aria-label="Model" placeholder={realtime.model} value={preferences.realtime_voice_model ?? ""} onchange={(event) => setPreference("perry.realtimeVoice.model", event.currentTarget.value)} /></Row>
        {/if}
        <form class="paste" onsubmit={(event) => { event.preventDefault(); saveRealtimeKey(); }}>
          <input class="t-body text-field" type="password" autocomplete="off" placeholder={state.settings.realtime_key_saved ? "Saved. Paste a new key to replace it" : "Paste your key"} aria-label="API key" bind:value={realtimeKey} />
          <InkButton tier="secondary" size="small" label="Save" type="submit" disabled={realtimeKey.trim() === ""} />
        </form>
        <Row title="Response speed">
          <div class="slider"><Slider value={preferences.realtime_voice_speed} min={0.25} max={1.5} step={0.05} label="Response speed" onchange={(value) => setPreference("perry.realtimeVoice.speed", value)} /></div>
          <span class="t-secondary value" style:width="48px">{preferences.realtime_voice_speed.toFixed(2)}×</span>
        </Row>
        <div class="paste"><textarea class="t-body text-field instructions" rows="3" aria-label="Voice instructions" placeholder="Voice instructions" value={preferences.realtime_voice_instructions} onchange={(event) => setPreference("perry.realtimeVoice.instructions", event.currentTarget.value)}></textarea></div>
      {/if}
    </Card>
  </Advanced>
</Scroll>

<style>
  .slider { width: 160px; }
  .slider.wide { width: 180px; }
  .option { display: flex; align-items: center; gap: 10px; padding: var(--space-section) var(--space-panel); }
  .voice { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; text-align: left; }
  .voice:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--accent); border-radius: var(--radius-control); }
  .voice .detail { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .grow { flex: 1; }
  .value { text-align: right; font-variant-numeric: tabular-nums; }
  .entry, .add, .paste { display: flex; align-items: center; gap: 10px; padding: var(--space-section) var(--space-panel); }
  .add, .paste { gap: 8px; }
  .add input, .paste input { flex: 1; min-width: 0; }
  .say { display: inline-flex; align-items: center; justify-content: center; width: 28px; height: 28px; flex: none; }
  .disc { display: grid; place-items: center; width: 24px; height: 24px; border-radius: 50%; background: var(--chip); color: var(--text); }
  .spoken { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .remove { display: inline-flex; align-items: center; justify-content: center; width: 28px; height: 28px; color: var(--icon); }
  .note { margin-block: 0; padding: 0 14px 8px; }
  :global(.card > .note.note) { border-top: 0; border-image: none; }
  .field { width: 240px; }
  .instructions { flex: 1; min-width: 0; resize: vertical; padding: 6px 8px; font: inherit; }
</style>
