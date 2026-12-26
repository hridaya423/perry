<script lang="ts">
  import type { NotchAnswer, NotchCard } from "../../../contract.ts";
  import { app } from "../../lib/bridge.svelte.ts";
  import FileApproval from "../../components/FileApproval.svelte";
  import InkButton from "../../components/InkButton.svelte";

  type Approval = Extract<NotchCard, { kind: "background_approval" }>;
  let { card, answer }: { card: Approval; answer: (value: NotchAnswer) => void } = $props();
  const file = $derived(app.state!.background_tasks.records.find((record) => record.id === card.record_id && record.revision === card.revision)?.file_to_approve ?? null);
</script>

<div class="approval" data-record={card.record_id}>
  <div class="t-title">Create this file?</div>
  {#if file}
    <FileApproval {file} />
    <div class="buttons">
      <InkButton tier="secondary" size="small" label="Cancel" onclick={() => answer({ kind: "deny" })} />
      <InkButton size="small" label="Create file" onclick={() => answer({ kind: "approve" })} />
    </div>
  {:else}
    <div class="t-body">This request is gone. Go back and review the current task.</div>
    <div class="buttons"><InkButton tier="secondary" size="small" label="Close" onclick={() => answer({ kind: "deny" })} /></div>
  {/if}
</div>

<style>
  .approval { display: flex; flex-direction: column; gap: 12px; }
  .buttons { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; }
</style>
