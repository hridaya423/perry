<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { system } from "../../lib/platform.ts";
  import { popover } from "../../lib/popover.ts";
  import EmptyState from "../../components/EmptyState.svelte";
  import Icon from "../../components/Icon.svelte";

  const piles = $derived(app.state!.home.file_piles);
  const shown = $derived(piles.filter((pile) => pile.files.length > 0));
  const manager = system === "windows" ? "File Explorer" : "Files";
  let menu = $state<{ path: string; x: number; y: number } | null>(null);

  onMount(() => dispatch({ type: "list_files" }));

  function open(path: string) {
    menu = null;
    dispatch({ type: "open_file", path });
  }

  function reveal(path: string) {
    menu = null;
    dispatch({ type: "reveal_file", path });
  }
</script>

<svelte:window onclick={() => (menu = null)} />

{#if shown.length === 0}
  <div class="page">
    <EmptyState title="No files yet" message="Files Perry makes for you show up here." action={piles.length ? `Open in ${manager}` : undefined} onaction={() => dispatch({ type: "open_files_folder" })} />
  </div>
{:else}
  <div class="scroll">
    {#each shown as pile (pile.root)}
      <div class="t-row-title label">{pile.label}</div>
      <div class="grid">
        {#each pile.files as file (file.path)}
          <button
            class="rail item"
            title={file.path}
            aria-label={file.name}
            ondblclick={() => open(file.path)}
            onkeydown={(event) => event.key === "Enter" && open(file.path)}
            oncontextmenu={(event) => {
              event.preventDefault();
              const item = event.currentTarget;
              item.focus();
              const box = item.getBoundingClientRect();
              const keyboard = event.clientX === 0 && event.clientY === 0;
              menu = { path: file.path, x: Math.min(keyboard ? box.left : event.clientX, innerWidth - 200), y: Math.min(keyboard ? box.bottom : event.clientY, innerHeight - 80) };
            }}
          >
            <Icon name="doc.fill" size={36} />
            <span class="t-secondary name">{file.name}</span>
          </button>
        {/each}
      </div>
    {/each}
  </div>
{/if}

{#if menu}
  {@const path = menu.path}
  {#key menu}
  <div class="menu t-body" style="left:{menu.x}px; top:{menu.y}px" role="menu" use:popover={() => (menu = null)}>
    <button role="menuitem" onclick={() => reveal(path)}>Show in {manager}</button>
    <button role="menuitem" onclick={() => open(path)}>Open</button>
  </div>
  {/key}
{/if}

<style>
  .page { flex: 1; display: flex; padding: 20px; }
  .scroll { flex: 1; overflow-y: auto; padding: 20px; display: flex; flex-direction: column; gap: 12px; }
  .label { color: var(--text); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(90px, 1fr)); gap: 12px; }
  .item { width: 90px; display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 6px 2px; border-radius: 8px; color: var(--icon); }
  .item:focus-visible { background: rgba(255, 255, 255, 0.06); }
  .name { color: var(--text); text-align: center; overflow: hidden; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; word-break: break-word; }
  .menu { position: fixed; z-index: 10; min-width: 160px; padding: 4px; border-radius: 8px; background: var(--surface); border: 1px solid var(--separator); display: flex; flex-direction: column; }
  .menu button { text-align: left; padding: 6px 10px; border-radius: 5px; color: var(--text); transition: none; }
  .menu button:hover { background: var(--chip); }
</style>
