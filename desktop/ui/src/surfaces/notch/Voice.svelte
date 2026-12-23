<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { formatAnswer } from "../../lib/markdown.ts";
  import { isSubmit, onControl } from "../../lib/keys.ts";
  import { openLink } from "./links.ts";
  import Character from "../../components/Character.svelte";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import WindowControl from "../../components/WindowControl.svelte";

  const talk = $derived(app.state!.talk);
  const heard = $derived(talk.transcript || app.state!.session.transcript_preview);
  const hintUses = $derived(app.state!.settings.preferences.pause_hint_uses);
  const listening = $derived(talk.click_state === "listening");
  const failed = $derived(talk.click_state === "failed");
  const rich = $derived(talk.click_state === "speaking" && !!talk.answer);
  const headline = $derived.by(() => {
    switch (talk.click_state) {
      case "idle":
      case "requesting_permission":
        return "Getting the microphone…";
      case "listening":
        return heard || "Listening…";
      case "thinking":
        return heard || "Thinking…";
      case "speaking":
        return talk.answer || "Speaking…";
      case "failed":
        return pcKeys(talk.error ?? "I couldn’t hear that. Try again.");
    }
  });
  const detail = $derived(listening ? (hintUses < 3 ? "Pause when you’re done." : null) : talk.click_state === "thinking" && heard ? "Thinking…" : null);
  const weights = [0.55, 1, 0.75, 0.4];

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Enter" && listening) {
      if (onControl(event.target)) return;
      event.preventDefault();
      if (isSubmit(event)) dispatch({ type: "click_send_now" });
    } else if (event.key === "Escape") {
      event.preventDefault();
      dispatch({ type: failed ? "click_reset" : "click_cancel" });
    }
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="voice">
  <div class="row">
    <button class="main" title={listening ? "Sends what you said" : undefined} onclick={() => dispatch({ type: "click_send_now" })}>
      <span class="ring" style="background: color-mix(in srgb, var(--accent) {(listening ? 0.14 + 0.22 * talk.level : 0.12) * 100}%, transparent)">
        <Character size={26} face={failed ? "worried" : listening ? "open" : "focused"} />
      </span>
      <span class="text">
        <span class="t-title headline" class:full={failed} style="color: {failed ? 'var(--caution)' : 'var(--text)'}" role="presentation" onclick={rich ? openLink : undefined} onauxclick={rich ? openLink : undefined}>{#if rich}{@html formatAnswer(pcKeys(talk.answer))}{:else}{headline}{/if}</span>
        {#if detail}<span class="t-secondary secondary-text detail">{detail}</span>{/if}
      </span>
    </button>
    {#if listening}
      <span class="meter" style="opacity: {1 - 0.6 * talk.end_progress}" aria-hidden="true">
        {#each weights as weight}
          <i style="height: {4 + 16 * Math.min(talk.level * 1.4, 1) * weight}px"></i>
        {/each}
      </span>
      <button class="pressable send" aria-label="Send now" title="Send now (Enter)" onclick={() => dispatch({ type: "click_send_now" })}>
        <Icon name="arrow.up" size={13} weight="semibold" />
      </button>
    {/if}
    <WindowControl icon="xmark" label="Cancel" onclick={() => dispatch({ type: failed ? "click_reset" : "click_cancel" })} />
  </div>
  {#if failed}
    <div><InkButton tier="secondary" size="small" label="Try again" onclick={() => dispatch({ type: "click_start", for_reply: false })} /></div>
  {/if}
</div>

<style>
  .voice { display: flex; flex-direction: column; gap: 14px; }
  .row { display: flex; align-items: center; gap: 14px; }
  .main { flex: 1; min-width: 0; display: flex; align-items: center; gap: 14px; text-align: left; }
  .ring { width: 44px; height: 44px; border-radius: 12px; display: grid; place-items: center; flex: none; transition: background-color 0.08s var(--ease-out); }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .headline:not(.full) { display: -webkit-box; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .headline :global(a) { color: var(--accent); }
  .headline :global(.link-failed) { color: var(--caution); }
  .headline :global(code) { font-family: var(--mono); background: rgba(255, 255, 255, 0.08); border-radius: 3px; padding: 0 2px; }
  .detail { display: -webkit-box; -webkit-line-clamp: 4; -webkit-box-orient: vertical; overflow: hidden; }
  .meter { display: flex; align-items: center; gap: 3px; height: 20px; }
  .meter i { width: 3px; border-radius: 1.5px; background: var(--accent); transition: height 0.08s var(--ease-out); }
  .send { width: 28px; height: 28px; border-radius: 50%; display: grid; place-items: center; background: var(--primary); color: var(--on-primary); flex: none; }
</style>
