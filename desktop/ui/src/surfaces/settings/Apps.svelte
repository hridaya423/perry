<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import type { IntegrationRow } from "../../../contract.ts";
  import BrandMark from "../../components/BrandMark.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import Icon from "../../components/Icon.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Advanced from "./Advanced.svelte";
  import Card from "./Card.svelte";
  import Dialog from "./Dialog.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";
  import Switch from "../../components/Switch.svelte";
  import { system } from "../../lib/platform.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import { popover } from "../../lib/popover.ts";

  const connectors = $derived(app.state!.connectors);
  const skills = $derived(app.state!.settings.skills);
  const calendar = $derived(app.state!.settings.calendar);
  const calendarDetail = $derived(
    calendar.access === "unavailable"
      ? system === "linux" ? "Perry reads GNOME Calendar and Evolution, and neither is running." : "Read your calendar through Outlook or Google Calendar."
      : calendar.access === "denied" ? "Calendar access is off for Perry."
      : system === "linux" ? "Read the events in GNOME Calendar and Evolution." : "Read the events on this PC.",
  );
  const calendarSources = $derived(
    system === "windows" && calendar.access === "unavailable"
      ? connectors.integrations.filter((service) => service.id === "microsoft" || service.id === "google-calendar")
      : [],
  );
  onMount(() => dispatch({ type: "refresh_skills" }));
  let adding = $state(false);
  let name = $state("");
  let kind = $state<"command" | "url">("command");
  let target = $state("");
  let variable = $state("");
  let secret = $state("");

  function add() {
    dispatch({
      type: "connector_add",
      name: name.trim(),
      endpoint: kind === "command" ? { kind: "command", line: target.trim() } : { kind: "url", url: target.trim() },
      secret: kind === "command" && variable.trim() ? { kind: "environment", name: variable.trim() } : kind === "url" && secret.trim() ? { kind: "bearer" } : null,
      secret_value: secret.trim() || null,
    });
    adding = false;
    name = target = variable = secret = "";
  }
  let disconnecting = $state<{ id: string; name: string } | null>(null);
  let menu = $state<string | null>(null);
  const unsavedSignIn = (id: string) => connectors.sign_in_not_saved.includes(id);
  const working = (service: IntegrationRow) => service.operation?.kind === "working";
  const signIn = (service: IntegrationRow) => dispatch({ type: "integration_sign_in", service_id: service.id, client_id: "", client_secret: "" });
  const toolLabel = (count: number) => `${count} ${count === 1 ? "tool" : "tools"}`;
  const hasKey = (secret: { kind: string } | null) => secret !== null;
  const unavailable = $derived(connectors.integrations.filter((service) => !service.can_sign_in && !service.connected));
</script>

