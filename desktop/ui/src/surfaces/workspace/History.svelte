<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { historyDays } from "../../lib/history.ts";
  import EmptyState from "../../components/EmptyState.svelte";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import UnsavedInputs from "./UnsavedInputs.svelte";

  let query = $state("");
  const threads = $derived(app.state!.home.threads);
  const days = $derived(historyDays(threads, query));
  const any = $derived(threads.some((thread) => thread.displayed_turns.length > 0));
  const time = (at: number) => new Date(at * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

  function onescape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !query) return;
    event.preventDefault();
    query = "";
  }
</script>

<div class="page">
  <UnsavedInputs expanded />
  {#if any}
    <label class="search">
      <Icon name="magnifyingglass" size={13} weight="regular" />
      <input class="t-body" placeholder="Search your conversations" aria-label="Search history" bind:value={query} onkeydown={onescape} />
    </label>
  {/if}
  {#if days.length}
    <div class="days scroll">
      {#each days as day (day.day)}
        <div class="day">
          <div class="t-section secondary-text">{day.day}</div>
          {#each day.entries as entry (entry.key)}
            <button class="rail entry" onclick={() => dispatch({ type: "select", selection: { kind: "thread", id: entry.thread } })}>
              <span class="head"><span class="t-body question">{entry.question}</span><span class="t-meta secondary-text">{time(entry.at)}</span></span>
              {#if entry.answer}<span class="t-secondary secondary-text line">{entry.answer}</span>{/if}
            </button>
          {/each}
        </div>
      {/each}
    </div>
    <div class="export">
      <span class="t-secondary secondary-text">Tasks and routines are in the activity log.</span>
      <InkButton tier="secondary" size="small" label="Export log" onclick={() => dispatch({ type: "export_activity_log" })} />
    </div>
  {:else if any}
    <EmptyState face="focused" title="No matches" message="Try another word from the message or the answer." />
  {:else}
    <EmptyState title="No history yet" message="Your conversations with Perry show up here." action="Ask Perry" onaction={() => dispatch({ type: "select", selection: null })} />
  {/if}
</div>

<style>
  .page { flex: 1; min-height: 0; display: flex; flex-direction: column; gap: 14px; padding: 20px; }
  .search { display: flex; align-items: center; gap: 6px; padding: 6px 9px; border-radius: var(--radius-control); background: var(--surface); color: var(--icon); }
  .search:focus-within { box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--accent) 70%, transparent); }
  .search input { flex: 1; border: 0; background: transparent; color: var(--text); padding: 0; outline: none; user-select: text; -webkit-user-select: text; }
  .days { flex: 1; min-height: 0; display: flex; flex-direction: column; gap: 16px; }
  .day { display: flex; flex-direction: column; gap: 2px; }
  .entry { display: flex; flex-direction: column; gap: 2px; flex: none; padding: 7px 8px; border-radius: var(--radius-control); text-align: left; }
  .head { display: flex; align-items: baseline; gap: 8px; }
  .question { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .export { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
</style>
