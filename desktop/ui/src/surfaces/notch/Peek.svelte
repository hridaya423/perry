<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { pcKeys, spoken } from "../../lib/gesture.ts";
  import { measure } from "../../lib/measure.ts";
  import { helperTint } from "../../lib/tint.ts";
  import Character from "../../components/Character.svelte";
  import FaceTile from "../../components/FaceTile.svelte";
  import SymbolTile from "../../components/SymbolTile.svelte";
  import TypingDots from "../../components/TypingDots.svelte";
  import WindowControl from "../../components/WindowControl.svelte";
  import Conversation from "../workspace/Conversation.svelte";

  let { onheight }: { onheight: (height: number) => void } = $props();

  const state = $derived(app.state!);
  const rows = $derived(state.notch.peek_rows);
  const preferences = $derived(state.settings.preferences);
  const thread = $derived(state.home.threads.find((thread) => thread.id === state.notch.peek_thread) ?? null);

  function onescape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !thread) return;
    event.preventDefault();
    dispatch({ type: "peek_back" });
  }
</script>

<svelte:window onkeydowncapture={onescape} />

<div class="peek" use:measure={onheight}>
  {#if thread}
    <div class="conversation-head">
      <WindowControl icon="chevron.left" label="Back" onclick={() => dispatch({ type: "peek_back" })} />
      <span class="t-row-title title">{thread.title || thread.displayed_turns.at(-1)?.question || "Conversation"}</span>
      <WindowControl icon="arrow.up.left.and.arrow.down.right" label="Open in Perry" onclick={() => dispatch({ type: "peek_expand" })} />
    </div>
    <div class="conversation">{#key thread.id}<Conversation {thread} />{/key}</div>
  {:else}
    {#if rows.length === 0}
      <div class="welcome">
        <span class="mark"><Character size={30} /></span>
        <div class="t-heading">{spoken(preferences.talk_gesture)} and ask me anything</div>
        <div class="t-secondary secondary-text">{spoken(preferences.type_gesture)} to type</div>
      </div>
    {:else}
      <div class="rows">
        {#each rows as row (row.id)}
          <button class="pressable row" aria-label="{pcKeys(row.title)}. {pcKeys(row.status)}" onclick={() => dispatch({ type: "peek_open", row: row.id })}>
            {#if row.kind.kind === "needs_you"}
              <FaceTile tint="var(--caution)" face="wide" />
            {:else if row.kind.kind === "task" && row.kind.working}
              <FaceTile face="focused" />
            {:else if row.kind.kind === "task" || row.kind.kind === "setup"}
              <FaceTile face="happy" />
            {:else if row.kind.kind === "perry"}
              <FaceTile tint={helperTint(row.id)} face="open" />
            {:else}
              <SymbolTile icon="lightbulb.fill" tint="var(--tint-peach)" size={38} />
            {/if}
            <span class="text">
              <span class="t-row-title line">{pcKeys(row.title)}</span>
              <span class="t-secondary secondary-text line">{pcKeys(row.status)}</span>
            </span>
            {#if row.kind.kind === "task" && row.kind.working}
              <TypingDots />
            {:else if row.kind.kind === "needs_you"}
              <span class="review t-chip">Review</span>
            {/if}
          </button>
        {/each}
      </div>
    {/if}
    <div class="footer">
      {#if rows.length > 0}<span class="t-secondary tertiary-text">{spoken(preferences.talk_gesture)} to talk</span>{/if}
      <span class="spacer"></span>
      <WindowControl icon="square.grid.2x2" label="Apps" onclick={() => dispatch({ type: "peek_apps" })} />
      <WindowControl icon="gearshape" label="Settings" onclick={() => dispatch({ type: "peek_settings" })} />
      <WindowControl icon="arrow.up.left.and.arrow.down.right" label="Open Perry" onclick={() => dispatch({ type: "peek_expand" })} />
    </div>
  {/if}
</div>

<style>
  .peek { padding: 12px 24px 2px; display: flex; flex-direction: column; gap: 10px; }
  .welcome { display: flex; flex-direction: column; align-items: center; gap: 6px; padding-top: 4px; text-align: center; }
  .mark { padding-bottom: 4px; }
  .rows { display: flex; flex-direction: column; gap: 2px; }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 6px;
    margin: 0 -6px;
    border-radius: var(--radius-card);
    text-align: left;
    transition: background-color var(--snap), opacity var(--snap), transform var(--snap);
  }
  .row:hover { background: rgba(255, 255, 255, 0.08); }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  /* WebKitGTK leaves overflow-clipped text unpainted after the notch window grows unless it has its own layer. */
  .line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; will-change: transform; }
  .review { height: 26px; padding: 0 12px; display: inline-flex; align-items: center; border-radius: 13px; background: var(--primary); color: var(--on-primary); }
  .footer { display: flex; align-items: center; gap: 2px; padding-left: 6px; }
  .spacer { flex: 1; }
  .conversation-head { display: flex; align-items: center; gap: 4px; margin: 0 -6px; }
  .title { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; will-change: transform; }
  .conversation { height: 260px; margin: 0 -16px; display: flex; flex-direction: column; }
</style>