<Scroll>
  <Card title="Apps" footer="Connections stay in this PC’s credential store. Each app starts read-only. Perry asks before it changes anything.">
    {#if unavailable.length}<p class="unavailable t-secondary secondary-text">This build of Perry can’t sign in to {unavailable.length === connectors.integrations.length ? "these apps" : unavailable.map((service) => service.name).join(", ")} yet.</p>{/if}
    <div class="service">
      <BrandMark id="calendar" name="Calendar" />
      <div class="text"><span class="t-body strong">Calendar</span><span class="t-secondary secondary-text">{calendarDetail}</span></div>
      {#if calendar.access === "granted"}
        <span class="t-secondary connected"><StatusMark kind="ok" /> Connected</span>
      {:else if calendar.access === "not_asked"}
        <InkButton size="small" label={calendar.asking ? "Connecting…" : "Connect"} aria-label="Connect Calendar" disabled={calendar.asking} onclick={() => dispatch({ type: "connect_calendar" })} />
      {:else if calendarSources.some((service) => service.connected)}
        <span class="t-secondary connected"><StatusMark kind="ok" /> Connected</span>
      {:else}
        {#each calendarSources as service (service.id)}
          <InkButton size="small" tier="secondary" label={service.id === "microsoft" ? "Outlook" : "Google"} aria-label={`Connect ${service.name} calendar`} disabled={!service.can_sign_in || service.connecting} title={service.can_sign_in ? undefined : "This build of Perry has no sign-in for this service"} onclick={() => dispatch({ type: "integration_sign_in", service_id: service.id, client_id: "", client_secret: "" })} />
        {/each}
      {/if}
    </div>
    {#if calendar.failure}<p class="failure t-secondary">{pcKeys(calendar.failure)}</p>{/if}
    {#each connectors.integrations as service (service.id)}
      <div class="service wrap">
        <div class="head">
          <BrandMark id={service.id} name={service.name} />
          <div class="text"><span class="t-body strong">{service.name}</span></div>
          {#if service.connecting}
            <span class="t-secondary status"><span class="spinner"></span> Connecting…</span>
            <InkButton tier="secondary" size="small" label="Cancel" onclick={() => dispatch({ type: "cancel_authorization" })} />
          {:else if service.connected}
            {#if service.sign_in_expired}
              <span class="t-secondary danger"><StatusMark kind="attention" /> Sign-in expired</span>
              <InkButton size="small" label="Reconnect" aria-label="Reconnect {service.name}" disabled={working(service)} onclick={() => signIn(service)} />
            {:else}
              <span class="t-secondary connected"><StatusMark kind="ok" /> Connected</span>
            {/if}
            <span class="menu-anchor">
              <button class="pressable more" aria-label="{service.name} options" aria-haspopup="menu" aria-expanded={menu === service.id} title="{service.name} options" disabled={working(service)} onclick={() => (menu = menu === service.id ? null : service.id)}><Icon name="ellipsis" size={13} /></button>
              {#if menu === service.id}
                <div class="menu" role="menu" use:popover={() => (menu = null)}>
                  <button class="item t-body" role="menuitem" onclick={() => { menu = null; dispatch({ type: "integration_test", service_id: service.id }); }}>Test connection</button>
                  {#if service.quick_actions.length}
                    <span class="group t-secondary secondary-text" role="presentation">Preview</span>
                    {#each service.quick_actions as action (action.id)}
                      <button class="item nested t-body" role="menuitem" onclick={() => { menu = null; dispatch({ type: "integration_preview", service_id: service.id, action_id: action.id }); }}>{action.title}</button>
                    {/each}
                  {/if}
                  <hr />
                  <button class="item t-body" role="menuitem" onclick={() => { menu = null; disconnecting = { id: service.id, name: service.name }; }}>Disconnect…</button>
                </div>
              {/if}
            </span>
          {:else}
            <InkButton size="small" label="Connect" aria-label="Connect {service.name}" disabled={!service.can_sign_in || working(service)} title={service.can_sign_in ? undefined : "This build of Perry has no sign-in for this service"} onclick={() => signIn(service)} />
          {/if}
        </div>
        {#if service.connected && service.can_write}
          <Switch label="Let Perry make changes" on={service.writes_enabled} disabled={working(service)} onchange={(enabled) => dispatch({ type: "integration_set_writes", service_id: service.id, enabled })}>
            <span class="t-secondary">Let Perry make changes</span>
          </Switch>
        {/if}
        {#if service.connected}<span class="t-secondary secondary-text">{service.writes_enabled_by_default ? "Perry can read and make changes." : "Read-only to start. Perry asks before it makes changes."}</span>{/if}
        {#if service.operation}
          {@const operation = service.operation}
          <span class="t-secondary operation" class:failed={operation.kind === "failed"} class:succeeded={operation.kind === "succeeded"} role="status">
            {#if operation.kind === "working"}<span class="spinner" aria-hidden="true"></span>{:else if operation.kind === "succeeded"}<StatusMark kind="ok" />{:else}<StatusMark kind="failed" />{/if}
            <span>{pcKeys(operation.message)}</span>
            {#if service.authorizing && !service.connecting}<button class="pressable cancel" aria-label="Cancel {service.name} sign-in" onclick={() => dispatch({ type: "cancel_authorization" })}>Cancel</button>{/if}
          </span>
        {/if}
      </div>
    {/each}
  </Card>
  <div class="panel">
    <div class="head">
      <div class="text"><span class="t-body strong">Custom connectors</span><span class="t-secondary secondary-text">Connect a tool you set up yourself. Perry asks before it changes anything.</span></div>
      <InkButton tier="secondary" size="small" label={adding ? "Cancel" : "Add…"} aria-label={adding ? "Cancel adding a connector" : "Add a custom connector"} onclick={() => (adding = !adding)} />
    </div>
    {#each connectors.connectors as connector (connector.id)}
      {@const status = connectors.status[connector.id]}
      {@const unsaved = unsavedSignIn(connector.id)}
      <hr />
      <div class="connector">
        <div class="text">
          <span class="name t-body">{connector.name}{#if hasKey(connector.secret)}<span class="key" title="Uses a key from your credential store" role="img" aria-label="Uses a key"><svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21 2-9.6 9.6M15.5 7.5l3 3L22 7l-3-3" /><circle cx="7.5" cy="15.5" r="5.5" /></svg></span>{/if}</span>
          <span class="mono-small secondary-text summary">{connector.summary}</span>
        </div>
        {#if status?.kind === "ready" && unsaved}
          <span class="t-secondary caution" title="Sign-in wasn’t saved"><StatusMark kind="attention" /> Reconnect soon</span>
        {:else if status?.kind === "ready"}
          <span class="t-secondary connected"><StatusMark kind="ok" /> {toolLabel(status.tool_count)}</span>
        {:else if status?.kind === "failed"}
          <span class="t-secondary caution" title={pcKeys(status.message)}><StatusMark kind="attention" /> Offline</span>
        {:else}
          <span class="spinner" role="status" aria-label="Connecting"></span>
        {/if}
        {#if unsaved || status?.kind === "failed"}<InkButton tier="secondary" size="small" label="Reconnect" onclick={() => dispatch({ type: "connector_reconnect", id: connector.id })} />{/if}
        <button class="pressable remove t-secondary secondary-text" onclick={() => dispatch({ type: "connector_remove", id: connector.id })}>Remove</button>
      </div>
    {/each}
    {#if adding}
      <hr />
      <form class="form" onsubmit={(event) => { event.preventDefault(); if (name.trim() && target.trim()) add(); }}>
        <div class="pair">
          <input class="t-body text-field name-field" placeholder="Name" aria-label="Name" bind:value={name} />
          <div class="segmented" role="radiogroup" aria-label="Type">
            <label class="segment t-secondary" class:selected={kind === "command"}><input class="visually-hidden" type="radio" name="kind" value="command" bind:group={kind} />Command</label>
            <label class="segment t-secondary" class:selected={kind === "url"}><input class="visually-hidden" type="radio" name="kind" value="url" bind:group={kind} />URL</label>
          </div>
        </div>
        <input class="mono-small text-field" placeholder={kind === "command" ? "npx -y @modelcontextprotocol/server-memory" : "https://example.com/mcp"} aria-label={kind === "command" ? "Command" : "URL"} bind:value={target} />
        <div class="pair">
          {#if kind === "command"}<input class="mono-small text-field name-field" placeholder="API_KEY" aria-label="Key variable name" bind:value={variable} />{/if}
          <input class="t-body text-field grow" type="password" autocomplete="off" placeholder={kind === "command" ? "Key value (optional)" : "Bearer token (optional)"} aria-label={kind === "command" ? "Key value" : "Bearer token"} bind:value={secret} />
          <InkButton size="small" label="Add" type="submit" disabled={!name.trim() || !target.trim()} />
        </div>
        <span class="t-secondary secondary-text">{kind === "command" ? "Runs in your login shell, the same way a terminal would run it. A key is passed as that variable and kept in your credential store." : "Streamable HTTP servers. A token is sent as a Bearer header and kept in your credential store."}</span>
      </form>
    {/if}
  </div>
  <Card title="App skills" footer="Skills are notes Perry reads when you use the matching app.">
    <Row title="Skills folder">
      <InkButton tier="secondary" size="small" label="Open" onclick={() => dispatch({ type: "open_skills_folder" })} />
    </Row>
    {#if !skills.length}<p class="t-body secondary-text empty">No app skills are installed yet.</p>{/if}
  </Card>
  {#if skills.length}
    <Advanced title="Installed skills ({skills.length})">
      <Card>
        {#each skills as skill (skill.id)}
          <div class="skill">
            <Switch label={skill.name} on={skill.enabled} onchange={(enabled) => dispatch({ type: "set_skill_enabled", id: skill.id, enabled })}>
              <span class="t-body">{skill.name}</span>
              <span class="mono-small secondary-text">{skill.id}</span>
            </Switch>
          </div>
        {/each}
      </Card>
    </Advanced>
  {/if}
</Scroll>

{#if disconnecting}
  <Dialog
    title="Disconnect {disconnecting.name}?"
    message="I’ll remove the saved sign-in and permission to make changes. To reconnect, sign in again."
    actions={[{ title: `Disconnect ${disconnecting.name}`, destructive: true, onclick: () => dispatch({ type: "integration_disconnect", service_id: disconnecting!.id }) }]}
    onclose={() => (disconnecting = null)}
  />
{/if}

<style>
  .service { display: flex; align-items: center; gap: 12px; padding: var(--space-section) var(--space-panel); }
  .service.wrap { flex-direction: column; align-items: stretch; gap: 10px; }
  .head { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .strong { font-weight: 600; }
  .connected { display: inline-flex; align-items: center; gap: 6px; color: var(--success); }
  .caution { display: inline-flex; align-items: center; gap: 6px; color: var(--caution); }
  .danger { display: inline-flex; align-items: center; gap: 6px; color: var(--danger); }
  .status { display: inline-flex; align-items: center; gap: 6px; color: var(--text-secondary); }
  .more { display: grid; place-items: center; color: var(--icon); }
  .menu-anchor { position: relative; display: inline-flex; }
  .menu { position: absolute; top: calc(100% + 2px); right: 0; z-index: 4; min-width: 150px; padding: 4px; border-radius: var(--radius-control); background: var(--chip); box-shadow: 0 0 0 1px var(--separator), 0 6px 18px rgba(0, 0, 0, 0.35); }
  .item { display: block; width: 100%; padding: 5px 10px; border-radius: 6px; text-align: left; }
  .item:hover, .item:focus-visible { background: var(--accent); color: var(--on-accent); outline: none; }
  .item.nested { padding-left: 20px; }
  .group { display: block; padding: 5px 10px 2px; }
  .menu:global(.above) { top: auto; bottom: calc(100% + 2px); }
  .menu hr { margin: 4px 6px; border: 0; border-top: 1px solid var(--separator); }
  .more:disabled { opacity: 0.45; }
  .operation { display: inline-flex; align-items: center; gap: 6px; color: var(--text-secondary); overflow-wrap: anywhere; }
  .operation.failed { color: var(--danger); }
  .operation.succeeded { color: var(--success); }
  .cancel { padding: 4px; text-decoration: underline; }
  .failure { margin: 0; padding: 0 var(--space-panel) var(--space-section); color: var(--danger); border-top: 0 !important; border-image: none !important; }
  .panel { display: flex; flex-direction: column; gap: var(--space-section); padding: var(--space-panel); border-radius: var(--radius-card); background: var(--surface); }
  .panel hr { margin: 0; border: 0; border-top: 1px solid var(--separator); }
  .connector { display: flex; align-items: baseline; gap: 10px; }
  .name { display: flex; align-items: center; gap: 5px; }
  .key { display: inline-flex; color: var(--text-secondary); }
  .mono-small { font: 400 11px/13px var(--mono); }
  .summary { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .remove { min-height: 28px; margin: -6px 0; }
  .form { display: flex; flex-direction: column; gap: 8px; }
  .pair { display: flex; align-items: center; gap: 8px; }
  .name-field { max-width: 180px; }
  .grow { flex: 1; min-width: 0; }
  .form > input { width: 100%; }
  .segmented { display: inline-flex; width: 160px; padding: 2px; border-radius: 7px; background: rgba(255, 255, 255, 0.08); }
  .segment { flex: 1; display: grid; place-items: center; height: 22px; border-radius: 5px; color: var(--text-secondary); }
  .segment.selected { background: rgba(255, 255, 255, 0.16); color: var(--text); }
  .segment:has(input:focus-visible) { box-shadow: 0 0 0 2px var(--accent); }
  .empty { margin: 0; padding: var(--space-section) var(--space-panel); }
  .skill { padding: var(--space-section) var(--space-panel); }
  .unavailable { margin: 0; padding: var(--space-section) var(--space-panel); }
</style>
