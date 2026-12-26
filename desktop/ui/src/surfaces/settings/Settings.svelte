<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { page, pages, tabs, type Page } from "./pages.ts";
  import General from "./General.svelte";
  import Voice from "./Voice.svelte";
  import Brain from "./Brain.svelte";
  import Privacy from "./Privacy.svelte";

  const panels = { general: General, voice: Voice, brain: Brain, privacy: Privacy };
  let current = $derived(page(app.state!.settings.preferences.settings_tab));
  const Current = $derived(panels[current]);

  function select(id: Page) {
    current = id;
    dispatch({ type: "set_preference", key: "perry.settings.tab", value: id });
  }

  function navigate(event: KeyboardEvent, index: number) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    switch (event.key) {
      case "Home": index = 0; break;
      case "End": index = tabs.length - 1; break;
      case "ArrowLeft": index = (index + tabs.length - 1) % tabs.length; break;
      case "ArrowRight": index = (index + 1) % tabs.length; break;
      default: return;
    }
    event.preventDefault();
    select(tabs[index]);
    document.getElementById(`settings-${tabs[index]}`)?.focus();
  }
</script>

<div role="tablist" aria-label="Settings">
  {#each tabs as id, index}
    <button role="tab" id="settings-{id}" aria-controls="settings-panel" aria-selected={current === id}
      tabindex={current === id ? 0 : -1} class="pill-chip t-body" class:selected={current === id}
      onclick={() => select(id)} onkeydown={(event) => navigate(event, index)}>{pages[id].title}</button>
  {/each}
</div>
<div role="tabpanel" id="settings-panel" aria-labelledby="settings-{current}">
  <Current />
</div>

<style>
  [role="tablist"] { display: flex; justify-content: center; gap: 2px; padding: 12px 0 0; }
  [role="tab"] { border-radius: 999px; min-height: 30px; padding-inline: clamp(6px, 2vw, 16px); }
  [role="tab"].selected, [role="tab"].selected:hover { background: var(--accent); color: var(--on-accent); }
  [role="tab"]:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  [role="tabpanel"] { display: flex; flex-direction: column; flex: 1; min-height: 0; }
  @container (max-width: 250px) {
    [role="tablist"] { flex-wrap: wrap; gap: 4px; }
    [role="tab"] { flex-basis: 45%; }
  }
</style>
