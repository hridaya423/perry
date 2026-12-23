<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import type { InterviewView, MemoryService } from "../../../contract.ts";
  import { Echoes } from "../../lib/echo.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import Chip from "../../components/Chip.svelte";
  import Icon from "../../components/Icon.svelte";
  import Beat from "./Beat.svelte";
  import Footer from "./Footer.svelte";
  import Primary from "./Primary.svelte";
  import Progress from "./Progress.svelte";

  const view = $derived(app.state!.onboarding.interview as InterviewView);
  const listening = $derived(app.state!.onboarding.listening);
  const step = $derived(view.step);
  const questions = ["What’s your work?", "Which apps do you use most?", "What do you want to learn first?"];
  let typing = $state(false);
  let draft = $state("");
  const echoes = new Echoes();
  $effect.pre(() => {
    if (!echoes.isEcho(view.draft)) draft = view.draft;
  });
  const stepKind = $derived(step.kind);
  $effect(() => {
    typing = false;
    if (stepKind === "done") dispatch({ type: "onb_skip" });
  });
  function sync(event: Event & { currentTarget: HTMLInputElement | HTMLTextAreaElement }) {
    draft = event.currentTarget.value;
    echoes.typed(draft);
    dispatch({ type: "iv_draft", text: draft });
  }
  const services: MemoryService[] = ["ChatGPT", "Claude"];
  const workChips = ["Student", "Designer", "Developer", "Founder"];
  const empty = $derived(!draft.trim());
  const submitAnswer = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing || event.keyCode === 229) return;
    event.preventDefault();
    if (!isSubmit(event) || empty || view.thinking) return;
    dispatch({ type: "iv_answer", text: draft });
  };
  const question = $derived(step.kind === "question" ? (step.index === 0 ? "Tell me about yourself." : questions[step.index - 1] ?? questions[2]) : "");
  const hint = $derived(step.kind === "question" && step.index === 0 ? "What do you do, and what do you want to learn first?" : view.reaction ? pcKeys(view.reaction) : undefined);
</script>

