<script lang="ts">
  import type { Selection } from "../../contract.ts";
  import { app, dispatch, onUi } from "../../lib/bridge.svelte.ts";
  import { gestureVerb, keys, pcKeys } from "../../lib/gesture.ts";
  import { greeting } from "../../lib/greeting.ts";
  import { Echoes } from "../../lib/echo.ts";
  import { modal } from "../../lib/dismiss.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import { onDestroy, tick } from "svelte";
  import { pageIn } from "../../lib/motion.ts";
  import Character from "../../components/Character.svelte";
  import Icon from "../../components/Icon.svelte";
  import Keycap from "../../components/Keycap.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import WindowControl from "../../components/WindowControl.svelte";
  import Composer from "./Composer.svelte";
  import Conversation from "./Conversation.svelte";
  import MoreMenu from "./MoreMenu.svelte";
  import Tasks from "./Tasks.svelte";
  import Routines from "./Routines.svelte";
  import Files from "./Files.svelte";
  import Suggestions from "./Suggestions.svelte";
  import History from "./History.svelte";
  import HelperEditor from "./HelperEditor.svelte";
  import WhatsNew from "./WhatsNew.svelte";
  import UnsavedInputs from "./UnsavedInputs.svelte";
  import Settings from "../settings/Settings.svelte";
  import { pageTitle as settingsTitle } from "../settings/pages.ts";

  const state = $derived(app.state!);
  const home = $derived(state.home);
  const selection = $derived(home.sidebar_selection);
  const preferences = $derived(state.settings.preferences);
  let shell = $state<HTMLDivElement | null>(null);
  let sidebar = $state<HTMLDivElement>();
  let drawer = $state(false);
  let search = $state<HTMLInputElement | null>(null);
  let query = $state("");
  const searchEchoes = new Echoes();
  $effect.pre(() => {
    if (!searchEchoes.isEcho(home.search)) query = home.search;
  });
  onDestroy(onUi((command) => command.kind === "focus_search" && focusSearch()));

  const destination = $derived(JSON.stringify(selection));
  $effect(() => {
    void destination;
    void preferences.settings_tab;
    drawer = false;
  });

  $effect(() => {
    if (!drawer || !sidebar) return;
    const dialog = modal(sidebar, () => {
      if (search === document.activeElement && query) searched("");
      else closeDrawer();
    });
    return dialog.destroy;
  });

  async function closeDrawer() {
    drawer = false;
    await tick();
    shell?.querySelector<HTMLButtonElement>(".search-trigger button")?.focus();
  }

  async function focusSearch() {
    drawer = true;
    await tick();
    search?.focus();
    search?.select();
  }

  function send(text: string, mode: "ask" | "background") {
    dispatch({ type: "composer_mode", mode });
    dispatch({ type: "start_conversation", text });
  }

  let composer = $state<ReturnType<typeof Composer>>();
  let results = $state<HTMLDivElement>();

  const threadId = $derived(selection?.kind === "thread" ? selection.id : null);
  const threads = $derived(new Map(home.threads.map((row) => [row.id, row])));
  const thread = $derived(threadId ? threads.get(threadId) : null);
  const filtered = $derived(home.filtered_threads.map((id) => threads.get(id)).filter((row) => row !== undefined));

  let dismissedError = $state<string | null>(null);

  function select(next: Selection | null) {
    drawer = false;
    dispatch({ type: "select", selection: next });
  }

  const title = $derived.by(() => {
    switch (selection?.kind) {
      case "thread":
        return thread?.title || "New conversation";
      case "history": return "History";
      case "tasks": return "Tasks";
      case "routines": return "Routines";
      case "files": return "Files";
      case "suggestions": return "Suggestions";
      case "settings": return settingsTitle(preferences.settings_tab);
      case "whats_new": return "What’s new";
      case "perry_editor": return home.perrys.find((perry) => perry.id === selection.id)?.name ?? "New helper";
      default: return "Perry";
    }
  });

  function searched(text: string) {
    query = text;
    searchEchoes.typed(text);
    dispatch({ type: "search_changed", text });
  }

  function onsearchkey(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === "Escape" && query) {
      event.preventDefault();
      searched("");
    } else if (home.search === query && filtered.length) {
      if (isSubmit(event)) {
        event.preventDefault();
        select({ kind: "thread", id: filtered[0].id });
      } else if (event.key === "ArrowDown") {
        event.preventDefault();
        results?.querySelector<HTMLButtonElement>("button")?.focus();
      }
    }
  }

  function moveResult(event: KeyboardEvent) {
    const button = event.currentTarget as HTMLButtonElement;
    if (event.key === "ArrowDown") (button.nextElementSibling as HTMLElement | null)?.focus();
    else if (event.key === "ArrowUp") ((button.previousElementSibling as HTMLElement | null) ?? search)?.focus();
    else return;
    event.preventDefault();
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || !event.ctrlKey || event.altKey || event.metaKey || shell?.closest("[inert]")) return;
    if (event.key === "5") select({ kind: "history" });
    else if (event.key === "n") select(null);
    else if (event.key === "[") select(null);
    else if (event.key === "f") void focusSearch();
    else if (event.key === ",") select({ kind: "settings" });
    else if (event.key === "q") dispatch({ type: "quit" });
    else return;
    event.preventDefault();
  }
