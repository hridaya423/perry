<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { modal } from "../../lib/dismiss.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import FileApproval from "../../components/FileApproval.svelte";
  import EmptyState from "../../components/EmptyState.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Icon from "../../components/Icon.svelte";
  import LeadSpinner from "../../components/LeadSpinner.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import type { TaskRow } from "../../contract.ts";

  const tasks = $derived(app.state!.background_tasks);
  let reviewing = $state<string | null>(null);
  const review = $derived(tasks.records.find((record) => record.id === reviewing) ?? null);
  let confirming = $state<{ id: string; kind: "delete" | "undo" } | null>(null);
  const confirmed = $derived(confirming ? (tasks.records.find((record) => record.id === confirming!.id) ?? null) : null);
  const capitalized = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
  const stateLine = (record: TaskRow) => {
    const state = capitalized(record.state ?? "");
    return record.step ? `${state} · step ${record.step[0]} of ${record.step[1]}` : state;
  };
  const lead = (record: TaskRow): { icon: string; tint: string } | null => {
    if (record.recovery) return { icon: "exclamationmark", tint: "var(--caution)" };
    switch (record.state) {
      case "queued":
      case "ready": return { icon: "clock", tint: "var(--icon)" };
      case "paused": return { icon: "pause", tint: "var(--caution)" };
      case "completed": return { icon: "checkmark", tint: "var(--success)" };
      case "blocked": return { icon: "hand.raised", tint: "var(--caution)" };
      case "failed": return { icon: "xmark", tint: "var(--danger)" };
      default: return null;
    }
  };
</script>

