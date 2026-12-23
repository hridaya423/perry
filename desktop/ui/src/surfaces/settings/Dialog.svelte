<script lang="ts">
  import InkButton from "../../components/InkButton.svelte";
  import { modal } from "../../lib/dismiss.ts";
  import { pcKeys } from "../../lib/gesture.ts";

  type Action = { title: string; destructive?: boolean; onclick: () => void };
  let { title, message, cancelTitle = "Cancel", actions = [], onclose }: { title: string; message?: string; cancelTitle?: string; actions?: Action[]; onclose: () => void } = $props();

  const cancelTier = $derived(actions.length === 0 ? "primary" : "secondary");
  const tier = (index: number, action: Action) => (action.destructive ? "destructive" : index === 0 ? "primary" : "secondary");
</script>

<div class="sheet">
  <div class="dialog" role="dialog" aria-modal="true" aria-label={title} use:modal={onclose}>
    <div class="t-title3">{title}</div>
    {#if message}<div class="message">{pcKeys(message)}</div>{/if}
    <div class="buttons">
      <InkButton tier={cancelTier} size="small" label={cancelTitle} onclick={onclose} />
      {#each actions as action, index}
        <InkButton tier={tier(index, action)} size="small" label={action.title} onclick={() => { action.onclick(); onclose(); }} />
      {/each}
    </div>
  </div>
</div>

<style>
  .sheet { position: absolute; inset: 0; display: grid; place-items: center; background: rgba(0, 0, 0, 0.4); z-index: 6; }
  .dialog { width: 360px; max-width: calc(100% - 48px); max-height: calc(100% - 32px); overflow-y: auto; padding: 16px; border-radius: var(--radius-card); background: var(--canvas); box-shadow: 0 0 0 1px var(--separator); display: flex; flex-direction: column; gap: var(--space-section); }
  .message { font: 500 12px/15px var(--sans); color: var(--text-secondary); white-space: pre-wrap; }
  .buttons { display: flex; justify-content: flex-end; gap: var(--space-inline); }
</style>
