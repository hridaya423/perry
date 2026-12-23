<script lang="ts">
  import { edge } from "../../lib/motion.ts";
  import type { ThreadRow, Turn } from "../../contract.ts";
  import { trackTranscript } from "../../lib/transcript.ts";
  import { app, dispatch, showNotice } from "../../lib/bridge.svelte.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { formatAnswer } from "../../lib/markdown.ts";
  import { openLink } from "../notch/links.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import WindowControl from "../../components/WindowControl.svelte";
  import Composer from "./Composer.svelte";
  import { onMount, type Snippet } from "svelte";

  let { thread, accessory }: { thread: ThreadRow; accessory?: Snippet } = $props();

  const home = $derived(app.state!.home);
  const working = $derived(thread.is_busy);
  const stopping = $derived(home.stopping_threads.includes(thread.id));
  const queued = $derived(home.queued_follow_ups[thread.id] ?? []);
  const paused = $derived(home.paused_queues.includes(thread.id));
  const remembered = $derived(home.remembered[thread.id] ?? []);
  const pending = $derived(home.pending_questions[thread.id]?.turn_index);
  const error = $derived(home.thread_errors[thread.id]);
  const streaming = $derived(home.streaming_answers[thread.id]);
  const turns = $derived(thread.displayed_turns);
  let copied = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout>;
  let composer = $state<ReturnType<typeof Composer>>();
  let scroller = $state<HTMLDivElement>();
  let following = $state(true);
  let reading: ReturnType<typeof trackTranscript>;

  onMount(() => {
    const id = thread.id;
    reading = trackTranscript(scroller!, home.conversation_positions[id], (latest) => following = latest,
      (position) => dispatch({ type: "scroll", thread: id, position }));
    return () => {
      clearTimeout(copyTimer);
      reading.destroy();
    };
  });

  let first = true;
  $effect(() => {
    if (pending !== undefined && !first) reading.jump();
    first = false;
  });

  function followUps(turn: Turn) {
    const next = { label: "Next steps", prompt: "What should I do next?" };
    if (turn.answer_parts.some((part) => part.kind === "code")) {
      return [{ label: "Explain code", prompt: "Explain this code step by step." }, next];
    }
    if (/^\s*(?:[-*+] |\d+[.)] )/m.test(turn.answer)) {
      return [{ label: "Make checklist", prompt: "Turn that into a checklist." }, next];
    }
    if (turn.answer.length >= 400) return [{ label: "Shorten", prompt: "Summarize that in three sentences." }, next];
    return [{ label: "Show example", prompt: "Give me a concrete example." }, next];
  }

  function actionLabel(verb: string, text: string): string {
    const words = text.split(/\s+/).filter(Boolean);
    const head = words.slice(0, 6).join(" ");
    const clipped = head.slice(0, 60);
    return `${verb}: ${clipped}${words.length > 6 || clipped.length < head.length ? "…" : ""}`;
  }

  async function copy(text: string, key: string) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      showNotice("I couldn’t copy that. Select the text and press Ctrl+C.");
      return;
    }
    clearTimeout(copyTimer);
    copied = key;
    copyTimer = setTimeout(() => (copied = null), 1500);
  }
</script>

