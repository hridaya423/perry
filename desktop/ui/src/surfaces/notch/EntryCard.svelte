<script lang="ts">
  import type { NotchAnswer, NotchEntry } from "../../../contract.ts";
  import { dispatch } from "../../lib/bridge.svelte.ts";
  import { measure } from "../../lib/measure.ts";
  import ActivityStrip from "./ActivityStrip.svelte";
  import GuideControls from "./GuideControls.svelte";
  import IntentCard from "./IntentCard.svelte";
  import Dialog from "./Dialog.svelte";
  import TaskQuestion from "./TaskQuestion.svelte";
  import RoutineReview from "./RoutineReview.svelte";
  import RoutineOffer from "./RoutineOffer.svelte";
  import Voice from "./Voice.svelte";
  import BackgroundApproval from "./BackgroundApproval.svelte";

  let { entry, onheight }: { entry: NotchEntry; onheight: (height: number) => void } = $props();

  let viewport = $state(0);
  let content = $state(0);

  function answer(value: NotchAnswer) {
    dispatch({ type: "notch_answer", entry_id: entry.id, answer: value });
  }

  function report(height: number) {
    content = height;
    onheight(height);
    dispatch({ type: "measure_entry", id: entry.id, height });
  }
</script>

<div class="scroller scroll" class:fades={content > viewport + 1} bind:clientHeight={viewport}>
  <div class="card" use:measure={report}>
    {#if entry.card.kind === "activity_strip"}
      <ActivityStrip />
    {:else if entry.card.kind === "guide_controls"}
      <GuideControls />
    {:else if entry.card.kind === "intent_card"}
      <IntentCard card={entry.card} {answer} />
    {:else if entry.card.kind === "dialog"}
      <Dialog card={entry.card} {answer} />
    {:else if entry.card.kind === "task_question"}
      <TaskQuestion card={entry.card} {answer} />
    {:else if entry.card.kind === "routine_review"}
      <RoutineReview />
    {:else if entry.card.kind === "routine_offer"}
      <RoutineOffer {answer} />
    {:else if entry.card.kind === "voice"}
      <Voice />
    {:else if entry.card.kind === "background_approval"}
      <BackgroundApproval card={entry.card} {answer} />
    {/if}
  </div>
</div>

<style>
  .scroller { flex: 1; min-height: 0; padding: 0 18px; }
  .fades { mask-image: linear-gradient(#000 calc(100% - 16px), transparent); -webkit-mask-image: linear-gradient(#000 calc(100% - 16px), transparent); }
  .card { display: flex; flex-direction: column; }
</style>