{#snippet spokenAnswer()}
  <div class="heard t-input" class:filled={draft}>
    <span class="mic" class:on={listening}><Icon name={listening ? "waveform" : "mic.fill"} size={13} /></span>
    <span class="words" class:tertiary-text={!draft}>{draft || (listening ? "Listening…" : view.thinking ? "Thinking…" : "Choose Type to answer.")}</span>
  </div>
{/snippet}

{#if step.kind === "pronounce"}
  <Beat title="Did I say {view.facts.name} right?" message={typing ? "Type it the way it sounds." : undefined}>
    {#snippet detail()}
      <div class="pill" class:typing>
        <button class="pressable speak" title="Hear Perry say your name" aria-label="Hear Perry say your name" onclick={() => dispatch({ type: "iv_say_name" })}><Icon name="speaker.wave.2" size={13} /></button>
        {#if typing}
          <input class="t-input bare" placeholder="For example, Hrid-yah" value={draft} oninput={sync} onkeydown={(event) => isSubmit(event) && !empty && dispatch({ type: "iv_confirm_pronunciation" })} {@attach (node) => node.focus()} />
        {/if}
      </div>
    {/snippet}
    {#snippet actions()}
      <Footer>
        {#snippet primary()}<Primary title={typing ? "Save" : "Yes"} disabled={typing && empty} onclick={() => dispatch({ type: "iv_confirm_pronunciation" })} />{/snippet}
        {#snippet trailing()}{#if !typing}<button class="link link-text" onclick={() => (typing = true)}>Not quite</button>{/if}{/snippet}
      </Footer>
    {/snippet}
  </Beat>
{:else if step.kind === "question"}
  <Beat title={question} message={hint}>
    {#snippet detail()}
      <div class="stack">
        {#if typing}
          <div class="answer" class:active={listening}>
            <textarea class="t-input bare" rows="1" placeholder={listening ? "Listening…" : "Type or tap the mic"} value={draft} oninput={sync} onkeydown={submitAnswer} {@attach (node) => node.focus()}></textarea>
            <span class="mic" class:on={listening}><Icon name={listening ? "waveform" : "mic"} size={13} /></span>
          </div>
        {:else}
          {@render spokenAnswer()}
        {/if}
        {#if step.index === 1}
          <div class="chips">{#each workChips as option}<Chip label={option} onclick={() => dispatch({ type: "iv_answer", text: option })} />{/each}</div>
        {/if}
        {#if step.index === 0}<div class="t-secondary tertiary-text">I keep notes on this PC. You can delete them any time.</div>{/if}
      </div>
    {/snippet}
    {#snippet actions()}
      <Footer>
        {#snippet leading()}<span class="dots"><Progress current={step.index} count={view.question_count} /></span>{/snippet}
        {#snippet primary()}{#if !listening && (typing || view.thinking || !empty)}<Primary title={view.thinking ? "Thinking…" : "Continue"} disabled={view.thinking || empty} onclick={() => dispatch({ type: "iv_answer", text: draft })} />{/if}{/snippet}
        {#snippet trailing()}
          <span class="pair">
            {#if !typing}<button class="link link-text" disabled={view.thinking} onclick={() => (typing = true)}>Type</button>{/if}
            <button class="link link-text" disabled={view.thinking} onclick={() => dispatch({ type: "iv_answer", text: null })}>Skip</button>
          </span>
        {/snippet}
      </Footer>
    {/snippet}
  </Beat>
{:else if step.kind === "import_offer"}
  <Beat title="Do you use ChatGPT or Claude?" message="I can open it and read what it remembers about you.">
    {#snippet detail()}
      <div class="stack">
        <div class="chips">{#each services as service}<Chip label={service} onclick={() => dispatch({ type: "iv_choose_import", service })} />{/each}</div>
        {@render spokenAnswer()}
      </div>
    {/snippet}
    {#snippet actions()}
      <Footer>{#snippet primary()}<button class="link link-text" onclick={() => dispatch({ type: "iv_choose_import", service: null })}>Neither</button>{/snippet}</Footer>
    {/snippet}
  </Beat>
{:else if step.kind === "import_consent"}
  <Beat title="Can I open {step.service} and read your memory?" message="I’ll open its memory page and read it. I won’t change anything.">
    {#snippet detail()}{@render spokenAnswer()}{/snippet}
    {#snippet actions()}
      <Footer>
        {#snippet primary()}<Primary title="Open {step.service}" onclick={() => dispatch({ type: "iv_allow_import", allowed: true })} />{/snippet}
        {#snippet trailing()}<button class="link link-text" onclick={() => dispatch({ type: "iv_allow_import", allowed: false })}>Not now</button>{/snippet}
      </Footer>
    {/snippet}
  </Beat>
{:else if step.kind === "importing"}
  <Beat title="Reading what {step.service} remembers…" message="If it asks you to sign in, sign in and I’ll carry on.">
    {#snippet detail()}<span class="spinner" role="progressbar" aria-label="Reading"></span>{/snippet}
    {#snippet actions()}
      <Footer>{#snippet primary()}<button class="link link-text" onclick={() => dispatch({ type: "iv_cancel_import" })}>Skip</button>{/snippet}</Footer>
    {/snippet}
  </Beat>
{:else if step.kind === "summary"}
  <Beat title="Did I get that right?" message={view.thinking ? "Fixing it…" : undefined}>
    {#snippet detail()}
      <div class="stack">
        <div class="summary scroll">
          {#each view.summary_lines as line}<div class="t-body">{line}</div>{/each}
          {#each view.notes as note (note.id)}
            <label class="note t-body"><input type="checkbox" checked={note.kept} onchange={() => dispatch({ type: "iv_toggle_note", id: note.id })} /> {note.fact.text}</label>
          {/each}
        </div>
        {#if typing}
          <input class="t-input field" placeholder="What should I change?" value={draft} oninput={sync} onkeydown={(event) => isSubmit(event) && !empty && !view.thinking && dispatch({ type: "iv_correct", text: draft })} {@attach (node) => node.focus()} />
        {:else}
          {@render spokenAnswer()}
        {/if}
      </div>
    {/snippet}
    {#snippet actions()}
      <Footer>
        {#snippet primary()}
          {#if !listening}
            {#if typing}<Primary title="Save" disabled={view.thinking || empty} onclick={() => dispatch({ type: "iv_correct", text: draft })} />
            {:else}<Primary title="That’s right" disabled={view.thinking} onclick={() => dispatch({ type: "iv_confirm_summary" })} />{/if}
          {/if}
        {/snippet}
        {#snippet trailing()}{#if !typing}<button class="link link-text" onclick={() => (typing = true)}>Type</button>{/if}{/snippet}
      </Footer>
    {/snippet}
  </Beat>
{/if}

<style>
  .stack { display: flex; flex-direction: column; align-items: center; gap: 12px; }
  .bare { background: transparent; border: 0; outline: none; padding: 0; color: var(--text); text-align: left; user-select: text; -webkit-user-select: text; }
  .pill { display: flex; align-items: center; gap: 8px; height: 44px; padding: 0 10px; margin: 0 auto; width: fit-content; border-radius: var(--radius-panel); }
  .pill.typing { width: 360px; max-width: 100%; background: var(--surface); }
  .pill .bare { flex: 1; min-width: 0; }
  .speak { width: 28px; height: 28px; display: grid; place-items: center; color: var(--accent); flex: none; }
  .answer { display: flex; align-items: center; gap: 8px; width: 360px; max-width: 100%; min-height: 44px; padding: 6px 6px 6px 16px; border-radius: var(--radius-panel); background: var(--surface); box-shadow: inset 0 0 0 1px var(--separator); transition: box-shadow var(--panel-state); }
  .answer:focus-within, .answer.active { box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 50%, transparent); }
  .answer textarea { flex: 1; min-width: 0; resize: none; field-sizing: content; max-height: 105px; min-height: 20px; line-height: 1.4; }
  .mic { width: 28px; height: 28px; display: grid; place-items: center; color: var(--icon); flex: none; }
  .mic.on { color: var(--accent); }
  .heard { display: flex; align-items: flex-start; gap: 10px; min-height: 44px; text-align: left; }
  .heard.filled { width: 360px; max-width: 100%; }
  .words { flex: 1; padding-top: 6px; }
  .heard:not(.filled) .words { flex: none; }
  .chips { display: flex; justify-content: center; flex-wrap: wrap; gap: 6px; }
  .dots { padding-right: 10px; }
  .pair { display: flex; gap: 14px; }
  .field { width: 360px; max-width: 100%; height: 44px; padding: 0 16px; border-radius: var(--radius-panel); background: var(--surface); border: 0; color: var(--text); text-align: left; user-select: text; -webkit-user-select: text; outline: none; }
  .summary { display: flex; flex-direction: column; gap: 6px; width: 100%; max-height: 160px; padding: 10px 14px; border-radius: var(--radius-card); background: var(--surface); text-align: left; }
  .note { display: flex; gap: 8px; align-items: baseline; }
  .spinner { display: block; width: 16px; height: 16px; margin: 8px auto; border-radius: 50%; border: 1.8px solid color-mix(in srgb, var(--text) 25%, transparent); border-top-color: var(--text); animation: turn 0.9s linear infinite; }
  @keyframes turn { to { transform: rotate(360deg); } }
  .link:disabled { opacity: 0.45; }
</style>