{#snippet copyButton(text: string, key: string, label: string)}
  <button class="rail copy t-secondary" aria-label={copied === key ? "Copied" : label} title={label} onclick={() => copy(text, key)}>
    <Icon name={copied === key ? "checkmark" : "doc"} size={11} />
    <span aria-live="polite">{copied === key ? "Copied" : "Copy"}</span>
  </button>
{/snippet}

<div class="conversation">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (keyboard scrolling in WebKitGTK) -->
  <div class="scroll turns-scroll" bind:this={scroller} role="region" aria-label="Conversation" tabindex="0">
    <div class="turns">
      {#each turns as turn, index}
        {@const last = index === turns.length - 1}
        {@const answer = turn.answer || (last ? streaming : "")}
        <div class="turn">
          <div class="question t-body">{turn.question}</div>
          {#if answer}
            <div class="answer">
              {#each turn.answer_parts.length ? turn.answer_parts : [{ kind: "text" as const, text: answer }] as part, partIndex}
                {#if part.kind === "text"}
                  {@const text = part.text}
                  <div class="prose t-body" role="presentation" onclick={openLink} onauxclick={openLink}>{@html formatAnswer(text)}</div>
                {:else}
                  {@const key = `${thread.id}:${index}:${partIndex}`}
                  <div class="code-block">
                    <div class="code-head">{@render copyButton(part.code, key, "Copy code")}</div>
                    <!-- svelte-ignore a11y_no_noninteractive_tabindex (keyboard scrolling in WebKitGTK) -->
                    <div class="code-scroll scroll" role="region" aria-label="Code" tabindex="0"><pre class="t-code">{part.code}</pre></div>
                  </div>
                {/if}
              {/each}
              {#if !last || !working}
                <div class="answer-tools">
                  {@render copyButton(answer, `answer:${index}`, "Copy answer")}
                  {#if last && !thread.draft && !error}
                    {#each followUps(turn) as item}
                      <button class="rail follow t-secondary" title={item.prompt} onclick={() => composer?.suggest(item.prompt)}>{item.label}</button>
                    {/each}
                  {/if}
                </div>
              {/if}
            </div>
          {/if}
        </div>
      {/each}
      {#if remembered.length}
        <div class="remembered t-secondary secondary-text">
          {#each remembered as record (record.id)}
            <div class="memory">
              <span>Remembered: {record.summary}</span>
              <button class="pressable undo" onclick={() => dispatch({ type: "forget_memory", id: record.id })}>Undo</button>
            </div>
          {/each}
        </div>
      {/if}
      {#if thread.waiting_inputs.length}
        <div class="saved">
          <div class="t-row-title saved-title"><Icon name="tray" size={14} /> Saved messages</div>
          <div class="t-body secondary-text">I haven’t sent these. Restore one when you’re ready.</div>
          {#each thread.waiting_inputs as input (input.id)}
            <div class="saved-item">
              <div class="t-body">{input.text}</div>
              <div class="row">
                <InkButton tier="secondary" size="small" label="Restore" disabled={working || !!thread.draft} onclick={() => dispatch({ type: "restore_waiting_input", thread: thread.id, input: input.id })} />
                <InkButton tier="secondary" size="small" destructiveText label="Discard" onclick={() => dispatch({ type: "remove_waiting_input", thread: thread.id, input: input.id })} />
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
  <div class="dock">
    {#if !following}
      <div class="latest"><InkButton tier="secondary" size="small" icon="arrow.down" label="Latest" onclick={() => reading.jump()} /></div>
    {/if}
    {#if queued.length}
      <div class="queue">
        <div class="t-meta secondary-text">{paused ? "Up next · paused" : "Up next"}</div>
        <div class="queue-rows scroll">
          {#each queued as item (item.id)}
            <div class="queued" transition:edge={{ y: 1 }}>
              <span class="t-body queued-text" title={item.text}>{item.text}</span>
              <WindowControl icon="arrow.up" label={actionLabel("Send now", item.text)} title={paused ? "Send this message" : "Stop the current reply and send this now"} onclick={() => dispatch({ type: "send_queued_now", thread: thread.id, id: item.id })} />
              <WindowControl icon="xmark" label={actionLabel("Remove", item.text)} title="Remove this message" onclick={() => dispatch({ type: "remove_queued", thread: thread.id, id: item.id })} />
            </div>
          {/each}
        </div>
      </div>
    {/if}
    {#if working}
      <div class="working">
        <span class="spinner"></span>
        <span class="t-body secondary-text grow" role="status">{stopping ? "Stopping…" : "Working on it"}</span>
        <InkButton tier="secondary" size="small" icon="stop.fill" label="Stop" disabled={stopping} onclick={() => dispatch({ type: "stop", thread: thread.id })} />
      </div>
    {:else if error && (error !== turns.at(-1)?.answer || !thread.draft)}
      {@const last = turns.at(-1)}
      <div class="error t-body secondary-text" role="status">
        {#if error !== last?.answer}<StatusMark kind="attention" /> <span class="grow">{pcKeys(error)}</span>{/if}
        {#if last && !thread.draft}
          <InkButton tier="secondary" size="small" label="Edit question" onclick={() => composer?.suggest(last.question)} />
        {/if}
      </div>
    {/if}
    <Composer
      bind:this={composer}
      text={thread.draft}
      sendLabel={working ? "Queue message" : "Send"}
      placeholder={working ? "Ask a follow-up. I’ll send it next." : "Ask a follow-up"}
      focusOnAppear
      talkGesture={app.state!.settings.preferences.talk_gesture}
      onchange={(text) => dispatch({ type: "draft_changed", thread: thread.id, text })}
      onsend={(text) => dispatch({ type: "send", thread: thread.id, text })}
      onvoice={working ? undefined : () => dispatch({ type: "click_start", for_reply: true })}
    />
    {#if accessory}<div class="accessory">{@render accessory()}</div>{/if}
  </div>
</div>

<style>
  .conversation { container-type: size; flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .turns-scroll { flex: 1; min-height: 0; overscroll-behavior: contain; }
  .turns-scroll:focus-visible, .code-scroll:focus-visible { outline-offset: -2px; }
  .turns { overflow-wrap: anywhere; max-width: 720px; margin: 0 auto; padding: 20px; display: flex; flex-direction: column; gap: 22px; }
  .turn { display: flex; flex-direction: column; gap: 14px; }
  .question { align-self: flex-end; max-width: 92%; padding: 10px 16px; border-radius: var(--radius-card); background: rgba(255, 255, 255, 0.09); user-select: text; -webkit-user-select: text; white-space: pre-wrap; }
  .answer { display: flex; flex-direction: column; gap: 12px; user-select: text; -webkit-user-select: text; }
  .prose { line-height: 1.55; }
  .prose :global(strong) { font-weight: 700; }
  .prose :global(.h1) { font: 600 15px/1.4 var(--sans); }
  .prose :global(.h2) { font: 600 14px/1.4 var(--sans); }
  .prose :global(code) { font-family: var(--mono); background: rgba(255, 255, 255, 0.08); border-radius: 3px; padding: 0 2px; }
  .prose :global(a) { color: var(--accent); }
  .prose :global(.link-failed) { color: var(--caution); }
  .code-block { min-width: 0; border-radius: var(--radius-control); background: var(--surface); }
  .code-head { display: flex; justify-content: flex-end; padding: 2px 4px; }
  .code-scroll { overflow-x: auto; }
  pre { margin: 0; padding: 0 14px 12px; line-height: 1.6; width: max-content; }
  .answer-tools { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; margin: -4px 0 0 -8px; user-select: none; -webkit-user-select: none; }
  .copy, .follow { display: inline-flex; align-items: center; gap: 5px; border-radius: var(--radius-control); padding: 6px 8px; color: var(--text-secondary); }
  .copy:hover, .follow:hover { color: var(--text); }
  .follow { color: var(--accent); }
  .remembered { display: flex; flex-direction: column; gap: 4px; }
  .memory { display: flex; gap: 6px; }
  .undo { color: var(--accent); }
  .saved { display: flex; flex-direction: column; gap: 16px; }
  .saved-title { display: flex; align-items: center; gap: 6px; }
  .saved-item { display: flex; flex-direction: column; gap: 8px; }
  .row { display: flex; gap: 8px; }
  .dock { position: relative; max-width: 720px; width: 100%; margin: 0 auto; padding: 10px 20px 12px; display: flex; flex-direction: column; gap: 8px; }
  .accessory { display: flex; }
  .latest { position: absolute; right: 20px; bottom: 100%; background: var(--canvas); border-radius: 999px; box-shadow: 0 2px 10px #0006; }
  .queue { display: flex; flex-direction: column; gap: 6px; }
  .dock:has(.queue) :global(textarea) { max-height: calc(3lh + 8px); }
  .queue-rows { display: flex; flex-direction: column; gap: 6px; max-height: clamp(42px, 23cqh, 112px); }
  .queued { flex: none; display: flex; align-items: center; gap: 4px; padding: 2px 4px 2px 12px; border-radius: var(--radius-control); background: rgba(255, 255, 255, 0.06); }
  .queued-text { overflow-wrap: anywhere; flex: 1; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .working { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; }
  .error { display: flex; gap: 6px; align-items: center; overflow-wrap: anywhere; max-height: 76px; overflow-y: auto; }
  @container (max-height: 340px) or (max-width: 360px) {
    .dock { gap: 5px; padding: 6px 12px; }
    .turns { padding: 10px 12px; }
    .dock :global(textarea) { max-height: 60px; }
    .error { max-height: 52px; }
  }
</style>
