<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";

  let { id }: { id: string | null } = $props();
  const home = $derived(app.state!.home);
  const perry = $derived(id ? home.perrys.find((entry) => entry.id === id) ?? null : null);
  const memory = $derived(perry ? home.remembered[perry.id] ?? [] : []);
  const cadences = [
    { id: "on_request", label: "Only when you ask" },
    { id: "once", label: "Once" },
    { id: "daily", label: "Every day" },
    { id: "interval", label: "Every few hours" },
  ];
  let job = $state("");
  let name = $state("");
  let cadence = $state("on_request");
  $effect(() => {
    job = perry?.job ?? "";
    name = perry?.name ?? "";
  });
</script>

<div class="page scroll">
  <div class="unavailable t-secondary" role="note"><StatusMark kind="attention" /> This version of Perry can’t save or delete helpers yet.</div>
  <section>
    <textarea class="t-body" placeholder="What should this helper do?" aria-label="What to do" bind:value={job}></textarea>
    <label class="row"><span class="t-body">Name</span><input class="t-body" placeholder="Optional" bind:value={name} /></label>
  </section>
  <section>
    <div class="t-section secondary-text">When it runs</div>
    <label class="row">
      <span class="t-body">Runs</span>
      <select class="t-body" bind:value={cadence}>
        {#each cadences as option}<option value={option.id}>{option.label}</option>{/each}
      </select>
    </label>
    {#if cadence === "on_request"}<div class="t-secondary secondary-text">Open this helper and ask it anything. It keeps its own conversation and memory.</div>{/if}
  </section>
  {#if perry}
    <section>
      <div class="t-section secondary-text">Memory</div>
      <div class="t-secondary secondary-text">Notes this helper keeps between runs. Perry uses them only when memory is on in Settings.</div>
      {#each memory as note (note.id)}
        <div class="row"><span class="t-body grow">{note.summary}</span><button class="pressable t-body secondary-text" onclick={() => dispatch({ type: "forget_memory", id: note.id })}>Forget</button></div>
      {/each}
    </section>
    <section>
      <button class="danger t-body" disabled>Delete…</button>
    </section>
  {/if}
  <div class="footer">
    <InkButton label={perry ? "Save" : "Create helper"} disabled />
  </div>
</div>

<style>
  .page > * { flex: none; }
  .page { flex: 1; min-height: 0; padding: 20px; display: flex; flex-direction: column; gap: 18px; max-width: 560px; }
  section { display: flex; flex-direction: column; gap: 8px; }
  .row { display: flex; align-items: center; gap: 12px; }
  .row > span:first-child { width: 60px; }
  .grow { flex: 1; width: auto !important; }
  textarea, input, select { padding: 7px 9px; border-radius: 8px; background-color: var(--surface); border: 1px solid var(--separator); color: var(--text); user-select: text; -webkit-user-select: text; }
  textarea { min-height: 72px; }
  input, select { flex: 1; }
  .danger { color: var(--danger); align-self: flex-start; }
  .danger:disabled { opacity: 0.45; }
  .unavailable { display: flex; align-items: center; gap: 8px; padding: 10px 12px; border-radius: var(--radius-control); background: var(--surface); }
  .footer { display: flex; justify-content: flex-end; }
</style>
