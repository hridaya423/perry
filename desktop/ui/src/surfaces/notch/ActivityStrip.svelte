<script lang="ts">
  import { edge } from "../../lib/motion.ts";
  import { onDestroy, tick } from "svelte";
  import { app, dispatch, onUi } from "../../lib/bridge.svelte.ts";
  import { pcKeys, spoken } from "../../lib/gesture.ts";
  import { riskLabel, tierColor } from "../../lib/tint.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import type { Face } from "../../lib/character.ts";
  import FaceTile from "../../components/FaceTile.svelte";
  import Chip from "../../components/Chip.svelte";
  import InkButton from "../../components/InkButton.svelte";

  const activity = $derived(app.state!.activity);
  const talk = $derived(app.state!.settings.preferences.talk_gesture);
  let now = $state(Date.now() / 1000);
  const timer = setInterval(() => (now = Date.now() / 1000), 1000);
  onDestroy(() => clearInterval(timer));
  onDestroy(onUi((command) => command.kind === "focus_steering_field" && focusSteering()));

  let steering = $state("");
  let typing = $state(false);
  let field = $state<HTMLInputElement | null>(null);

  const tint = $derived(
    activity.phase === "failed" || activity.phase === "confirming" ? "var(--caution)" : activity.phase === "paused" ? "var(--icon)" : "var(--accent)",
  );
  const face = $derived<Face>(
    activity.phase === "failed" || activity.phase === "confirming"
      ? "wide"
      : activity.phase === "paused"
        ? "asleep"
        : activity.phase === "reporting" || activity.phase === "verifying"
          ? "happy"
          : "focused",
  );
  const phaseLabel = $derived(
    ({ idle: "Ready", starting: "Starting", working: "In progress", paused: "Paused", confirming: "Needs your OK", verifying: "Checking", reporting: "Saving", failed: "Failed" } as const)[activity.phase],
  );
  const elapsed = $derived.by(() => {
    if (activity.started_at == null) return null;
    const seconds = Math.max(0, Math.floor(now - activity.started_at));
    return `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
  });
  const emptySteps = $derived(activity.phase === "failed" || activity.phase === "reporting" ? "I didn’t change anything." : "Waiting for the first step.");
  const iconOnly = $derived(!activity.is_expanded);

  async function focusSteering() {
    await tick();
    if (activity.is_expanded && typing) field?.focus();
  }

  function send() {
    const text = steering.trim();
    if (!text || !activity.steering_available) return;
    dispatch({ type: "task_steer", text });
    steering = "";
  }

  const headerValue = $derived(
    [pcKeys(activity.title), phaseLabel, pcKeys(activity.detail) || null, activity.progress === null ? null : `${Math.round(activity.progress * 100)} percent complete`]
      .filter(Boolean)
      .join(", "),
  );
</script>

<div class="strip">
  <button
    class="pressable header"
    aria-label={activity.is_expanded ? "Collapse task details" : "Expand task details"}
    title={headerValue}
    onclick={() => dispatch({ type: "toggle_strip_expanded" })}
  >
    <FaceTile {tint} {face} />
    <span class="column">
      <span class="title-row">
        <span class="t-row-title title" class:clamp={!activity.is_expanded}>{pcKeys(activity.title)}</span>
        {#if activity.tier}
          <span class="risk t-section" style="--tier: {tierColor(activity.tier)}">{riskLabel(activity.tier)}</span>
        {/if}
        {#if elapsed}<span class="t-meta secondary-text">{elapsed}</span>{/if}
      </span>
      {#if activity.detail}
        <span class="t-secondary secondary-text" class:clamp={!activity.is_expanded}>{pcKeys(activity.detail)}</span>
      {/if}
      {#if activity.progress !== null}
        <span class="progress"><span style="width: {Math.min(Math.max(activity.progress, 0), 1) * 100}%"></span></span>
      {/if}
    </span>
  </button>
  <div class="controls">
    {#if activity.phase === "working" || activity.phase === "starting"}
      <Chip icon="pause" label="Pause" {iconOnly} aria-label="Pause task" title="Pause before the next step" onclick={() => dispatch({ type: "task_pause" })} />
    {:else if activity.phase === "paused"}
      <Chip
        icon="play"
        label="Resume"
        {iconOnly}
        aria-label={activity.handed_to_human ? "Continue" : "Resume task"}
        title={activity.handed_to_human ? "Replan the remaining work from the current screen" : "Resume the task"}
        onclick={() => dispatch({ type: "task_resume" })}
      />
    {/if}
    {#if activity.take_over_available}
      <Chip icon="hand.raised" label="Take over" {iconOnly} aria-label="Take over this step" title="Pause so you can do the step yourself. Perry replans the rest." onclick={() => dispatch({ type: "task_take_over" })} />
    {/if}
    {#if activity.retry_available}
      <InkButton size="small" label="Try again" title="Run the task again" onclick={() => dispatch({ type: "task_retry" })} />
    {/if}
    {#if activity.stop_available}
      <Chip icon="stop" label="Stop" {iconOnly} destructive aria-label="Stop task" title="Stop the task" onclick={() => dispatch({ type: "task_stop" })} />
    {/if}
  </div>
  {#if activity.is_expanded}
    <div class="details scroll" aria-label="Expanded task details" transition:edge={{ y: -1 }}>
      {#if activity.steps.length === 0}
        {#if !activity.detail || activity.phase === "failed" || activity.phase === "reporting"}
          <span class="t-secondary secondary-text">{emptySteps}</span>
        {/if}
      {:else}
        <span class="t-secondary secondary-text">Steps</span>
        {#each activity.steps as step, index (step.id)}
          <div class="step" aria-label="Task step {index + 1} of {activity.steps.length}">
            <span class="dot" style="background: {tierColor(step.tier)}"></span>
            <span class="step-text">
              <span class="t-chip">{pcKeys(step.summary)}</span>
              <span class="t-secondary secondary-text">{step.reversible ? "Can be undone" : "Can’t be undone"}</span>
              {#if step.verification}
                <span class="t-chip" style="color: {step.verification.startsWith('Checked') ? 'var(--success)' : 'var(--caution)'}">{pcKeys(step.verification)}</span>
              {/if}
            </span>
          </div>
        {/each}
      {/if}
      {#if activity.verification}<span class="t-secondary secondary-text">{pcKeys(activity.verification)}</span>{/if}
    </div>
    {#if activity.steering_available}
      <div class="steering" transition:edge={{ y: 1 }}>
        <div class="steer-row t-secondary tertiary-text">
          <span>{spoken(talk)} to steer</span>
          <span aria-hidden="true">·</span>
          <button
            class="pressable type-link"
            onclick={() => {
              typing = !typing;
              void focusSteering();
            }}>{typing ? "Hide typing" : "Type"}</button
          >
        </div>
        {#if typing}
          <div class="steer-field">
            <input
              bind:this={field}
              bind:value={steering}
              class="field t-secondary"
              placeholder="Steer before the next step"
              aria-label="Steering instruction"
              onkeydown={(event) => isSubmit(event) && send()}
            />
            <InkButton size="small" label="Send" disabled={!steering.trim()} aria-label="Send steering instruction" onclick={send} />
          </div>
        {/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .strip { display: flex; flex-direction: column; gap: 10px; }
  .header { display: flex; align-items: flex-start; gap: 12px; text-align: left; width: 100%; }
  .column { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .title-row { display: flex; align-items: baseline; gap: 6px; min-width: 0; }
  .title { min-width: 0; }
  .clamp { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; will-change: transform; }
  .risk { color: var(--tier); background: color-mix(in srgb, var(--tier) 15%, transparent); padding: 1px 5px; border-radius: 999px; white-space: nowrap; }
  .progress { display: block; height: 4px; border-radius: 2px; background: var(--separator); margin-top: 4px; overflow: hidden; }
  .title-row .t-meta { font-variant-numeric: tabular-nums; }
  .progress span { display: block; height: 100%; border-radius: 2px; background: var(--accent); transition: width var(--smooth); }
  .controls { display: flex; flex-wrap: wrap; gap: 6px; padding-left: 50px; }
  .details { display: flex; flex-direction: column; gap: 6px; max-height: 180px; padding-right: 2px; }
  .step { display: flex; gap: 6px; align-items: flex-start; }
  .dot { width: 7px; height: 7px; border-radius: 50%; margin-top: 4px; flex: none; }
  .step-text { display: flex; flex-direction: column; gap: 2px; }
  .steering { display: flex; flex-direction: column; gap: 6px; }
  .steer-row { display: flex; gap: 6px; align-items: center; }
  .type-link { color: var(--text); font: inherit; }
  .steer-field { display: flex; gap: 6px; align-items: center; }
  .field { flex: 1; height: 24px; padding: 0 8px; border-radius: 6px; background: rgba(255, 255, 255, 0.06); border: 1px solid var(--separator); }
  .field:focus { border-color: var(--accent); }
</style>
