<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { system } from "../../lib/platform.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import WindowControl from "../../components/WindowControl.svelte";

  const phase = $derived(app.state!.permission_guide.phase ?? "instruction");
  const settings = system === "windows" ? "Windows Settings" : "your desktop’s settings";
  const copy = $derived(
    {
      instruction: { title: system === "linux" ? "Choose Allow in the dialog." : "Turn on Perry in the list above.", detail: system === "linux" ? "Your desktop asks once and remembers." : "Not there? Open the list again." },
      retry: { title: "Perry isn’t allowed yet.", detail: "Ask again and choose Allow." },
      settings_closed: { title: system === "linux" ? "The dialog closed." : "Reopen Windows Settings.", detail: system === "linux" ? "Ask again to finish." : `Then turn on Perry in ${settings}.` },
      wrong_location: { title: "Install Perry first.", detail: "Then open it from there and try again." },
      restart: { title: "Restart Perry to finish.", detail: "Restart here to use the new access." },
      granted: { title: "Perry has access.", detail: null },
    }[phase],
  );
  const lead = $derived(
    phase === "instruction" ? { icon: "arrow.up", tint: "var(--accent)" } :
    phase === "restart" ? { icon: "arrow.clockwise", tint: "var(--caution)" } :
    phase === "granted" ? { icon: "checkmark", tint: "var(--success)" } : { icon: "exclamationmark", tint: "var(--caution)" },
  );
</script>

<div class="frame">
  <div class="card" role="status">
    <div class="head">
      <span class="disc" style:--tint={lead.tint}><span class:bob={phase === "instruction"}><Icon name={lead.icon} size={13} weight="semibold" /></span></span>
      <div class="text">
        <div class="t-title">{copy.title}</div>
        {#if copy.detail}
          <div class="t-secondary secondary-text">{#if phase === "settings_closed" && system === "windows"}Then turn on Perry in <span class="name">{settings}</span>.{:else}{copy.detail}{/if}</div>
        {/if}
      </div>
      {#if phase !== "granted" && phase !== "restart"}
        <span class="close"><WindowControl icon="xmark" label="Close" onclick={() => dispatch({ type: "perm_close" })} /></span>
      {/if}
    </div>
    {#if phase === "instruction" || phase === "retry"}
      <div class="foot t-meta secondary-text">
        <span>{system === "linux" ? "Nothing changes until you choose." : "Perry needs this only once."}</span>
        <button class="pressable secondary-text" onclick={() => dispatch({ type: "perm_reopen_settings" })}>{system === "linux" ? "Ask again" : "Reopen list"}</button>
      </div>
    {:else if phase === "settings_closed"}
      <div class="action"><InkButton size="small" label={system === "linux" ? "Ask again" : "Open Windows Settings"} onclick={() => dispatch({ type: "perm_reopen_settings" })} /></div>
    {:else if phase === "restart"}
      <div class="action"><InkButton size="small" label="Restart Perry" onclick={() => dispatch({ type: "perm_restart" })} /></div>
    {/if}
  </div>
</div>

<style>
  :global(html), :global(body) { background: transparent !important; }
  .frame { position: fixed; inset: 0; display: flex; align-items: flex-end; }
  .card { width: 100%; padding: 16px; border-radius: var(--radius-panel); background: var(--crown); box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.1); display: flex; flex-direction: column; gap: 12px; color: var(--text); }
  .head { display: flex; align-items: flex-start; gap: 10px; }
  .disc { width: 28px; height: 28px; border-radius: 50%; display: grid; place-items: center; color: var(--tint); background: color-mix(in srgb, var(--tint) 18%, transparent); flex: none; }
  .disc > span { display: grid; }
  .bob { animation: bob 0.6s ease-in-out infinite alternate; }
  .name { color: var(--text); }
  .close { margin: -4px -4px 0 0; }
  @keyframes bob { to { transform: translateY(-3px); } }
  @media (prefers-reduced-motion: reduce) { .bob { animation: none; } }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .foot { display: flex; justify-content: space-between; gap: 8px; }
  .action { padding-left: 32px; }
</style>
