<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import type { NotchAnswer, NotchCard } from "../../contract.ts";
  import { onUi } from "../../lib/bridge.svelte.ts";
  import { riskLabel, tierColor } from "../../lib/tint.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { isSubmit, onControl } from "../../lib/keys.ts";
  import InkButton from "../../components/InkButton.svelte";

  type Intent = Extract<NotchCard, { kind: "intent_card" }>;
  let { card, answer }: { card: Intent; answer: (value: NotchAnswer) => void } = $props();

  let typed = $state("");
  let full = $state(false);
  const descriptionId = $props.id();
  let phrase = $state<HTMLInputElement | null>(null);
  const red = $derived(card.tier === "red");
  const required = $derived(card.required_phrase ?? card.target_summary ?? "");
  const valid = $derived(!red || (required.length > 0 && typed.trim() === required));
  const color = $derived(tierColor(card.tier));
  const approveTitle = $derived.by(() => {
    const label = card.approve_label?.trim();
    return label ? pcKeys(label[0].toUpperCase() + label.slice(1)) : "Approve";
  });
  const long = $derived(!!card.detail && (card.detail.length > 220 || card.detail.includes("\n")));

  function approve() {
    if (!valid) return;
    answer(red ? { kind: "approve_typed", phrase: typed.trim() } : { kind: "approve" });
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Enter") {
      if (onControl(event.target)) return;
      event.preventDefault();
      if (isSubmit(event)) approve();
    } else if (event.key === "Escape") {
      event.preventDefault();
      answer({ kind: "deny" });
    }
  }

  onMount(async () => {
    if (red) {
      await tick();
      phrase?.focus();
    }
  });
  onDestroy(onUi((command) => command.kind === "focus_phrase_field" && phrase?.focus()));
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="intent">
  <div class="head">
    <div class="tier" style="color: {color}" aria-label="Risk: {riskLabel(card.tier)}">
      <span class="dot" style="background: {color}"></span><span class="t-section">{riskLabel(card.tier)}</span>
    </div>
    <div class="t-title">{pcKeys(card.title)}</div>
  </div>
  {#if card.target_summary || card.reversible !== null}
    <div class="facts">
      {#if card.target_summary}
        <div class="fact"><span class="label">Affects</span><span class="t-secondary secondary-text">{pcKeys(card.target_summary)}</span></div>
      {/if}
      {#if card.reversible !== null}
        <div class="fact">
          <span class="label">Undo</span>
          <span class="t-secondary" style="color: {card.reversible ? 'var(--text-secondary)' : 'var(--danger)'}">{card.reversible ? "Yes" : "No. This can’t be undone."}</span>
        </div>
      {/if}
    </div>
  {/if}
  {#if card.detail}
    <div class="detail-block">
      <div class="detail t-body secondary-text scroll" class:clamped={long && !full} class:full>{pcKeys(card.detail)}</div>
      {#if long}
        <button class="pressable more t-secondary" onclick={() => (full = !full)}>{full ? "Show less" : "Show more"}</button>
      {/if}
    </div>
  {/if}
  {#if red}
    <div class="t-secondary secondary-text">Type this phrase to confirm. Voice can’t approve this.</div>
    <div class="t-code phrase">{required}</div>
    <span hidden id={descriptionId}>Type the phrase shown to approve this action</span>
    <input
      bind:this={phrase}
      bind:value={typed}
      class="field t-secondary"
      placeholder="Type the phrase"
      aria-label="Confirmation phrase"
      aria-describedby={descriptionId}
    />
  {/if}
  <div class="buttons">
    <InkButton tier="secondary" size="small" label="Deny" onclick={() => answer({ kind: "deny" })} />
    {#if card.always_allow_label && !red}
      <InkButton tier="secondary" size="small" label={pcKeys(card.always_allow_label)} onclick={() => answer({ kind: "always_allow" })} />
    {/if}
    <InkButton size="small" label={approveTitle} disabled={!valid} onclick={approve} />
  </div>
</div>

<style>
  .intent { overflow-wrap: anywhere; display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; flex-direction: column; gap: 8px; }
  .tier { display: flex; align-items: center; gap: 6px; }
  .dot { width: 7px; height: 7px; border-radius: 50%; }
  .facts { display: flex; flex-direction: column; gap: 4px; }
  .fact { display: flex; gap: 6px; align-items: baseline; }
  .label { flex: none; font: 600 12px/1.35 var(--sans); color: var(--text-secondary); }
  .detail-block { display: flex; flex-direction: column; gap: 6px; align-items: flex-start; }
  .detail { white-space: pre-wrap; user-select: text; -webkit-user-select: text; }
  .clamped { display: -webkit-box; -webkit-line-clamp: 4; -webkit-box-orient: vertical; overflow: hidden; }
  .full { max-height: 200px; }
  .more { color: var(--accent); }
  .phrase { color: var(--danger); }
  .field { height: 24px; padding: 0 8px; border-radius: 6px; background: var(--surface); border: 1px solid var(--separator); }
  .field:focus { border-color: var(--accent); }
  .buttons { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; }
</style>
