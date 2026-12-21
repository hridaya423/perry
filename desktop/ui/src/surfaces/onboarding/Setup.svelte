<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import type { ModelChoice } from "../../../contract.ts";
  import Character from "../../components/Character.svelte";
  import { percentDone, signInLabel } from "../../lib/providers.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import DownloadBar from "../../components/DownloadBar.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import RadioMark from "../../components/RadioMark.svelte";
  import SymbolTile from "../../components/SymbolTile.svelte";
  import Switch from "../../components/Switch.svelte";
  import Beat from "./Beat.svelte";
  import Footer from "./Footer.svelte";
  import Primary from "./Primary.svelte";

  const state = $derived(app.state!);
  const brain = $derived(state.brain);
  const choosing = $derived(state.onboarding.choosing_brain);
  const preferences = $derived(state.settings.preferences);
  const titles: Record<ModelChoice, string> = { chatGPT: "ChatGPT", claudeCode: "Claude Code", acp: "Coding agent", direct: "API key", local: "On this PC" };
  const cloud = $derived(brain.selected_model === "local" ? "chatGPT" : brain.selected_model);
  const cloudState = $derived(brain.setup_states.find((entry) => entry.choice === cloud)?.state ?? null);
  const cloudReady = $derived(cloud === "direct" ? brain.profiles.length > 0 : cloudState?.kind === "ready");
  const localPick = $derived(brain.selected_model === "local");
  const needsChatGPT = $derived(!localPick && cloud === "chatGPT" && !cloudReady);
  const localOffer = $derived(brain.local_offers.find((offer) => offer.id === brain.local_chosen) ?? brain.local_offers.find((offer) => offer.best_for_this_machine) ?? null);
  const download = $derived(localPick && brain.local_phase.kind === "downloading" ? brain.local_phase : !localPick && brain.codex_download?.kind === "downloading" ? brain.codex_download : null);
  const brainDetail = $derived.by(() => {
    if (localPick) {
      const phase = brain.local_phase;
      if (phase.kind === "ready") return "On this PC. Ready.";
      if (phase.kind === "downloading") return `Downloading, ${percentDone(phase.received, phase.total) ?? 0}%.`;
      if (phase.kind === "failed") return pcKeys(phase.message);
      return localOffer ? `${localOffer.title}, on this PC. ${localOffer.download} download.` : "On this PC. Nothing leaves it.";
    }
    if (brain.is_signing_in) return "ChatGPT. Connecting…";
    if (!brain.setup_states.length) return "Looking for your brains…";
    return cloudReady ? `${titles[cloud]}. Ready.` : `${titles[cloud]}. Not connected yet.`;
  });
  const voices = $derived(state.settings.voices ?? []);
  const voiceDetail = $derived(
    state.brain.kokoro.downloading ? "Downloading the natural voice…" : state.brain.kokoro.failure ? "The download stopped." : preferences.speech_engine === "system" ? "System voice" : "On-device voice, 380 MB",
  );
  const primaryTitle = $derived(brain.is_signing_in ? signInLabel(brain.codex_download) : needsChatGPT ? "Connect ChatGPT" : "Looks good");
  const cloudChoices: ModelChoice[] = ["chatGPT", "claudeCode", "direct"];
  const capabilities: Record<string, string> = {
    chatGPT: "Needs internet. Uses your ChatGPT plan.",
    claudeCode: "Needs internet. Uses your Claude plan.",
    acp: "Needs internet. Runs through your coding agent.",
    direct: "Needs internet. The service behind your key bills you.",
  };
  const status = (choice: ModelChoice) => {
    if (choice === "direct") return brain.profiles.find((profile) => profile.id === brain.active_profile_id)?.model ?? "";
    const kind = brain.setup_states.find((entry) => entry.choice === choice)?.state;
    if (kind?.kind === "ready") return kind.detail;
    return kind?.kind === "needs_sign_in" ? "Sign in" : kind?.kind === "not_installed" ? "Not installed" : "Not checked";
  };
  let tab = $state<"cloud" | "local">("cloud");
  const priorities = [["recommended", "Recommended"], ["quality", "Best quality"], ["privacy", "Most private"]];

  function accept() {
    if (localPick && brain.local_phase.kind === "not_set_up" && localOffer && !localOffer.blocked) {
      dispatch({ type: "choose_local_offer", id: localOffer.id });
      dispatch({ type: "set_up_local_brain" });
    }
    if (needsChatGPT) dispatch({ type: "sign_in_chat_gpt" });
    else dispatch({ type: "onb_skip" });
  }
  onMount(() => {
    dispatch({ type: "refresh_setup_states" });
    dispatch({ type: "refresh_brain" });
  });
