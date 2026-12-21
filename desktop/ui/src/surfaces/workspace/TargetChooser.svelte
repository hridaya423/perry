<script lang="ts">
  import { onMount } from "svelte";
  import type { TargetHint } from "../../contract.ts";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { modal } from "../../lib/dismiss.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";

  let { target, onclose }: { target: TargetHint | null; onclose: () => void } = $props();
  const choices = $derived(app.state!.home.target_choices);
  let query = $state("");
  const needle = $derived(query.trim().toLowerCase());
  const visible = $derived(needle ? choices.filter(({ name, detail }) => `${name} ${detail}`.toLowerCase().includes(needle)) : choices);
  const refresh = () => dispatch({ type: "target_chooser_refresh" });
  let field = $state<HTMLInputElement>();
  onMount(() => {
    refresh();
    field?.focus();
  });

  function select(target: TargetHint | null) {
    dispatch({ type: "choose_target", target });
    onclose();
  }

  function current(item: TargetHint) {
    return target && item.window_id === target.window_id && item.process_id === target.process_id && item.bundle_id === target.bundle_id;
  }
</script>

<div class="chooser" role="dialog" aria-modal="true" aria-label="Choose an app or window" use:modal={onclose}>
  <div class="header">
    <span class="t-title">Choose an app or window</span>
    <button class="rail close" aria-label="Close window list" title="Close (Esc)" onclick={onclose}><Icon name="xmark" /></button>
  </div>
  <input bind:this={field} class="text-field t-body" type="search" aria-label="Find a window" placeholder="Find a window…" bind:value={query}
    onkeydown={(event) => { if (isSubmit(event) && visible.length === 1) select(visible[0].target); }} />
  <div class="list scroll">
    {#each visible as choice}
      <button class="rail item" aria-pressed={!!current(choice.target)} onclick={() => select(choice.target)}>
        <Icon name="macwindow" />
        <span class="labels">
          <span class="t-body">{choice.name}</span>
          <span class="t-secondary secondary-text">{choice.detail}</span>
        </span>
        {#if current(choice.target)}<Icon name="checkmark" />{/if}
      </button>
    {:else}
      <div class="empty t-body secondary-text" role="status">
        {choices.length ? "No matching windows. Try another name." : "Open a window, then refresh the list."}
      </div>
    {/each}
  </div>
  <div class="buttons">
    <InkButton tier="secondary" size="small" icon="arrow.clockwise" label="Refresh" onclick={refresh} />
    {#if target}<InkButton tier="secondary" size="small" label="Remove window" onclick={() => select(null)} />{/if}
  </div>
</div>

<style>
  .chooser { height: 100%; max-width: 460px; margin: auto; display: flex; flex-direction: column; gap: 12px; }
  .header, .buttons { display: flex; align-items: center; justify-content: space-between; }
  .close { display: grid; place-items: center; width: 28px; height: 28px; border-radius: var(--radius-control); }
  input { background: var(--surface); padding: 8px 12px; }
  .list { flex: 1; min-height: 0; display: flex; flex-direction: column; gap: 2px; }
  .item { flex: none; display: flex; align-items: center; gap: 12px; padding: 10px 12px; text-align: left; border-radius: var(--radius-control); }
  .item:focus-visible { outline-offset: -2px; }
  .item[aria-pressed="true"] { color: var(--accent); background: var(--veil-press); }
  .labels { flex: 1; min-width: 0; display: grid; gap: 2px; overflow-wrap: anywhere; }
  .empty { margin: auto; }
</style>
