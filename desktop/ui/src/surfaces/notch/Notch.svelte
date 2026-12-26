<script lang="ts">
  import { app, dispatch, invoke, notice } from "../../lib/bridge.svelte.ts";
  import { CAMERA_INSET, CLOSED, CONTENT_INSET, BOTTOM_INSET, INTERACTION_BAR, SHAPE_CLOSED, SHAPE_OPEN, cap, drawn, shapePath, size, type Surface } from "../../lib/notch.ts";
  import { measureWorkspace } from "../../lib/measure.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { reducedMotion } from "../../lib/platform.ts";
  import { SpringGroup, motion } from "../../lib/spring.ts";
  import WindowControl from "../../components/WindowControl.svelte";
  import Icon from "../../components/Icon.svelte";
  import Peek from "./Peek.svelte";
  import EntryCard from "./EntryCard.svelte";
  import StatusPill from "./StatusPill.svelte";
  import Workspace from "../workspace/Workspace.svelte";
  import Onboarding from "../onboarding/Onboarding.svelte";

  const snapshot = $derived(app.state!);
  const notch = $derived(snapshot.notch);
  const current = $derived(notch.entries.find((entry) => entry.id === notch.current) ?? null);
  const peeking = $derived(notch.peeking && notch.open && !snapshot.home.onboarding_active);
  const showsInteraction = $derived(current !== null && notch.shows_interaction && !(peeking && current.priority === "activity"));
  const onboarding = $derived(snapshot.home.onboarding_active && snapshot.home.sidebar_selection?.kind !== "settings");
  const fillsToBottom = $derived(current === null && !peeking && (snapshot.home.sidebar_selection?.kind === "settings" || !snapshot.home.onboarding_active));

  let windowWidth = $state(innerWidth);
  let windowHeight = $state(innerHeight);
  let pixelRatio = $state(devicePixelRatio);
  let measured = $state<{ surface: Surface; height: number } | null>(null);
  const surface = $derived<Surface>(peeking ? "peek" : showsInteraction ? "focused" : onboarding ? "onboarding" : "workspace");
  let content: HTMLDivElement;
  let workspaceHeight = $state<number | null>(null);
  const selection = $derived(snapshot.home.sidebar_selection);
  const workspace = $derived(selection === null ? "home" : selection.kind === "settings" ? "settings" : null);
  const target = $derived(size(drawn(surface, notch.layout_mode, measured),
    surface === "workspace" ? workspaceHeight : null, cap(windowWidth, windowHeight, surface === "workspace" && workspace !== null), workspace));

  $effect(() => {
    if (surface !== "workspace" || !notch.open) return;
    workspaceHeight = null;
    if (!workspace) {
      dispatch({ type: "measure_workspace", height: null });
      return;
    }
    return measureWorkspace(content, (height) => {
      workspaceHeight = height;
      dispatch({ type: "measure_workspace", height });
    });
  });
  const reduced = reducedMotion();
  const grown = $derived(notch.open || reduced);

  const rest = { width: CLOSED.width, height: CLOSED.height, top: SHAPE_CLOSED.top, bottom: SHAPE_CLOSED.bottom };
  let shape = $state(rest);
  const springs = new SpringGroup(rest, (values) => (shape = values));
  let first = true;
  let wasOpen = false;

  $effect(() => {
    const goal = grown
      ? { width: target.width, height: target.height, top: SHAPE_OPEN.top, bottom: SHAPE_OPEN.bottom }
      : { width: CLOSED.width, height: CLOSED.height, top: SHAPE_CLOSED.top, bottom: SHAPE_CLOSED.bottom };
    const spec = first || reduced ? null : grown !== wasOpen ? (grown ? motion.open : motion.close) : motion.resize;
    const closing = spec === motion.close;
    first = false;
    wasOpen = grown;
    if (!closing) {
      springs.to(goal, spec);
      return;
    }
    const fade = setTimeout(() => springs.to(goal, spec), 100);
    return () => clearTimeout(fade);
  });

  let visible = $state(app.state!.notch.open);
  $effect(() => {
    if (notch.open) {
      visible = true;
      return;
    }
    const settle = setTimeout(() => {
      visible = false;
      (document.activeElement as HTMLElement | null)?.blur();
    }, 450);
    return () => clearTimeout(settle);
  });

  let pill = $state<{ width: number; height: number }>({ width: 0, height: 0 });
  const shows = $derived(notch.open);

  $effect(() => {
    const hit = [];
    if (shows) hit.push({ x: (windowWidth - target.width) / 2, y: 0, width: target.width, height: target.height });
    else if (notch.status_pill && pill.width > 0) hit.push({ x: (windowWidth - pill.width) / 2, y: 0, width: pill.width, height: pill.height });
    invoke("perry_notch_metrics", { metrics: { device_pixel_ratio: pixelRatio, hit } });
  });

  function onresize() {
    windowWidth = innerWidth;
    windowHeight = innerHeight;
  }

  $effect(() => {
    const ratio = matchMedia(`(resolution: ${pixelRatio}dppx)`);
    const changed = () => {
      pixelRatio = devicePixelRatio;
      onresize();
    };
    ratio.addEventListener("change", changed, { once: true });
    return () => ratio.removeEventListener("change", changed);
  });

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Escape" && !event.defaultPrevented) dispatch({ type: "escape" });
  }

  const contentLeft = $derived(Math.round(((windowWidth - target.width) / 2) * pixelRatio) / pixelRatio);
  const left = $derived(contentLeft + (target.width - shape.width) / 2);
  const path = $derived(shapePath(shape.width, shape.height, shape.top, shape.bottom, left));
  const clip = $derived(shapePath(shape.width, shape.height, shape.top, shape.bottom, (target.width - shape.width) / 2));
  const crown = CAMERA_INSET + 8;
