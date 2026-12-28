<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch, invoke } from "../../lib/bridge.svelte.ts";
  import { permissions } from "../../lib/permissions.ts";
  import { isAbsoluteFolder, system } from "../../lib/platform.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import BrandMark from "../../components/BrandMark.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Advanced from "./Advanced.svelte";
  import Memory from "./Memory.svelte";
  import Card from "./Card.svelte";
  import Dialog from "./Dialog.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";
  import Toggle from "./Toggle.svelte";

  const appState = $derived(app.state!);
  const checking = $derived(!appState.settings.permissions);
  const rows = $derived(permissions(appState.settings.permissions ?? null, appState.settings.wayland));
  const footer = $derived(
    system === "windows"
      ? "Windows needs no extra permission for Perry to see and control apps."
      : appState.settings.wayland
        ? "On Wayland Perry sees X11 apps only, and it hears shortcuts only through your desktop’s shortcut portal."
        : "X11 needs no extra permission for Perry to see the screen or notice shortcuts.",
  );
  onMount(() => dispatch({ type: "refresh_permissions" }));

  let choosing = $state(false);
  let pickerError = $state<string | null>(null);
  let typed = $state("");
  const typedFolder = $derived(isAbsoluteFolder(typed.trim()));
  const setWorkFolder = (value: string) => dispatch({ type: "set_preference", key: "perry.workspace.root", value });

  async function chooseWorkFolder() {
    choosing = true;
    try {
      const folder = await invoke<string | null>("perry_choose_folder", { start: root });
      pickerError = null;
      if (folder) setWorkFolder(folder);
    } catch (error) {
      pickerError = String(error);
    } finally {
      choosing = false;
    }
  }

  function useTyped() {
    if (!typedFolder) return;
    setWorkFolder(typed.trim());
    pickerError = null;
    typed = "";
  }
  const root = $derived(appState.settings.preferences.workspace_root);
  const blocked = system === "windows" ? ["Bitwarden", "Credential Manager", "Dashlane", "Keeper", "LastPass", "1Password"] : ["Bitwarden", "Dashlane", "KeePassXC", "Keeper", "LastPass", "1Password", "Seahorse"];
  let reporting = $state(false);
  const calendar = $derived(appState.settings.calendar);
  const calendarDetail = $derived(
    calendar.failure ? pcKeys(calendar.failure)
      : calendar.access === "unavailable"
        ? system === "linux" ? "Perry reads GNOME Calendar and Evolution, and neither is running." : "Windows isn’t sharing a calendar with Perry on this PC."
        : system === "linux" ? "Lets Perry read your events in GNOME Calendar and Evolution." : "Lets Perry read the events on this PC.",
  );
</script>

<Scroll>
  {#if !checking && rows.some(row => !row.granted)}
    <Card title="Permissions" {footer}>
      {#each rows as row (row.pane)}
        <Row title={row.name} detail={row.why}>
          {#if row.granted}
            <StatusMark kind="ok" />
          {:else if row.unavailable}
            <span class="t-secondary secondary-text unavailable">{row.unavailable}</span>
          {:else}
            <InkButton tier="secondary" size="small" label="Turn on…" onclick={() => dispatch({ type: "onb_grant", pane: row.pane })} />
          {/if}
        </Row>
      {/each}
    </Card>
  {/if}
  <Card>
    <Row title="Calendar" detail={calendarDetail}>
      {#if calendar.access === "granted"}
        <StatusMark kind="ok" />
      {:else if calendar.access !== "unavailable"}
        <InkButton tier="secondary" size="small" label={calendar.asking ? "Turning on…" : "Turn on"} aria-label="Turn on Calendar" disabled={calendar.asking} onclick={() => dispatch({ type: "connect_calendar" })} />
      {/if}
    </Row>
  </Card>
  <Card title="Cloud brains" footer="Screenshots are sent as they are. Brains on this PC always see the real details.">
    <Toggle title="Hide personal details" detail="Before a message leaves this PC, Perry swaps names, emails, phone numbers, card numbers, addresses and keys for placeholders. Perry puts the real details back in the reply." on={appState.settings.preferences.hide_personal_details} key="perry.privacy.hidePersonalDetails" />
  </Card>
  <Memory />
  <Advanced>
    <Card title="Work folder" footer="File tasks stay inside this folder.">
      <Row title={root ? root.split(/[\\/]/).filter(Boolean).at(-1) ?? root : "PerryDemo"} detail={root ?? (system === "windows" ? "In your user folder" : "~/PerryDemo")}>
        <InkButton tier="secondary" size="small" label="Choose…" disabled={choosing} onclick={chooseWorkFolder} />
      </Row>
      {#if pickerError}
        <form class="manual" onsubmit={(event) => { event.preventDefault(); useTyped(); }}>
          <span class="t-secondary caution" role="alert">{pcKeys(pickerError)} Type the folder’s full path instead.</span>
          <div class="entry">
            <input class="t-body text-field" placeholder={system === "windows" ? "C:\\Users\\you\\Projects" : "/home/you/Projects"} aria-label="Folder path" bind:value={typed} {@attach (node) => node.focus()} />
            <InkButton tier="secondary" size="small" label="Use folder" type="submit" disabled={!typedFolder} />
          </div>
        </form>
      {/if}
    </Card>
    <Card title="Always blocked" footer="Perry never looks at or acts in these apps. Banking, sign-in, payment and checkout windows are refused the same way, in any app.">
      {#each blocked as name}<div class="blocked t-body"><BrandMark id={name.toLowerCase()} {name} size={20} />{name}</div>{/each}
    </Card>
    <Card title="Export and report">
      <Row title="Activity log"><InkButton tier="secondary" size="small" label="Export…" onclick={() => dispatch({ type: "export_activity_log" })} /></Row>
      <Row title="Diagnostics" detail="Setup and permission details only, never your messages, files, transcripts or memories.">
        <InkButton tier="secondary" size="small" label="Export…" onclick={() => dispatch({ type: "export_diagnostics" })} />
      </Row>
      <Row title="Report a problem"><InkButton tier="secondary" size="small" label="Report…" onclick={() => (reporting = true)} /></Row>
    </Card>
    <Card>
      <Row title="Erase all Perry data" detail="Deletes tasks, history, memory, approvals, preferences, saved sign-ins, downloaded brains and voices, temporary files and the {system === "windows" ? "PerryDemo folder in your user folder" : "~/PerryDemo folder"}.">
        <InkButton tier="secondary" size="small" destructiveText label="Erase all…" onclick={() => dispatch({ type: "request_complete_erasure" })} />
      </Row>
    </Card>
  </Advanced>
</Scroll>

{#if reporting}
  <Dialog
    title="Report a problem"
    message="Export the diagnostics file, then attach it to a new issue on GitHub. Perry doesn’t upload anything."
    actions={[{ title: "Export diagnostics", onclick: () => dispatch({ type: "export_diagnostics" }) }]}
    onclose={() => (reporting = false)}
  />
{/if}

<style>
  .unavailable { text-align: right; max-width: 180px; }
  .manual { display: flex; flex-direction: column; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .entry { display: flex; align-items: center; gap: 8px; }
  .entry input { flex: 1; min-width: 0; }
  .caution { color: var(--caution); }
  .blocked { display: flex; align-items: center; gap: 10px; padding: 7px 14px; }
</style>
