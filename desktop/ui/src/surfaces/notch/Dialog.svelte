<script lang="ts">
  import type { NotchAnswer, NotchCard } from "../../../contract.ts";
  import InkButton from "../../components/InkButton.svelte";
  import { pcKeys } from "../../lib/gesture.ts";
  import { isSubmit, onControl } from "../../lib/keys.ts";

  type DialogCard = Extract<NotchCard, { kind: "dialog" }>;
  let { card, answer }: { card: DialogCard; answer: (value: NotchAnswer) => void } = $props();

  let row = $state<HTMLDivElement | null>(null);
  let fits = $state(true);
  const stacked = $derived(card.actions.length > 1 || !fits);
  const cancelTier = $derived(card.actions.length === 0 ? "primary" : "secondary");

  $effect(() => {
    if (card.actions.length > 1 || !row) return;
    fits = row.scrollWidth <= row.clientWidth + 1;
  });

  function tier(index: number): "primary" | "secondary" | "destructive" {
    return card.actions[index].role === "destructive" ? "destructive" : index === 0 ? "primary" : "secondary";
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      answer({ kind: "cancel" });
    } else if (event.key === "Enter") {
      if (onControl(event.target)) return;
      event.preventDefault();
      if (isSubmit(event)) answer(card.confirms_on_return && card.actions.length ? { kind: "dialog_action", index: 0 } : { kind: "cancel" });
    }
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="dialog">
  <div class="t-title3" role="heading" aria-level="2">{pcKeys(card.title)}</div>
  {#if card.message}<div class="message">{pcKeys(card.message)}</div>{/if}
  {#if !stacked}
    <div class="inline" bind:this={row}>
      <InkButton tier={cancelTier} size="small" label={pcKeys(card.cancel_title)} onclick={() => answer({ kind: "cancel" })} />
      {#each card.actions as action, index}
        <InkButton tier={tier(index)} size="small" label={pcKeys(action.title)} onclick={() => answer({ kind: "dialog_action", index })} />
      {/each}
    </div>
  {:else}
    <div class="rows">
      {#each card.actions as action, index}
        <InkButton full tier={tier(index)} size="small" label={pcKeys(action.title)} onclick={() => answer({ kind: "dialog_action", index })} />
      {/each}
      <InkButton full tier={cancelTier} size="small" label={pcKeys(card.cancel_title)} onclick={() => answer({ kind: "cancel" })} />
    </div>
  {/if}
</div>

<style>
  .dialog { display: flex; flex-direction: column; gap: 12px; }
  .message { font: 500 12px/1.35 var(--sans); color: var(--text-secondary); white-space: pre-wrap; }
  .inline { display: flex; justify-content: flex-end; gap: 8px; padding-left: 6px; overflow: hidden; }
  .rows { display: flex; flex-direction: column; gap: 8px; }
</style>
