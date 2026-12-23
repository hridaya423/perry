<script lang="ts">
  import type { MenuItem, ShellEvent } from "../../../contract.ts";
  import { app, dispatch, invoke, showNotice } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { isSubmit, onControl } from "../../lib/keys.ts";
  import Character from "../../components/Character.svelte";
  import Choice from "../../components/Choice.svelte";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import WindowControl from "../../components/WindowControl.svelte";

  const guide = $derived(app.state!.guide_controls);

  function item(title: string, event: ShellEvent, enabled = true): MenuItem {
    return { kind: "action", id: JSON.stringify(event), title, enabled, key_equivalent: null };
  }

  function openMenu(event: MouseEvent) {
    const button = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const items = [item("Back", { type: "guide_back" }, guide.can_go_back), item("Find it again", { type: "guide_repoint" }), item("Skip this step", { type: "guide_skip" })];
    invoke("perry_popup_menu", { model: { items }, x: button.left, y: button.bottom + 4 })?.catch((error) => {
      console.error("perry: step menu failed", error);
      showNotice("I couldn’t open the step options. Try again.");
    });
  }

  function onescape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.preventDefault();
    dispatch({ type: "guide_stop" });
  }

  function onkeydown(event: KeyboardEvent) {
    if (!isSubmit(event) || (event.target as HTMLElement).tagName === "INPUT" || onControl(event.target)) return;
    if (guide.input_is_pending && guide.pending_choices.length) dispatch({ type: "guide_choose_input", index: 0 });
    else if (!guide.input_is_pending && !guide.map_is_presented && !guide.has_postcondition) dispatch({ type: "guide_done" });
  }
</script>

<svelte:window {onkeydown} onkeydowncapture={onescape} />

<div class="guide">
  {#if guide.input_is_pending}
    <div class="stack">
      <div class="head">
        <span class="t-title3 grow" role="heading" aria-level="2">{pcKeys(guide.pending_prompt ?? "")}</span>
        <WindowControl icon="xmark" label="Stop guide" onclick={() => dispatch({ type: "guide_stop" })} />
      </div>
      <div class="choices">
        {#each guide.pending_choices as choice, index}
          <Choice label={pcKeys(choice)} isDefault={index === 0} onclick={() => dispatch({ type: "guide_choose_input", index })} />
        {/each}
      </div>
    </div>
  {:else if guide.map_is_presented}
    <div class="map">
      <div class="head">
        <span class="t-title grow" role="heading" aria-level="2">Pick a step to start from</span>
        <WindowControl icon="xmark" label="Stop guide" onclick={() => dispatch({ type: "guide_stop" })} />
      </div>
      <div class="grid">
        {#each guide.marker_captions as caption, index}
          <button class="pressable marker" aria-label="Start at step {index + 1}" title={pcKeys(caption)} onclick={() => dispatch({ type: "guide_select_marker", index })}>{index + 1}</button>
        {/each}
      </div>
    </div>
  {:else}
    <div class="stack">
      <div class="head step-row">
        <Character size={20} />
        <span class="t-chip secondary-text grow" aria-label="Guide step position">Step {guide.step_position}</span>
        <WindowControl icon="xmark" label="Stop guide" onclick={() => dispatch({ type: "guide_stop" })} />
      </div>
      {#if guide.target_label}
        <div class="t-title" aria-label="Current control">{pcKeys(guide.target_label)}</div>
      {/if}
      <div class="actions">
        {#if !guide.has_postcondition}
          <InkButton size="small" label="Done" title="Tell Perry you finished this step" onclick={() => dispatch({ type: "guide_done" })} />
        {/if}
        <InkButton tier="secondary" size="small" icon="cursorarrow.motionlines" label="Do it for me" title="Hand the rest of this task to Perry" onclick={() => dispatch({ type: "guide_take_over" })} />
        <span class="grow"></span>
        <button class="pressable more-button" aria-label="More step options" aria-haspopup="menu" title="More step options" onclick={openMenu}><Icon name="ellipsis" size={13} /></button>
      </div>
    </div>
  {/if}
</div>

<style>
  .guide { display: flex; flex-direction: column; gap: 6px; }
  .stack { display: flex; flex-direction: column; gap: 14px; }
  .map { display: flex; flex-direction: column; gap: 12px; }
  .head { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; min-width: 0; }
  .choices { display: flex; flex-direction: column; gap: 8px; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(36px, 1fr)); gap: 8px; }
  .marker { width: 32px; height: 32px; border-radius: 50%; background: rgba(255, 255, 255, 0.06); box-shadow: inset 0 0 0 1px var(--separator); font: 600 12px/1 var(--sans); font-variant-numeric: tabular-nums; }
  .actions { display: flex; align-items: center; gap: 8px; }
  .more-button { width: 28px; height: 28px; display: grid; place-items: center; color: var(--icon); border-radius: 8px; }
</style>