</script>

<svelte:window {onkeydown} />

{#snippet navigation()}
  <div class="search-trigger"><WindowControl icon="magnifyingglass" label="Search conversations" title="Search conversations (Ctrl+F)" onclick={focusSearch} /></div>
  <WindowControl icon="clock.fill" label="History" title="History (Ctrl+5)" onclick={() => select({ kind: "history" })} />
  <WindowControl icon="gearshape" label="Settings" onclick={() => select({ kind: "settings" })} />
{/snippet}

<div class="workspace" bind:this={shell}>
  {#if drawer}
    <button class="scrim" tabindex="-1" aria-label="Dismiss search" onclick={closeDrawer}></button>
    <div class="conversations" role="dialog" aria-modal="true" aria-label="Conversations and helpers" bind:this={sidebar}>
      <div class="search-row">
        <label class="search">
          <Icon name="magnifyingglass" size={13} weight="regular" />
          <input bind:this={search} class="t-body" placeholder="Search…" aria-label="Search conversations" value={query} oninput={(event) => searched(event.currentTarget.value)} onkeydown={onsearchkey} />
        </label>
        <WindowControl icon="square.and.pencil" label="New conversation" title="New conversation (Ctrl+N)" onclick={() => select(null)} />
        <WindowControl icon="xmark" label="Close search" onclick={closeDrawer} />
      </div>
      <div class="threads scroll">
        {#if home.threads.length || query}
          <div class="group">
            <div class="t-meta secondary-text group-title">{query ? "Conversations" : "Recent"}</div>
            <div class="group" bind:this={results}>
              {#each filtered as row (row.id)}
                <button class="rail thread t-body" class:selected={threadId === row.id} aria-current={threadId === row.id}
                  title={row.title || "Untitled"} onkeydown={moveResult} onclick={() => select({ kind: "thread", id: row.id })}>
                  {#if row.is_busy}<span class="active-dot"><span class="visually-hidden">Working</span></span>{/if}
                  {row.title || "Untitled"}
                </button>
              {/each}
            </div>
            {#if query && home.search === query && !filtered.length}
              <div class="t-secondary secondary-text group-title" role="status">No conversations found</div>
              <button class="rail thread t-secondary" onclick={() => { searched(""); search?.focus(); }}>Clear search</button>
            {/if}
          </div>
        {/if}
        <div class="group">
          <div class="group-head">
            <span class="t-meta secondary-text">Helpers</span>
            <button class="pressable plus" title="New helper: its own job, schedule, and memory" aria-label="New helper" onclick={() => select({ kind: "perry_editor", id: null })}><Icon name="plus" size={11} /></button>
          </div>
          {#if !home.perrys.length}
            <button class="rail thread t-secondary secondary-text new-helper" title="Make a helper for a job you repeat" onclick={() => select({ kind: "perry_editor", id: null })}>New helper</button>
          {/if}
          {#each home.perrys as perry (perry.id)}
            <button class="rail helper" title="{perry.name}&#10;{perry.job}" onclick={() => { drawer = false; dispatch({ type: "select_perry", id: perry.id }); }}>
              <Character size={22} />
              <span class="helper-text">
                <span class="t-chip line">{perry.name}</span>
                <span class="t-secondary secondary-text line">{perry.job}</span>
              </span>
            </button>
          {/each}
        </div>
      </div>
    </div>
  {/if}
  <main class="main" inert={drawer}>
    {#if home.storage_error && home.storage_error !== dismissedError}
      <div class="storage-error">
        <span class="t-body grow"><StatusMark kind="attention" /> {pcKeys(home.storage_error)}</span>
        <WindowControl icon="xmark" label="Dismiss" onclick={() => (dismissedError = home.storage_error)} />
      </div>
    {/if}
    {#key destination}
      <div class="page" in:pageIn>
        {#if selection === null}
          <div class="resting">
            <div class="controls">{@render navigation()}<MoreMenu /><WindowControl icon="xmark" label="Close" onclick={() => dispatch({ type: "collapse_notch" })} /></div>
            <div class="center">
              <div class="hello">
                <Character size={46} face={home.new_conversation_draft.trim() ? "focused" : "happy"} gaze={[0, 1]} />
                <div class="greeting">
                  <div class="t-display">{greeting(state.onboarding.interview?.facts.name ?? "")}</div>
                  <div class="hint t-body secondary-text">{gestureVerb(preferences.talk_gesture)} <Keycap keys={keys(preferences.talk_gesture)} /> to talk</div>
                </div>
              </div>
              <div class="compose">
                <Composer
                  bind:this={composer}
                  text={home.new_conversation_draft}
                  canSend={!home.is_creating_conversation}
                  focusOnAppear
                  talkGesture={preferences.talk_gesture}
                  onchange={(text) => dispatch({ type: "new_draft_changed", text })}
                  onsend={(text) => send(text, "ask")}
                  onbackground={(text) => send(text, "background")}
                  onvoice={() => dispatch({ type: "click_start", for_reply: false })}
                />
                {#if !home.threads.length}
                  {@const example = "Help me plan my week"}
                  {#if home.new_conversation_draft}
                    <div class="example secondary-text t-secondary">Shift+Enter for a new line</div>
                  {:else}
                    <button class="example link-text t-secondary" disabled={home.is_creating_conversation} onclick={() => composer?.suggest(example)}>
                      <Icon name="arrow.up.right" size={10} /> Try “{example}”
                    </button>
                  {/if}
                {/if}
                {#if home.composer_notice}<div class="notice t-body" role="status"><StatusMark kind="attention" /> {pcKeys(home.composer_notice)}</div>{/if}
              </div>
            </div>
            {#if home.unsaved_inputs.length}
              <div class="unsaved"><UnsavedInputs /></div>
            {/if}
          </div>
        {:else}
          <div class="focused">
            <header class="page-head">
              <WindowControl icon="square.and.pencil" label="New conversation" onclick={() => select(null)} />
              <span class="t-title page-title" title={title}>{title}</span>
              <div class="controls">{@render navigation()}<MoreMenu /><WindowControl icon="xmark" label="Close" onclick={() => dispatch({ type: "collapse_notch" })} /></div>
            </header>
            <div class="rule"></div>
            <div class="page-body">
              {#if selection.kind === "thread"}
                {#if thread}
                  <Conversation {thread} />
                {:else}
                  <div class="placeholder secondary-text">Pick a conversation</div>
                {/if}
              {:else if selection.kind === "tasks"}<Tasks />
              {:else if selection.kind === "routines"}<Routines />
              {:else if selection.kind === "files"}<Files />
              {:else if selection.kind === "suggestions"}<Suggestions />
              {:else if selection.kind === "history"}<History />
              {:else if selection.kind === "perry_editor"}<HelperEditor id={selection.id} />
              {:else if selection.kind === "whats_new"}<WhatsNew />
              {:else if selection.kind === "settings"}<Settings />
              {/if}
            </div>
          </div>
        {/if}
      </div>
    {/key}
  </main>

</div>

<style>
  .workspace { flex: 1; min-height: 0; display: flex; position: relative; }
  .conversations { display: flex; flex-direction: column; position: absolute; inset: 0 auto 0 0; z-index: 2; width: min(300px, 90%); padding-block: 14px; background: var(--canvas); }
  .scrim { position: absolute; inset: 0; z-index: 1; background: #0006; }
  .search-trigger { margin-right: auto; }
  .search input { outline: none; }
  .search:focus-within { box-shadow: inset 0 0 0 1.5px color-mix(in srgb, var(--accent) 70%, transparent); }
  .search-row { display: flex; align-items: center; gap: 6px; padding: 0 12px; }
  .search { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; padding: 6px 9px; border-radius: var(--radius-control); background: var(--surface); color: var(--icon); }
  .search input { flex: 1; min-width: 0; border: 0; background: transparent; padding: 0; color: var(--text); user-select: text; -webkit-user-select: text; }
  .thread.selected { background: var(--surface); }
  .grow { flex: 1; min-width: 0; }
  .threads { flex: 1; min-height: 0; padding: 10px 4px; display: flex; flex-direction: column; gap: 14px; mask-image: linear-gradient(#000 calc(100% - 20px), transparent); -webkit-mask-image: linear-gradient(#000 calc(100% - 20px), transparent); }
  .group { display: flex; flex-direction: column; gap: 2px; }
  .group-title { padding: 0 8px 2px; }
  .group-head { display: flex; align-items: center; justify-content: space-between; padding: 0 8px 2px; }
  .plus { color: var(--icon); width: 20px; height: 20px; display: grid; place-items: center; }
  .thread { min-width: 0; text-align: left; padding: 5px 8px; border-radius: var(--radius-control); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .thread:focus-visible { outline-offset: -2px; }
  .active-dot { display: inline-block; vertical-align: 2px; margin-right: 4px; width: 6px; height: 6px; border-radius: 50%; background: var(--accent); }
  .new-helper { padding: 4px 8px; }
  .helper { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: var(--radius-control); text-align: left; }
  .helper-text { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
  .line { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .rule { height: 1px; background: var(--separator); flex: none; }
  .main { container-type: inline-size; flex: 1; min-width: 0; display: flex; flex-direction: column; min-height: 0; }
  .storage-error { display: flex; gap: 8px; align-items: flex-start; margin: 8px 16px 0; padding: 10px; border-radius: var(--radius-control); background: var(--surface); }
  .page { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .resting { flex: 1; display: flex; flex-direction: column; min-height: 0; }
  .controls { display: flex; gap: 2px; justify-content: flex-end; }
  .resting > .controls { padding: 12px 14px 0; }
  .center { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; justify-content: safe center; gap: 22px; width: 100%; max-width: 564px; margin: 0 auto; padding: 12px 32px 20px; box-sizing: border-box; }
  .hello { display: flex; align-items: center; gap: 16px; }
  .hello :global(svg) { flex: none; }
  .greeting { min-width: 0; overflow-wrap: anywhere; display: flex; flex-direction: column; gap: 6px; }
  .hint { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .compose { display: flex; flex-direction: column; gap: 10px; align-items: stretch; }
  .example { display: inline-flex; align-items: center; align-self: flex-start; gap: 6px; padding: 6px 10px; text-align: left; }
  .notice { display: flex; gap: 6px; align-items: center; }
  .unsaved { padding: 0 16px 12px; display: flex; justify-content: center; flex: none; }
  .focused { flex: 1; display: flex; flex-direction: column; min-height: 0; }
  .page-head { height: 52px; flex: none; display: flex; align-items: center; gap: 12px; padding: 0 14px 0 20px; }
  .page-title { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .page-body { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .placeholder { margin: auto; }
  @container (max-width: 435px) {
    .center { padding-inline: 16px; }
  }
  @container (max-width: 371px) {
    .hello { gap: 8px; }
    .greeting .t-display { font-size: 22px; }
    .example { padding-inline: 4px; }
  }
</style>
