<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import { app, dispatch, onUi } from "../../lib/bridge.svelte.ts";
  import { spoken } from "../../lib/gesture.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import { Echoes } from "../../lib/echo.ts";
  import InkButton from "../../components/InkButton.svelte";
  import Icon from "../../components/Icon.svelte";

  let {
    text,
    placeholder = "Ask Perry anything",
    canSend = true,
    sendLabel = "Send",
    focusOnAppear = false,
    talkGesture,
    onchange,
    onsend,
    onbackground,
    onvoice,
  }: {
    text: string;
    placeholder?: string;
    canSend?: boolean;
    sendLabel?: string;
    focusOnAppear?: boolean;
    talkGesture: string;
    onchange: (text: string) => void;
    onsend: (text: string) => void;
    onbackground?: (text: string) => void;
    onvoice?: () => void;
  } = $props();

  type Request = { action: "record" | "list" } | { action: "run" | "delete"; id: string };
  let request = $state<Request | null>(null);
  const snapshot = $derived(app.state!);
  const busy = $derived(snapshot.session.state.kind !== "idle" || snapshot.home.working_threads.length > 0 ||
    snapshot.background_tasks.running_count > 0 ||
    snapshot.background_tasks.records.some(task => task.needs_ok !== null || task.file_to_approve !== null) ||
    snapshot.notch.entries.some(entry => entry.priority === "approval" || entry.card.kind === "routine_review"));
  const command = $derived(draft.trim().match(/^(?:please +)?(record (?:a (?:new )?)?routine|(?:list|show) (?:my )?routines)[.!]?$/i)?.[1]);

  function confirm() {
    if (!request || busy || !canSend) return;
    if (request.action === "record") dispatch({ type: "routine_toggle_recording" });
    if (request.action === "run") dispatch({ type: "routine_run_library", id: request.id });
    if (request.action === "delete") dispatch({ type: "routine_remove", id: request.id });
    request = null;
    edit("");
    focus();
  }

  let field = $state<HTMLTextAreaElement | null>(null);
  let dropping = $state(false);
  let draft = $state("");
  const echoes = new Echoes();
  $effect.pre(() => {
    if (!echoes.isEcho(text)) {
      draft = text;
      request = null;
    }
  });
  const hasText = $derived(draft.trim().length > 0);

  function edit(value: string) {
    request = null;
    draft = value;
    echoes.typed(value);
    onchange(value);
  }

  export function focus() {
    field?.focus();
  }

  export async function suggest(value: string) {
    if (!draft && canSend) {
      edit(value);
      await tick();
      field?.setSelectionRange(value.length, value.length);
    }
    focus();
  }

  let width = $state(0);
  $effect(() => {
    if (CSS.supports("field-sizing", "content") || !field || !width) return;
    void draft;
    void placeholder;
    field.style.height = "auto";
    field.style.height = `${field.scrollHeight}px`;
  });

  onMount(async () => {
    if (focusOnAppear) {
      await tick();
      field?.focus();
    }
  });
  function focusWhenShown(frames = 60) {
    if (!field || document.activeElement !== document.body) return;
    field.focus();
    if (document.activeElement !== field && frames > 0) requestAnimationFrame(() => focusWhenShown(frames - 1));
  }
  let wasOpen = app.state?.notch.open ?? false;
  $effect(() => {
    const open = app.state?.notch.open ?? false;
    if (open && !wasOpen && focusOnAppear) focusWhenShown();
    wasOpen = open;
  });
  let wasParked = false;
  $effect(() => {
    const notch = app.state?.notch;
    const parked = !!notch && notch.current !== null && notch.shows_interaction;
    if (wasParked && !parked && focusOnAppear) focusWhenShown();
    wasParked = parked;
  });
  function typeAnywhere(event: KeyboardEvent) {
    if (!focusOnAppear || !field || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
    if (event.key.length !== 1 || event.key === " " || document.activeElement !== document.body || field.closest("[inert]")) return;
    field.focus();
  }
  function onwindowfocus() {
    if (focusOnAppear) focusWhenShown();
  }
  onDestroy(onUi((command) => command.kind === "focus_composer" && field?.focus()));

  function submit(send = onsend) {
    if (!hasText || !canSend) return;
    if (command) {
      request = { action: /^record/i.test(command) ? "record" : "list" };
      return;
    }
    send(draft);
    focus();
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
      event.preventDefault();
      if (isSubmit(event)) submit();
    }
  }

  function ondrop(event: DragEvent) {
    dropping = false;
    const files = [...(event.dataTransfer?.files ?? [])] as (File & { path?: string })[];
    const paths = files.map((file) => file.path ?? file.name).filter(Boolean).map((path) => (path.includes(" ") ? `"${path}"` : path));
    if (!paths.length) return;
    event.preventDefault();
    edit([draft.trim(), ...paths].filter(Boolean).join(" ") + " ");
    field?.focus();
  }
