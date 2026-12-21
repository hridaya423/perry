<script lang="ts">
  import type { NotchAnswer } from "../../../contract.ts";
  import InkButton from "../../components/InkButton.svelte";

  let { answer }: { answer: (value: NotchAnswer) => void } = $props();
</script>

<div class="offer">
  <div class="t-headline">Show me one thing you do often.</div>
  <div class="t-callout secondary-text">Do it once while I watch. I’ll write down the steps. You check them before I save anything.</div>
  <div class="buttons">
    <InkButton tier="secondary" label="Not now" onclick={() => answer({ kind: "not_now" })} />
    <span class="grow"></span>
    <InkButton label="Show me" onclick={() => answer({ kind: "show_me" })} />
  </div>
  <div class="t-secondary secondary-text">Works best for steps inside one app window. I can’t see passwords.</div>
</div>

<style>
  .offer { display: flex; flex-direction: column; gap: 12px; }
  .buttons { display: flex; }
  .grow { flex: 1; }
</style>