</script>

<svelte:window {onresize} {onkeydown} onpointerdown={() => { if (shows && !document.hasFocus()) invoke("perry_notch_focus", {}); }} />

{#if notch.status_pill && !shows}
  <StatusPill pill={notch.status_pill} bind:size={pill} />
{/if}

<div class="notch" class:hidden={!visible} aria-hidden={!shows}>
  <svg class="surface" width={windowWidth} height={windowHeight} aria-hidden="true">
    <defs>
      <linearGradient id="crown" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2={crown + 80}>
        <stop offset={crown / (crown + 80)} stop-color="#000" />
        <stop offset="1" stop-color="#000" stop-opacity="0" />
      </linearGradient>
      <linearGradient id="rim" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2={shape.height}>
        <stop offset="0" stop-color="#fff" stop-opacity="0" />
        <stop offset="1" stop-color="#fff" stop-opacity="0.16" />
      </linearGradient>
    </defs>
    <path d={path} fill="var(--canvas)" class:lifted={notch.open} class="body" />
    <path d={path} fill="url(#crown)" />
    <path d={path} fill="none" stroke="url(#rim)" stroke-width="1" />
  </svg>

  <div
    bind:this={content}
    class="content"
    class:shown={notch.content_shown}
    class:reduced
    style="left: {contentLeft}px; width: {target.width}px; height: {target.height}px; clip-path: path('{clip}'); padding: 0 {CONTENT_INSET}px {fillsToBottom ? 0 : BOTTOM_INSET}px"
  >
    <div style="height: {CAMERA_INSET}px; flex: none"></div>
    {#if notice.text}<div class="notice t-secondary" role="status">{pcKeys(notice.text)}</div>{/if}
    {#if !peeking && current && current.card.kind !== "voice" && notch.shows_interaction}
      <div class="bar" style="height: {INTERACTION_BAR}px">
        <WindowControl icon="chevron.left" label="Back to Perry" onclick={() => dispatch({ type: "show_workspace" })} />
        <WindowControl icon="chevron.up" label="Collapse" onclick={() => dispatch({ type: "collapse_notch" })} />
      </div>
    {/if}
    <div class="host">
      {#if !showsInteraction || current?.preserves_workspace}
        <div class="workspace" class:parked={showsInteraction} inert={showsInteraction}>
          {#if peeking}
            <div class="fit scroll"><Peek onheight={(height) => { measured = { surface: "peek", height }; dispatch({ type: "measure_peek", height }); }} /></div>
          {:else if onboarding}
            <div class="fit scroll"><Onboarding onheight={(height) => { measured = { surface: "onboarding", height }; dispatch({ type: "measure_onboarding", height }); }} /></div>
          {:else}
            <Workspace />
          {/if}
        </div>
      {/if}
      {#if showsInteraction && current}
        <EntryCard entry={current} onheight={(height) => (measured = { surface: "focused", height })} />
      {/if}
    </div>
    {#if current && !notch.shows_interaction && !peeking}
      <div class="back-to-task">
        <button class="pressable link t-secondary" onclick={() => dispatch({ type: "show_interaction" })}>
          <Icon name="arrow.up.right" size={11} /> Back to task
        </button>
      </div>
    {/if}
  </div>
</div>

<style>
  .notice { position: absolute; left: 50%; bottom: 18px; transform: translateX(-50%); z-index: 8; padding: 7px 14px; border-radius: 999px; background: var(--chip); color: var(--text); width: max-content; max-width: calc(100% - 32px); text-align: center; overflow-wrap: anywhere; box-shadow: 0 4px 16px rgba(0, 0, 0, 0.4); }
  .notch { position: fixed; inset: 0; }
  .notch.hidden { visibility: hidden; }
  .surface { position: absolute; left: 0; top: 0; overflow: visible; }
  .body { transition: filter 0.2s; }
  .body.lifted { filter: drop-shadow(0 1px 1px rgba(0, 0, 0, 0.35)) drop-shadow(0 8px 9px rgba(0, 0, 0, 0.45)); }
  .content {
    position: absolute;
    top: 0;
    display: flex;
    flex-direction: column;
    opacity: 0;
    transform: translateY(-8px);
    transition: opacity 0.1s var(--ease-out), transform 0.1s var(--ease-out);
  }
  .content.shown { opacity: 1; transform: none; transition: opacity 0.16s var(--ease-out) 0.04s, transform 0.16s var(--ease-out) 0.04s; }
  .content.reduced { transform: none; }
  .bar { display: flex; align-items: center; justify-content: space-between; flex: none; padding: 0 12px; }
  .host { flex: 1; min-height: 0; position: relative; display: flex; flex-direction: column; }
  .workspace { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .fit { flex: 1; min-height: 0; overflow-x: hidden; }
  .workspace.parked { position: absolute; width: 0; height: 0; overflow: hidden; opacity: 0; }
  .back-to-task { display: flex; justify-content: flex-end; padding-top: 8px; flex: none; }
  .link { display: inline-flex; align-items: center; gap: 4px; color: var(--accent); }
</style>
