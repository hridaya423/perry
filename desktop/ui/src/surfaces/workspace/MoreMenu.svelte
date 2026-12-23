<script lang="ts">
  import type { MenuModel, ShellEvent } from "../../../contract.ts";
  import { app, dispatch, invoke, showNotice } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { popover } from "../../lib/popover.ts";
  import Icon from "../../components/Icon.svelte";

  let open = $state(false);
  let model = $state<MenuModel | null>(null);

  async function toggle() {
    open = !open;
    if (!open) return;
    try {
      model = (await invoke<MenuModel | null>("perry_menu", {})) ?? null;
    } catch (error) {
      console.error("perry: menu failed", error);
      model = null;
    }
    if (!model) {
      open = false;
      showNotice("I couldn’t open the menu. Try again.");
    }
  }

  $effect(() => {
    void app.state?.home.sidebar_selection;
    open = false;
  });

  function run(id: string) {
    open = false;
    dispatch(JSON.parse(id) as ShellEvent);
  }
</script>

<div class="more">
  <button class="rail button" title="More" aria-label="More" aria-haspopup="menu" aria-expanded={open} onclick={toggle}><Icon name="ellipsis" size={13} /></button>
  {#if open && model}
    <div class="menu" role="menu" use:popover={() => (open = false)}>
      {#each model.items as item}
        {#if item.kind === "separator"}
          <div class="separator"></div>
        {:else}
          <button role="menuitem" disabled={!item.enabled} onclick={() => run(item.id)}>
            <span>{pcKeys(item.title)}</span>
            {#if item.key_equivalent}<span class="key">Ctrl+{item.key_equivalent.toUpperCase()}</span>{/if}
          </button>
        {/if}
      {/each}
    </div>
  {/if}
</div>

<style>
  .more { position: relative; }
  .button { width: 28px; height: 28px; display: grid; place-items: center; color: var(--icon); border-radius: 8px; }
  .menu { position: absolute; right: 0; top: 32px; min-width: 190px; padding: 5px; border-radius: 10px; background: #2c2c2b; box-shadow: 0 0 0 0.5px rgba(255, 255, 255, 0.15), 0 8px 24px rgba(0, 0, 0, 0.5); display: flex; flex-direction: column; z-index: 5; }
  .menu:global(.above) { top: auto; bottom: 32px; }
  .menu button { display: flex; justify-content: space-between; gap: 24px; text-align: left; padding: 4px 10px; border-radius: 6px; font: 400 13px/1.4 var(--sans); transition: none; }
  .menu button:hover:not(:disabled) { background: var(--accent); color: var(--on-accent); }
  .menu button:disabled { color: var(--text-tertiary); }
  .key { color: var(--text-tertiary); }
  .menu button:hover:not(:disabled) .key { color: inherit; opacity: 0.8; }
  .separator { height: 1px; margin: 5px 10px; background: rgba(255, 255, 255, 0.12); }
</style>