<div class="page">
  {#if tasks.persistence_error}
    <div class="issue">
      <div class="t-row-title"><StatusMark kind="attention" /> Couldn’t read saved tasks</div>
      <div class="t-secondary secondary-text">Reopen Perry. Don’t delete the task files.</div>
      <div class="t-secondary secondary-text">{pcKeys(tasks.persistence_error)}</div>
    </div>
  {:else if tasks.records.length === 0}
    <EmptyState title="No tasks running" message="Tasks you start run here while you work." action="Start a task" onaction={() => dispatch({ type: "select", selection: null })} />
  {:else}
    <div class="head">
      <div class="column">
        <span class="t-secondary secondary-text">Tasks are saved on this PC. Perry resumes them only between steps.</span>
        <span class="t-secondary secondary-text">{tasks.running_count} active · {tasks.records.length} saved</span>
      </div>
      {#if tasks.records.filter(record => record.can_resume).length > 1}
        <InkButton tier="secondary" size="small" label="Resume all" onclick={() => dispatch({ type: "bg_resume_all" })} />
      {/if}
    </div>
    <div class="rows scroll">
      {#each tasks.records as record (record.id)}
        {@const disc = lead(record)}
        <div class="row">
          {#if record.state === "running" && !record.recovery}<LeadSpinner />{:else if disc}<span class="disc" aria-hidden="true" style:color={disc.tint} style:background="color-mix(in srgb, {disc.tint} 18%, transparent)"><Icon name={disc.icon} size={13} weight="semibold" /></span>{/if}
          <div class="column grow">
            <span class="t-body medium">{record.goal || record.id}</span>
            {#if record.state}<span class="t-secondary secondary-text tabular">{stateLine(record)}</span>{/if}
            {#if record.recovery}
              <div class="recovery"><span class="t-section">{pcKeys(record.recovery.title)}</span><span class="t-secondary">{pcKeys(record.recovery.message)}</span></div>
            {:else if record.needs_ok}
              <span class="t-meta caution">Needs your OK: {pcKeys(record.needs_ok)}</span>
            {/if}
            {#if !record.recovery && record.message}<span class="t-secondary secondary-text message">{pcKeys(record.message)}</span>{/if}
          </div>
          <div class="actions">
            {#if record.recovery}
              {#if record.is_running}
                <InkButton tier="secondary" size="small" destructiveText label="Stop" aria-label="Stop task {record.goal}" onclick={() => dispatch({ type: "bg_cancel", id: record.id })} />
              {:else}
                <InkButton tier="secondary" size="small" destructiveText label="Delete…" aria-label="Delete task {record.goal}" onclick={() => (confirming = { id: record.id, kind: "delete" })} />
              {/if}
            {:else if record.file_to_approve}
              <InkButton size="small" label="Review file" aria-label="Review file creation for {record.goal}" onclick={() => (reviewing = record.id)} />
              <InkButton tier="secondary" size="small" destructiveText label="Deny" onclick={() => dispatch({ type: "bg_cancel", id: record.id })} />
            {:else if record.is_running && record.step}
              <InkButton tier="secondary" size="small" destructiveText label="Stop" aria-label="Stop task {record.goal}" onclick={() => dispatch({ type: "bg_cancel", id: record.id })} />
            {:else if record.is_running && record.state !== "paused"}
              <InkButton tier="secondary" size="small" label="Pause" aria-label="Pause task {record.goal}" onclick={() => dispatch({ type: "bg_pause", id: record.id })} />
              <InkButton tier="secondary" size="small" destructiveText label="Stop" aria-label="Stop task {record.goal}" onclick={() => dispatch({ type: "bg_cancel", id: record.id })} />
            {:else if record.is_running || record.can_resume}
              <InkButton size="small" label="Resume" aria-label="Resume task {record.goal}" onclick={() => dispatch({ type: "bg_resume", id: record.id })} />
              <InkButton tier="secondary" size="small" destructiveText label="Stop" aria-label="Stop task {record.goal}" onclick={() => dispatch({ type: "bg_cancel", id: record.id })} />
            {:else}
              {#if record.is_undoing}
                <InkButton tier="secondary" size="small" disabled label="Undoing…" />
              {:else if record.undoable_descriptions.length}
                <InkButton tier="secondary" size="small" label="Undo…" aria-label="Undo my changes for {record.goal}" onclick={() => (confirming = { id: record.id, kind: "undo" })} />
              {/if}
              <InkButton tier="secondary" size="small" destructiveText label="Delete…" aria-label="Delete task {record.goal}" onclick={() => (confirming = { id: record.id, kind: "delete" })} />
            {/if}
          </div>
        </div>
      {/each}
    </div>
    <div class="t-secondary secondary-text">Paused tasks may need your approval or their original app before they can continue.</div>
  {/if}
  {#if confirming && confirmed}
    <div class="sheet" role="alertdialog" aria-modal="true" aria-labelledby="task-confirm-title" use:modal={() => (confirming = null)}>
      {#if confirming.kind === "delete"}
        <div class="t-title" id="task-confirm-title">Delete this task and its files?</div>
        <div class="t-body">I’ll delete the saved task and every file it made.</div>
        <span class="grow"></span>
        <div class="buttons">
          <InkButton tier="secondary" size="small" label="Cancel" onclick={() => (confirming = null)} />
          <InkButton tier="secondary" size="small" destructiveText label="Delete task" onclick={() => { dispatch({ type: "bg_discard", id: confirmed.id }); confirming = null; }} />
        </div>
      {:else}
        {@const count = confirmed.undoable_descriptions.length}
        <div class="t-title" id="task-confirm-title">Undo my changes?</div>
        <div class="t-body">I’ll reverse these, in order:</div>
        <div class="contents scroll t-body selectable">{confirmed.undoable_descriptions.join("\n")}</div>
        <div class="t-secondary secondary-text">Anything you changed since stays as it is. I stop at the first conflict.</div>
        <div class="buttons">
          <InkButton tier="secondary" size="small" label="Cancel" onclick={() => (confirming = null)} />
          <InkButton size="small" label="Undo {count} change{count === 1 ? "" : "s"}" onclick={() => { dispatch({ type: "bg_undo", id: confirmed.id }); confirming = null; }} />
        </div>
      {/if}
    </div>
  {/if}
  {#if reviewing}
    <div class="sheet" role="dialog" aria-modal="true" aria-labelledby="create-file-title" use:modal={() => (reviewing = null)}>
      <div class="t-title" id="create-file-title">Create this file?</div>
      {#if review?.file_to_approve}
        <FileApproval file={review.file_to_approve} />
        <div class="buttons">
          <InkButton tier="secondary" size="small" label="Cancel" onclick={() => (reviewing = null)} />
          <InkButton size="small" label="Create file" onclick={() => { dispatch({ type: "bg_approve_workspace", id: review.id, revision: review.revision }); reviewing = null; }} />
        </div>
      {:else}
        <div class="t-body">This request is gone. Go back and review the current task.</div>
        <div class="buttons"><InkButton tier="secondary" size="small" label="Close" onclick={() => (reviewing = null)} /></div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .page { position: relative; flex: 1; min-height: 0; display: flex; flex-direction: column; gap: 14px; padding: 20px; }
  .sheet { position: absolute; inset: 0; display: flex; flex-direction: column; gap: var(--space-section); padding: var(--space-panel); background: var(--canvas); z-index: 1; }
  .contents { flex: 1; min-height: 140px; white-space: pre-wrap; overflow-wrap: anywhere; }
  .selectable { user-select: text; -webkit-user-select: text; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; }
  .head { display: flex; align-items: flex-start; gap: 12px; }
  .column { display: flex; flex-direction: column; gap: 3px; flex: 1; min-width: 0; }
  .grow { flex: 1; overflow-wrap: anywhere; }
  .rows { display: flex; flex-direction: column; gap: 1px; flex: 1; min-height: 0; }
  .row { display: flex; gap: 12px; align-items: flex-start; padding: 9px 0; border-bottom: 1px solid var(--separator); }
  .medium { font-weight: 500; }
  .disc { width: 28px; height: 28px; border-radius: 50%; display: grid; place-items: center; flex: none; }
  .tabular { font-variant-numeric: tabular-nums; }
  .caution { color: var(--caution); }
  .recovery { display: flex; flex-direction: column; gap: 2px; color: var(--text); }
  .message { display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .actions { display: flex; gap: 6px; }
  .issue { display: flex; flex-direction: column; gap: 8px; padding: 12px 0; }
  @container (max-width: 400px) {
    .head { flex-direction: column; gap: 6px; }
    .row { flex-wrap: wrap; gap: 8px 12px; }
    .actions { flex-basis: 100%; flex-wrap: wrap; justify-content: flex-end; }
  }
</style>