</script>

<svelte:window onfocus={onwindowfocus} onkeydown={typeAnywhere} />

{#if request}
  <div class="routines scroll t-body" role="group" aria-label="Routines">
    {#if request.action === "list"}
      <div class="row">
        <strong>{snapshot.home.routines.length ? "Saved routines" : "No saved routines yet."}</strong>
        <InkButton size="small" tier="secondary" label="Close" onclick={() => request = null} />
      </div>
      {#each snapshot.home.routines as routine (routine.id)}
        <div class="row">
          <span>{routine.name}</span>
          <InkButton size="small" tier="secondary" label="Run" disabled={busy} onclick={() => request = { action: "run", id: routine.id }} />
          <InkButton size="small" tier="secondary" label="Delete" disabled={busy} onclick={() => request = { action: "delete", id: routine.id }} />
        </div>
      {/each}
    {:else}
      {@const pending = request}
      {@const selected = snapshot.home.routines.find(entry => "id" in pending && entry.id === pending.id)}
      {#if request.action === "record"}
        <strong>Record a routine?</strong>
        <div>Perry will capture your clicks and typing. You can review the steps before saving.</div>
      {:else if selected}
        <strong>{request.action === "run" ? "Run" : "Delete"} “{selected.name}”?</strong>
        {#if request.action === "run"}
          {#each selected.step_summaries as step}<div>{step}</div>{/each}
        {:else}
          <div>This removes the saved routine from this device.</div>
        {/if}
      {:else}
        <div>This routine is no longer available.</div>
      {/if}
      <div class="row">
        <InkButton size="small" tier="secondary" label="Cancel" onclick={() => request = pending.action === "record" ? null : { action: "list" }} />
        {#if request.action === "record" || selected}
          <InkButton size="small" tier={request.action === "delete" ? "destructive" : "primary"}
            label={request.action === "record" ? "Start recording" : request.action === "run" ? "Run routine" : "Delete routine"}
            disabled={busy || !canSend} onclick={confirm} />
        {/if}
      </div>
    {/if}
    {#if busy}<div role="status">Finish the current task before starting or changing a routine.</div>{/if}
  </div>
{/if}

<div
  class="composer"
  class:dropping
  role="group"
  ondragover={(event) => {
    event.preventDefault();
    dropping = true;
  }}
  ondragleave={() => (dropping = false)}
  {ondrop}
>
  <textarea
    bind:this={field}
    bind:clientWidth={width}
    class="t-input"
    rows="1"
    value={draft}
    {placeholder}
    aria-label={placeholder}
    oninput={(event) => edit(event.currentTarget.value)}
    {onkeydown}
  ></textarea>
  {#if hasText}
    {#if onbackground && !command}
      <button class="rail mic" disabled={!canSend} title="Run in background" aria-label="Run in background" onclick={() => submit(onbackground)}><Icon name="tray.and.arrow.down" /></button>
    {/if}
    <button class="pressable send" disabled={!canSend} title="{sendLabel} (Enter)" aria-label={sendLabel} onclick={() => submit()}><Icon name="arrow.up" size={13} weight="semibold" /></button>
  {:else if onvoice}
    <button class="rail mic" title="{spoken(talkGesture)} to talk" aria-label="Talk to Perry" onclick={onvoice}><Icon name="mic" size={13} /></button>
  {/if}
</div>

<style>
  .routines { max-height: 200px; overflow-wrap: anywhere; padding: 8px; }
  .routines > * + * { margin-top: 8px; }
  .row { display: flex; gap: 8px; align-items: center; justify-content: flex-end; }
  .row span, .row strong { flex: 1; min-width: 0; }
  .composer {
    display: flex;
    align-items: flex-end;
    gap: 10px;
    padding: 8px 8px 8px 16px;
    border-radius: 22px;
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--separator);
    transition: box-shadow var(--panel-state);
  }
  .composer:focus-within { box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--accent) 72%, transparent); }
  .composer.dropping { box-shadow: inset 0 0 0 2px color-mix(in srgb, var(--accent) 80%, transparent); }
  textarea {
    outline: none;
    flex: 1;
    field-sizing: content;
    resize: none;
    border: 0;
    background: transparent;
    padding: 4px 0;
    color: var(--text);
    min-width: 0;
    min-height: 29px;
    max-height: min(calc(6lh + 8px), 24vh);
    overflow-y: auto;
    user-select: text;
    -webkit-user-select: text;
  }
  .send { width: 28px; height: 28px; border-radius: 50%; background: var(--primary); color: var(--on-primary); display: grid; place-items: center; flex: none; }
  .send:hover:not(:disabled) { background: var(--accent); }
  .send:disabled { opacity: 0.45; }
  .mic { width: 28px; height: 28px; border-radius: 8px; color: var(--icon); display: grid; place-items: center; flex: none; }
</style>
