<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import InkButton from "../../components/InkButton.svelte";
  import Switch from "../../components/Switch.svelte";

  const review = $derived(app.state!.routine_review);
  let name = $state(app.state!.routine_review.name);
  let values = $state<Record<string, string>>({ ...app.state!.routine_review.parameter_values });
  const named = $derived(name.trim().length > 0);

  function edit(parameterized = review.parameterized_steps) {
    dispatch({ type: "routine_edit", name, parameterized, values: Object.entries(values) });
  }

  function toggle(index: number) {
    const next = review.parameterized_steps.includes(index) ? review.parameterized_steps.filter((step) => step !== index) : [...review.parameterized_steps, index];
    edit(next);
  }
</script>

<div class="review">
  {#if review.phase === "recording"}
    <div class="recording">
      <div class="row">
        <span class="red"></span>
        <span class="t-headline count">{review.event_count} {review.event_count === 1 ? "step" : "steps"}</span>
        <span class="grow"></span>
        <InkButton label="Done" onclick={() => dispatch({ type: "routine_stop_recording" })} />
      </div>
      <div class="t-secondary secondary-text">Press Esc twice to cancel. Nothing is saved.</div>
    </div>
  {:else if review.phase === "review"}
    <div class="stack">
      <div class="t-headline">Check what I learned.</div>
      <input class="field t-body" placeholder="Name this routine" aria-label="Routine name" bind:value={name} oninput={() => edit()} onkeydown={(event) => isSubmit(event) && named && dispatch({ type: "routine_save" })} />
      <div class="steps scroll">
        {#each review.steps as step, index}
          <div class="step">
            <span class="number t-close">{index + 1}</span>
            <div class="step-text">
              <span class="t-callout">{pcKeys(step.summary)}</span>
              {#if step.requires_human}
                <span class="t-secondary secondary-text">You do this one</span>
              {:else if step.types_text}
                <Switch on={review.parameterized_steps.includes(index)} onchange={() => toggle(index)}>
                  <span class="t-secondary secondary-text">Ask me for this text each time</span>
                </Switch>
              {/if}
            </div>
          </div>
        {/each}
      </div>
      <div class="t-secondary secondary-text">Check each step before you save. I ask for typed text each time it runs unless you turn that off for a step.</div>
      <div class="buttons">
        <InkButton tier="secondary" label="Discard" onclick={() => dispatch({ type: "routine_discard" })} />
        <span class="grow"></span>
        <InkButton tier="secondary" label="Save & try it" disabled={!named} onclick={() => dispatch({ type: "routine_save_and_try" })} />
        <InkButton label="Save routine" disabled={!named} onclick={() => dispatch({ type: "routine_save" })} />
      </div>
    </div>
  {:else}
    <div class="fill">
      <div class="t-headline">Run “{review.name}”</div>
      {#each review.parameter_prompts as parameter}
        <input class="field t-body" placeholder={pcKeys(parameter.prompt)} aria-label={pcKeys(parameter.prompt)} bind:value={values[parameter.name]} oninput={() => edit()} onkeydown={(event) => isSubmit(event) && dispatch({ type: "routine_run" })} />
      {/each}
      <div class="buttons">
        <InkButton tier="secondary" label="Cancel" onclick={() => dispatch({ type: "routine_discard" })} />
        <span class="grow"></span>
        <InkButton label="Run" onclick={() => dispatch({ type: "routine_run" })} />
      </div>
    </div>
  {/if}
</div>

<style>
  .review { display: flex; flex-direction: column; gap: 12px; }
  .recording { display: flex; flex-direction: column; gap: 8px; }
  .row { display: flex; align-items: center; gap: 10px; }
  .red { width: 10px; height: 10px; border-radius: 50%; background: #ff453a; }
  .count { font-variant-numeric: tabular-nums; }
  .grow { flex: 1; }
  .stack { display: flex; flex-direction: column; gap: 14px; }
  .fill { display: flex; flex-direction: column; gap: 6px; }
  .field { height: 26px; padding: 0 8px; border-radius: 6px; background: rgba(255, 255, 255, 0.06); border: 1px solid var(--separator); }
  .field:focus { border-color: var(--accent); }
  .steps { display: flex; flex-direction: column; gap: 10px; max-height: 104px; }
  .step { display: flex; gap: 10px; align-items: baseline; }
  .number { width: 20px; height: 20px; flex: none; border-radius: 50%; background: rgba(255, 255, 255, 0.08); color: var(--text-secondary); display: grid; place-items: center; font-variant-numeric: tabular-nums; }
  .step-text { flex: 1; display: flex; flex-direction: column; gap: 6px; }
  .buttons { display: flex; gap: 8px; }
</style>
