<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { spoken } from "../../lib/gesture.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import Chip from "../../components/Chip.svelte";
  import Icon from "../../components/Icon.svelte";
  import Beat from "./Beat.svelte";
  import Footer from "./Footer.svelte";
  import Primary from "./Primary.svelte";

  const appState = $derived(app.state!);
  const saved = $derived(appState.onboarding.interview?.facts.goal ?? "");
  const heard = $derived(appState.onboarding.heard.trim());
  const talk = $derived(spoken(appState.settings.preferences.talk_gesture));
  let closing = $state(false);
  let draft = $state<string | null>(null);
  const listening = $derived(draft === null && appState.onboarding.listening);
  const goal = $derived((draft ?? saved).trim());
  let field = $state<HTMLInputElement | null>(null);

  function edit(text: string) {
    if (draft === null) dispatch({ type: "onb_begin_first_task", goal: "" });
    draft = text;
  }

  function leave() {
    dispatch({ type: "onb_begin_first_task", goal: "" });
    closing = true;
  }

  function start(request = goal) {
    if (request) dispatch({ type: "onb_begin_first_task", goal: request });
  }

  $effect(() => {
    if (draft !== null && field && document.activeElement !== field) field.focus();
  });
  $effect(() => {
    if (!closing) return;
    const timer = setTimeout(() => dispatch({ type: "onb_close" }), 4000);
    return () => clearTimeout(timer);
  });
</script>

{#if closing}
  <Beat title="I’m up here whenever you need me." message="{talk} any time to talk to me.">
    {#snippet actions()}<Footer>{#snippet primary()}<Primary title="Done" onclick={() => dispatch({ type: "onb_close" })} />{/snippet}</Footer>{/snippet}
  </Beat>
{:else}
  <Beat title="What shall we do first?" message={listening ? "I’m listening. You can also switch to typing." : talk + " to talk, or type here."}>
    {#snippet detail()}
      {#if listening}
        <div class="heard t-input" role="status">
          <Icon name="waveform" size={14} />
          <span>{heard || (saved ? `Start with ${saved}? Say yes or name another topic.` : "Listening…")}</span>
        </div>
      {:else}
        <input class="field t-input" placeholder="Ask Perry to do something" bind:this={field}
          value={draft ?? saved} oninput={(event) => edit(event.currentTarget.value)}
          aria-label="Your request" onkeydown={(event) => isSubmit(event) && start()} />
      {/if}
      <div class="examples">
        {#each ["Turn on dark mode", "What’s on my screen?"] as example}
          <Chip label={example} onclick={() => start(example)} />
        {/each}
      </div>
    {/snippet}
    {#snippet actions()}
      <Footer>
        {#snippet leading()}{#if listening}<button class="link link-text" onclick={() => edit(heard || saved)}>Type</button>{/if}{/snippet}
        {#snippet primary()}{#if !listening || goal}<Primary title="Start" disabled={!goal} onclick={() => start()} />{/if}{/snippet}
        {#snippet trailing()}<button class="link link-text" onclick={leave}>Not now</button>{/snippet}
      </Footer>
    {/snippet}
  </Beat>
{/if}

<style>
  .examples { display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; margin-top: 12px; }
  .field, .heard { width: 380px; max-width: 100%; margin: 0 auto; text-align: left; }
  .field { display: block; height: 44px; padding: 0 16px; border-radius: var(--radius-panel); background: var(--surface); border: 1px solid var(--separator); color: var(--text); user-select: text; -webkit-user-select: text; }
  .heard { display: flex; align-items: center; gap: 10px; min-height: 44px; color: var(--accent); }
  .heard span { flex: 1; color: var(--text); overflow-wrap: anywhere; }
</style>
