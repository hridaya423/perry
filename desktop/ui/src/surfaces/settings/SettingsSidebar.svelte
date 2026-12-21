<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import Icon from "../../components/Icon.svelte";
  import SymbolTile from "../../components/SymbolTile.svelte";
  import { groups, page, pages } from "./pages.ts";

  const current = $derived(page(app.state!.settings.preferences.settings_tab));
</script>

<nav class="sidebar" aria-label="Settings">
  <button class="pressable back t-body secondary-text" title="Back (Ctrl+[)" onclick={() => dispatch({ type: "select", selection: null })}>
    <Icon name="chevron.left" size={11} /> Back
  </button>
  <div class="groups scroll">
    {#each groups as group}
      <div class="group">
        {#if group.title}<div class="t-section secondary-text heading">{group.title.toUpperCase()}</div>{/if}
        {#each group.pages as id}
          <button class="pressable link t-body" class:selected={current === id} aria-current={current === id} onclick={() => dispatch({ type: "set_preference", key: "perry.settings.tab", value: id })}>
            <SymbolTile icon={pages[id].icon} tint={pages[id].tint} />
            <span>{id === "privacy" ? "Privacy" : pages[id].title}</span>
          </button>
        {/each}
      </div>
    {/each}
  </div>
</nav>

<style>
  .sidebar { display: flex; flex-direction: column; min-height: 0; flex: 1; }
  .back { display: inline-flex; align-items: center; gap: 4px; min-width: 28px; min-height: 28px; padding: 5px 8px; margin: 12px 6px 0; align-self: flex-start; }
  .groups { padding: 8px 8px 24px; display: flex; flex-direction: column; gap: 10px; }
  .group { display: flex; flex-direction: column; gap: 1px; }
  .heading { padding: 0 8px 2px; letter-spacing: 0.4px; }
  .link { display: flex; align-items: center; gap: 10px; padding: 5px 8px; border-radius: var(--radius-control); text-align: left; }
  .link span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .link.selected { background: rgba(255, 255, 255, 0.1); }
</style>