</script>

<Beat title={choosing ? "Choose a brain" : "Your setup"}>
  {#snippet art()}<Character size={36} face="happy" gaze={[0, 0.6]} />{/snippet}
  {#snippet detail()}
    {#if choosing}
      <div class="stack chooser">
        <div class="segmented" style:width="240px" role="tablist" aria-label="Where the brain runs">
          <button role="tab" class="pill-chip tab t-chip" class:selected={tab === "cloud"} aria-selected={tab === "cloud"} onclick={() => (tab = "cloud")}>Cloud</button>
          <button role="tab" class="pill-chip tab t-chip" class:selected={tab === "local"} aria-selected={tab === "local"} onclick={() => (tab = "local")}>On this PC</button>
        </div>
        <div class="card">
          {#if tab === "cloud"}
            {#each cloudChoices as choice, position (choice)}
              {#if position > 0}<div class="divider"></div>{/if}
              <button class="rail pick" role="radio" aria-checked={brain.selected_model === choice} onclick={() => dispatch({ type: "set_model_choice", choice })}>
                <RadioMark selected={brain.selected_model === choice} />
                <span class="text"><span class="t-body">{titles[choice]}</span><span class="t-secondary secondary-text">{capabilities[choice]}</span></span>
                <span class="t-secondary secondary-text">{status(choice)}</span>
              </button>
            {/each}
          {:else}
            <button class="rail pick" role="radio" aria-checked={localPick} onclick={() => dispatch({ type: "set_model_choice", choice: "local" })}>
              <RadioMark selected={localPick} />
              <span class="text"><span class="t-body">On this PC</span><span class="t-secondary secondary-text">Works offline. Nothing leaves this PC.</span></span>
            </button>
          {/if}
        </div>
        {#if brain.selected_model === "claudeCode" && !cloudReady}
          <div class="help t-secondary secondary-text">
            <span>Install Claude Code, sign in with <code>claude</code>, then check again.</span>
            <InkButton tier="secondary" size="small" label="Check again" onclick={() => dispatch({ type: "refresh_setup_states" })} />
          </div>
        {:else if brain.selected_model === "direct" && !cloudReady}
          <div class="help t-secondary secondary-text">
            <span>Add an API key in Settings to use it.</span>
            <InkButton tier="secondary" size="small" label="Add key" onclick={() => dispatch({ type: "open_onboarding_settings" })} />
          </div>
        {/if}
        {#if brain.sign_in_error}<div class="t-secondary caution" role="alert">{pcKeys(brain.sign_in_error)}</div>{/if}
      </div>
    {:else}
      <div class="stack">
        <div class="segmented" style:width="340px" role="radiogroup" aria-label="Priority">
          {#each priorities as [value, label]}
            <button class="pill-chip tab t-chip" class:selected={preferences.setup_priority === value} role="radio" aria-checked={preferences.setup_priority === value} onclick={() => dispatch({ type: "set_preference", key: "perry.setup.priority", value })}>{label}</button>
          {/each}
        </div>
        <div class="card">
          <div class="row">
            <SymbolTile icon="sparkles" tint="var(--tint-lilac)" size={28} />
            <span class="text"><span class="t-row-title">Brain</span><span class="t-secondary secondary-text line">{brainDetail}</span></span>
            <span class="trail">
              {#if needsChatGPT && !brain.is_signing_in}<InkButton tier="secondary" size="small" label="Connect" onclick={() => dispatch({ type: "sign_in_chat_gpt" })} />{/if}
              {#if localPick && brain.local_phase.kind === "failed"}<InkButton tier="secondary" size="small" label="Try again" onclick={() => dispatch({ type: "set_up_local_brain" })} />{/if}
              <InkButton tier="secondary" size="small" label="Change" onclick={() => dispatch({ type: "onb_choose_brain", choosing: true })} />
            </span>
          </div>
          {#if download && download.total > 0}
            <div class="fetch"><DownloadBar received={download.received} total={download.total} label={localPick ? "Downloading the brain" : "Downloading ChatGPT"} /></div>
          {/if}
          <div class="divider"></div>
          <div class="row">
            <SymbolTile icon="waveform" tint="var(--tint-pink)" size={28} />
            <span class="text"><span class="t-row-title">Voice</span><span class="t-secondary secondary-text line">{voiceDetail}</span></span>
            <span class="trail">
              {#if state.brain.kokoro.downloading}
                <span class="spinner" role="progressbar" aria-label="Downloading"></span>
              {:else if !brain.kokoro.failure && (preferences.speech_engine === "system" || voices.length)}
                <InkButton tier="secondary" size="small" icon="play.fill" title="Play a sample" aria-label="Play a sample" onclick={() => dispatch({ type: "voice_preview", voice_id: voices.find((voice) => voice.selected)?.id ?? "" })} />
              {:else}
                <InkButton tier="secondary" size="small" label={brain.kokoro.failure ? "Try again" : "Download"} onclick={() => dispatch({ type: "install_kokoro" })} />
              {/if}
            </span>
          </div>
          <div class="divider"></div>
          <div class="row">
            <SymbolTile icon="mic.fill" tint="var(--tint-teal)" size={28} />
            <span class="text"><span class="t-row-title">Hearing</span><span class="t-secondary secondary-text line">On this PC. Works offline.</span></span>
          </div>
          {#if !localPick}
            <div class="divider"></div>
            <div class="row">
              <SymbolTile icon="lock.fill" tint="var(--tint-blue)" size={28} />
              <span class="text"><span class="t-row-title">Hide personal details</span><span class="t-secondary secondary-text line">Placeholders replace names and emails.</span></span>
              <span class="toggle"><Switch on={preferences.hide_personal_details} label="Hide personal details" onchange={(value) => dispatch({ type: "set_preference", key: "perry.privacy.hidePersonalDetails", value })} /></span>
            </div>
          {/if}
        </div>
        {#if brain.sign_in_error}<div class="t-secondary caution" role="alert">{pcKeys(brain.sign_in_error)}</div>{/if}
        {#if brain.kokoro.failure}<div class="t-secondary caution" role="alert">{pcKeys(brain.kokoro.failure)}</div>{/if}
      </div>
    {/if}
  {/snippet}
  {#snippet actions()}
    <Footer>
      {#snippet primary()}
        {#if choosing}
          <Primary title="Done" onclick={() => dispatch({ type: "onb_choose_brain", choosing: false })} />
        {:else}
          <Primary title={primaryTitle} disabled={brain.is_signing_in} onclick={accept} />
        {/if}
      {/snippet}
      {#snippet trailing()}
        {#if brain.is_signing_in}
          <button class="link link-text" onclick={() => dispatch({ type: "cancel_sign_in" })}>Cancel</button>
        {:else if !choosing}
          <button class="link link-text" onclick={() => dispatch({ type: "onb_skip" })}>Skip</button>
        {/if}
      {/snippet}
    </Footer>
  {/snippet}
</Beat>

<style>
  .stack { display: flex; flex-direction: column; align-items: center; gap: 10px; text-align: left; }
  .chooser { width: 420px; max-width: 100%; }
  .segmented { display: flex; gap: 2px; padding: 2px; border-radius: 999px; background: var(--surface); max-width: 100%; }
  .tab { flex: 1; padding: 4px 12px; border-radius: 999px; color: var(--text-secondary); background: transparent; }
  .tab.selected, .tab.selected:hover, .tab.selected:active { background: var(--chip); color: var(--text); opacity: 1; }
  .card { width: 100%; border-radius: var(--radius-card); background: var(--surface); box-shadow: inset 0 0 0 1px var(--separator); overflow: hidden; }
  .divider { height: 1px; margin-left: 16px; background: var(--separator); }
  .row { display: flex; align-items: center; gap: 12px; padding: 8px 14px; }
  .pick { display: flex; align-items: center; gap: 10px; width: 100%; padding: 12px 16px; text-align: left; }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
  .pick .text { gap: 2px; }
  .line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .toggle { width: 32px; flex: none; }
  .toggle :global(.switch) { gap: 0; }
  .trail { display: flex; align-items: center; gap: 6px; flex: none; }
  .spinner { width: 14px; height: 14px; margin-right: 6px; border-radius: 50%; border: 1.8px solid color-mix(in srgb, var(--text) 25%, transparent); border-top-color: var(--text); animation: turn 0.9s linear infinite; }
  @keyframes turn { to { transform: rotate(360deg); } }
  .caution { color: var(--caution); overflow-wrap: anywhere; }
  .fetch { padding: 0 14px 10px; }
  .help { display: flex; align-items: center; justify-content: space-between; gap: 12px; width: 100%; text-align: left; }
</style>
