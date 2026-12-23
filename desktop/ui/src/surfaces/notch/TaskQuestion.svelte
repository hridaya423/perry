<script lang="ts">
  import type { NotchAnswer, NotchCard } from "../../../contract.ts";
  import Choice from "../../components/Choice.svelte";
  import { pcKeys } from "../../lib/gesture.ts";
  import { isSubmit, onControl } from "../../lib/keys.ts";

  type Question = Extract<NotchCard, { kind: "task_question" }>;
  let { card, answer }: { card: Question; answer: (value: NotchAnswer) => void } = $props();

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Enter" && card.choices.length) {
      if (onControl(event.target)) return;
      event.preventDefault();
      if (isSubmit(event)) answer({ kind: "choose", index: 0 });
    } else if (event.key === "Escape") {
      event.preventDefault();
      answer({ kind: "cancel" });
    }
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="question">
  <div class="t-title3">{pcKeys(card.prompt)}</div>
  <div class="choices">
    {#each card.choices.slice(0, 3) as choice, index}
      <Choice label={pcKeys(choice)} isDefault={index === 0} onclick={() => answer({ kind: "choose", index })} />
    {/each}
  </div>
  <div class="stop"><button class="pressable t-callout secondary-text" title="Stop the task (Esc)" onclick={() => answer({ kind: "cancel" })}>Stop task</button></div>
</div>

<style>
  .question { display: flex; flex-direction: column; gap: 14px; }
  .choices { display: flex; flex-direction: column; gap: 8px; }
  .stop { display: flex; justify-content: flex-end; }
  .stop button { min-height: 28px; }
</style>
