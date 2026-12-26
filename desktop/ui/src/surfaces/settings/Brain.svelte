<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { app, dispatch, invoke } from "../../lib/bridge.svelte.ts";
  import type { AcpAgentRow, CapabilityCheck, ModelChoice, ModelProfileRow, PreferenceKey, SetupState } from "../../contract.ts";
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";
  import { chatGptModels, claudeCodeModels, customAgent, isLocal, knownAgents, presets, safeEndpoint, signInLabel } from "../../lib/providers.ts";
  import { pcKeys } from "../../lib/gesture.ts";
  import DownloadBar from "../../components/DownloadBar.svelte";
  import RadioMark from "../../components/RadioMark.svelte";
  import StatusMark from "../../components/StatusMark.svelte";
  import Advanced from "./Advanced.svelte";
  import Card from "./Card.svelte";
  import Dialog from "./Dialog.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";

  const brain = $derived(app.state!.brain);
  const chosen = $derived(brain.local_offers.find((offer) => offer.id === brain.local_chosen) ?? brain.local_offers.find((offer) => offer.best_for_this_machine) ?? null);
  const setup = (choice: ModelChoice): SetupState | null => brain.setup_states.find((entry) => entry.choice === choice)?.state ?? null;
  type BrainRow = { key: string; choice: ModelChoice; title: string; detail: string; agent: AcpAgentRow | null };
  const rows = $derived<BrainRow[]>([
    { key: "chatGPT", choice: "chatGPT", title: "ChatGPT", detail: "Needs internet. Uses your ChatGPT plan.", agent: null },
    ...(setup("claudeCode")?.kind === "not_installed" && brain.selected_model !== "claudeCode" ? [] : [{ key: "claudeCode", choice: "claudeCode" as ModelChoice, title: "Claude Code", detail: "Needs internet. Uses your Claude plan.", agent: null }]),
    ...(brain.installed_agents ?? []).map((agent) => ({ key: `agent:${agent.id}`, choice: "acp" as ModelChoice, title: agent.name, detail: `Needs internet. Runs through ${agent.name}.`, agent })),
    { key: "direct", choice: "direct", title: "API key", detail: "Needs internet. The service behind your key bills you.", agent: null },
    { key: "local", choice: "local", title: "On this PC", detail: brain.local_phase.kind === "ready" ? "Works offline. Nothing leaves this PC." : "Works offline once a brain is set up.", agent: null },
  ]);
  const isSelected = (row: BrainRow) => (row.agent ? brain.selected_model === "acp" && brain.acp_agent?.id === row.agent.id : brain.selected_model === row.choice);
  const chooseRow = (row: BrainRow) => (row.agent ? dispatch({ type: "set_acp_agent", agent: row.agent }) : dispatch({ type: "set_model_choice", choice: row.choice }));
  const installed = (agent: AcpAgentRow) => (brain.installed_agents ?? []).some((entry) => entry.id === agent.id);
  const preferences = $derived(app.state!.settings.preferences);
  const setModel = (key: PreferenceKey, id: string) => dispatch({ type: "set_preference", key, value: id === "" ? null : id });
  const registry = $derived(brain.acp_registry ?? { entries: null, loading: false, installing: null, error: null });
  let copied = $state<string | null>(null);
  const commands = $derived(brain.runtime_commands.filter((runtime) => runtime.sign_in || runtime.sign_out));
  const budgets = $derived<{ value: string; title: string; detail: string }[]>([
    { value: "nothing", title: "Unload when idle", detail: "Perry unloads it after 30 idle minutes. The next answer takes a few seconds longer." },
    { value: "upTo2GB", title: "Keep the small brain (up to 2 GB)", detail: "Only the small brain stays ready." },
    { value: "keepMainReady", title: "Keep the main brain", detail: chosen ? `The main brain stays loaded, about ${Math.round(Number.parseFloat(chosen.download))} GB.` : "The main brain stays loaded." },
  ]);
  const fallbacks = [
    { value: "ask", title: "Ask before using the cloud" },
    { value: "never", title: "Never use the cloud" },
  ];
  const setLocal = (key: "perry.local.memoryBudget" | "perry.local.cloudFallback", value: string) => dispatch({ type: "set_preference", key, value });
  let failure = $state<{ title: string; message: string } | null>(null);
  const copyFailure = { title: "Couldn’t copy", message: "I couldn’t copy the sign-in command. Open a terminal and run it yourself." };
  function copy(command: string) {
    const written = navigator.clipboard?.writeText(command);
    if (!written) {
      failure = copyFailure;
      return;
    }
    written.then(() => (copied = command)).catch(() => (failure = copyFailure));
  }
  function openTerminal() {
    const opened = invoke("perry_open_terminal", {});
    const failed = () => (failure = { title: "Couldn’t open a terminal", message: "I couldn’t open a terminal. Open one yourself and run the copied command." });
    if (opened) opened.catch(failed);
    else failed();
  }
  const agentsFooter = $derived(brain.runtime_commands.some((runtime) => runtime.status === brain.runtime_summary) ? null : brain.runtime_summary || "Looking for coding agents…");
  const rowStatus = (choice: ModelChoice) => {
    if (choice === "direct") {
      const active = brain.profiles.find((profile) => profile.id === brain.active_profile_id);
      return active ? `${presetName(active)} · ${active.model}` : "";
    }
    const state = setup(choice);
    return state?.kind === "ready" ? state.detail : state?.kind === "needs_sign_in" ? "Sign in" : state?.kind === "not_installed" ? "Not installed" : "Not checked";
  };
  onMount(() => {
    dispatch({ type: "refresh_brain" });
    dispatch({ type: "refresh_setup_states" });
  });

  let adding = $state(false);
  let removing = $state<string | null>(null);
  let presetId = $state(presets[0].id);
  let baseUrl = $state(presets[0].base_url ?? "");
  let key = $state("");
  let model = $state(presets[0].deep);
  let fastModel = $state(presets[0].fast);
  const preset = $derived(presets.find((entry) => entry.id === presetId) ?? presets[presets.length - 1]);
  const endpoint = $derived(safeEndpoint(baseUrl));
  const listed = $derived(brain.profile_models && brain.profile_models.preset_id === presetId && brain.profile_models.base_url === (endpoint ?? "") ? brain.profile_models : null);
  const availableModels = $derived(listed?.models ?? []);
  const canSave = $derived(endpoint !== null && model.trim() !== "" && (!preset.key_required || key.trim() !== ""));
  const presetName = (profile: ModelProfileRow) => presets.find((entry) => entry.id === profile.preset_id)?.name ?? profile.base_url;
  const modelLine = (profile: ModelProfileRow) => (profile.fast_model && profile.fast_model !== profile.model ? `${profile.model} · Talk uses ${profile.fast_model}` : profile.model);
  const word = (check: CapabilityCheck) => (check.kind === "passed" ? "yes" : check.kind === "failed" ? "no" : "not checked");
  const profileCheck = (id: string) => brain.profile_checks.find((entry) => entry.id === id)?.check ?? null;

  function choosePreset(id: string) {
    presetId = id;
    const chosen = presets.find((entry) => entry.id === id)!;
    key = "";
    baseUrl = chosen.base_url ?? "";
    model = chosen.deep;
    fastModel = chosen.fast;
  }

  let saving = $state<string | null>(null);
  let moreAgents = $state(false);

  const activeAgent = $derived(brain.selected_model === "acp" ? brain.acp_agent : null);
  const saved = untrack(() => brain.acp_agent);
  const savedCustom = saved && !knownAgents.some((agent) => agent.id === saved.id) ? saved : null;
  let agentId = $state(savedCustom ? "custom" : (saved?.id ?? (knownAgents.find((agent) => untrack(() => installed(agent))) ?? knownAgents[0]).id));
  let agentName = $state(savedCustom?.name ?? "");
  let agentCommand = $state(savedCustom ? [savedCustom.command, ...savedCustom.arguments].join(" ") : "");
  const pickedAgent = $derived(agentId === "custom" ? customAgent(agentName, agentCommand) : (knownAgents.find((agent) => agent.id === agentId) ?? null));
  const sameAgent = (left: AcpAgentRow | null, right: AcpAgentRow | null) => JSON.stringify(left) === JSON.stringify(right);

  $effect(() => {
    if (!saving) return;
    if (brain.profiles.some((profile) => profile.id === saving)) {
      dispatch({ type: "check_profile", id: saving });
      saving = null;
      adding = false;
      choosePreset(presets[0].id);
    }
  });

  function loadModels() {
    if (!endpoint) return;
    dispatch({ type: "list_profile_models", preset_id: presetId, base_url: endpoint, key: key.trim() });
  }

  $effect(() => {
    const models = availableModels;
    if (!models.length) return;
    untrack(() => {
      if (!models.includes(model)) model = models[0];
      if (fastModel !== "" && !models.includes(fastModel)) fastModel = "";
    });
  });

  function save() {
    if (!endpoint || !canSave || saving) return;
    const id = crypto.randomUUID().toUpperCase();
    const fast = fastModel.trim();
    const profile: ModelProfileRow = { id, preset_id: preset.id, base_url: endpoint, model: model.trim(), fast_model: fast === "" ? null : fast, key_account: `brain.profile.${id}`, has_key: true };
    saving = id;
    dispatch({ type: "add_profile", profile, key: key.trim() });
    setTimeout(() => {
      if (saving === id) saving = null;
    }, 3000);
  }

  const localCheck = (id: string) => brain.local_checks.find((entry) => entry.id === id)?.check ?? null;
  const localNote = (id: string) => {
    const check = localCheck(id);
    if (!check) return "Not checked yet";
    if (check.kind === "checking") return "Checking with sample text, a generated image and a harmless test. No apps or files change.";
    if (check.kind === "failed") return pcKeys(check.message);
    const mark = (value: CapabilityCheck) => (value.kind === "passed" ? "passed" : value.kind === "failed" ? "failed" : "not checked");
    return `Text ${mark(check.result.text)} · Images ${mark(check.result.vision)} · Actions ${mark(check.result.tools)}`;
  };

</script>

<Scroll>
  <Card title="Brain">
    {#each rows as row (row.key)}
      <button class="pressable choice" aria-pressed={isSelected(row)} onclick={() => chooseRow(row)}>
        <RadioMark selected={isSelected(row)} />
        <span class="text"><span class="t-body">{row.title}</span><span class="t-secondary secondary-text">{row.detail}</span></span>
        {#if (row.choice === "chatGPT" || row.choice === "claudeCode" || row.choice === "direct") && rowStatus(row.choice)}<span class="t-secondary secondary-text row-status">{rowStatus(row.choice)}</span>{/if}
      </button>
    {/each}
  </Card>
  {#if brain.selected_model === "chatGPT"}
    <Card title="ChatGPT">
      <div class="block">
        {#if brain.account.kind === "signed_in"}
          <div class="line">
            <span class="t-body secondary-text status"><StatusMark kind="ok" /> {brain.account.email ? `Connected to ChatGPT as ${brain.account.email}` : "Connected to ChatGPT"}</span>
            <InkButton tier="secondary" size="small" label="Sign out" onclick={() => dispatch({ type: "sign_out" })} />
          </div>
        {:else}
          <span class="t-row-title">Connect ChatGPT</span>
          <span class="t-body secondary-text">Sign in with your ChatGPT account. You can switch brains any time.</span>
          <div class="buttons steady">
            <InkButton size="small" label={brain.is_signing_in ? signInLabel(brain.codex_download) : brain.sign_in_error ? "Try again" : "Connect ChatGPT"} disabled={brain.is_signing_in} onclick={() => dispatch({ type: "sign_in_chat_gpt" })} />
            {#if brain.is_signing_in}<InkButton tier="secondary" size="small" label="Cancel" aria-label="Cancel sign-in" onclick={() => dispatch({ type: "cancel_sign_in" })} />{/if}
          </div>
          {#if brain.codex_download?.kind === "downloading"}
            <DownloadBar received={brain.codex_download.received} total={brain.codex_download.total} label="Downloading ChatGPT" />
          {/if}
        {/if}
        {#if brain.sign_in_error}<span class="t-body secondary-text status"><StatusMark kind="attention" /> {pcKeys(brain.sign_in_error)}</span>{/if}
      </div>
      {@render modelPicker(chatGptModels, preferences.chat_gpt_model ?? null, "perry.brain.chatGPTModel")}
    </Card>
  {:else if brain.selected_model === "claudeCode"}
    <Card title="Claude Code">
      <Row title={setup("claudeCode")?.kind === "not_installed" ? "Claude Code isn’t installed. Install it, sign in with `claude`, then check again." : "Perry runs Claude Code with your Claude sign-in. It follows the same approval rules as every other brain."}>
        {#if setup("claudeCode")?.kind !== "ready"}<InkButton tier="secondary" size="small" label="Check again" onclick={() => dispatch({ type: "refresh_setup_states" })} />{/if}
      </Row>
      {#if setup("claudeCode")?.kind !== "not_installed"}{@render modelPicker(claudeCodeModels, preferences.claude_code_model ?? null, "perry.brain.claudeCodeModel")}{/if}
    </Card>
  {:else if brain.selected_model === "direct"}
    <Card title="API key">
      <div class="block">
        {#each brain.profiles as profile (profile.id)}
          {@const check = profileCheck(profile.id)}
          <div class="profile">
            <div class="head">
              <button class="pressable pick" aria-pressed={brain.active_profile_id === profile.id} onclick={() => dispatch({ type: "set_active_profile", id: profile.id })}>
                <RadioMark selected={brain.active_profile_id === profile.id} />
                <span class="text">
                  <span class="t-secondary name">{presetName(profile)}</span>
                  <span class="t-secondary secondary-text">{modelLine(profile)}</span>
                </span>
              </button>
              {#if check?.kind === "checking"}<span class="spinner" role="status" aria-label="Checking"></span>{:else}<InkButton tier="secondary" size="small" label="Check" onclick={() => dispatch({ type: "check_profile", id: profile.id })} />{/if}
              <InkButton tier="secondary" size="small" destructiveText label="Remove…" onclick={() => (removing = profile.id)} />
            </div>
            {#if check?.kind === "checked" && check.model === profile.model}
              <span class="t-secondary secondary-text">Text: {word(check.result.text)}. Images: {word(check.result.vision)}. Actions: {word(check.result.tools)}.</span>
            {:else if check?.kind === "failed"}
              <span class="t-secondary secondary-text status"><StatusMark kind="attention" /> {pcKeys(check.message)}</span>
            {:else if check?.kind === "checking"}
              <span class="t-secondary secondary-text">Checking text, images and actions with a harmless test.</span>
            {:else if presets.find((entry) => entry.id === profile.preset_id)?.key_required && profile.has_key === false}
              <span class="t-secondary secondary-text">No API key saved. Remove and add it again.</span>
            {/if}
          </div>
        {/each}
        <div class="disclosure-group">
          <button class="pressable disclosure t-body" aria-expanded={adding} onclick={() => (adding = !adding)}>
            <span class="chevron" class:expanded={adding}><Icon name="chevron.right" size={10} /></span>{brain.profiles.length ? "Add another API key" : "Add your first API key"}
          </button>
          {#if adding}
            <form class="nested" onsubmit={(event) => { event.preventDefault(); save(); }}>
              <label class="field"><span class="t-body">Service</span>
                <select class="t-body popup" value={presetId} onchange={(event) => choosePreset(event.currentTarget.value)}>
                  {#each presets as entry (entry.id)}<option value={entry.id}>{entry.name}</option>{/each}
                </select>
              </label>
              {#if preset.base_url === null || isLocal(preset)}
                <input class="t-body text-field" placeholder={isLocal(preset) ? "Server address" : "HTTPS base URL"} aria-label={isLocal(preset) ? "Server address" : "HTTPS base URL"} bind:value={baseUrl} />
              {:else}
                <div class="field"><span class="t-body">Endpoint</span><span class="mono-small secondary-text">{baseUrl}</span></div>
              {/if}
              {#if !isLocal(preset)}
                <input class="t-body text-field" type="password" autocomplete="off" placeholder={preset.key_required ? "API key" : "API key (optional)"} aria-label="API key" bind:value={key} />
              {/if}
              <div class="buttons">
                <InkButton tier="secondary" size="small" label={listed?.loading ? "Loading list…" : "Load list"} disabled={listed?.loading || endpoint === null} onclick={loadModels} />
                {#if availableModels.length}<span class="t-secondary secondary-text">{availableModels.length} brains</span>{/if}
              </div>
              {#if availableModels.length}
                <label class="field"><span class="t-body">Brain</span>
                  <select class="t-body popup" aria-label="Brain" bind:value={model}>{#each availableModels as id (id)}<option value={id}>{id}</option>{/each}</select>
                </label>
                <label class="field"><span class="t-body">Brain for Talk</span>
                  <select class="t-body popup" aria-label="Brain for Talk" bind:value={fastModel}><option value="">Same as above</option>{#each availableModels as id (id)}<option value={id}>{id}</option>{/each}</select>
                </label>
              {:else}
                <input class="t-body text-field" placeholder="Brain ID" aria-label="Brain ID" bind:value={model} />
                <input class="t-body text-field" placeholder="Faster brain for Talk (optional)" aria-label="Faster brain for Talk" bind:value={fastModel} />
              {/if}
              {#if listed?.error}<span class="t-secondary secondary-text status"><StatusMark kind="attention" /> {pcKeys(listed.error)}</span>{/if}
              <span class="t-secondary secondary-text">Talk uses the faster brain so spoken answers start sooner. Tasks use the main brain.</span>
              <div class="buttons"><InkButton tier="secondary" size="small" label={saving ? "Saving…" : "Save and use"} type="submit" disabled={!canSave || saving !== null} /></div>
            </form>
          {/if}
        </div>
        {#if brain.profile_error}<span class="t-secondary secondary-text status"><StatusMark kind="attention" /> {pcKeys(brain.profile_error)}</span>{/if}
      </div>
    </Card>
  {:else if brain.selected_model === "local"}
    <Card title={brain.machine_line || "This PC"} footer={chosen ? `Model: ${chosen.model}.` : null}>
      {#each brain.local_offers as offer (offer.id)}
        <button class="pressable choice" class:blocked={offer.blocked} aria-pressed={chosen?.id === offer.id} disabled={offer.blocked} onclick={() => dispatch({ type: "choose_local_offer", id: offer.id })}>
          <RadioMark selected={chosen?.id === offer.id} />
          <span class="text">
            <span class="title-line"><span class="t-body">{offer.title}</span><span class="t-secondary secondary-text">{offer.model}</span>{#if offer.best_for_this_machine}<span class="badge t-meta">Best for this PC</span>{/if}</span>
            <span class="t-secondary secondary-text">{offer.detail}</span>
          </span>
          <span class="t-secondary secondary-text size">{offer.download}</span>
        </button>
      {/each}
      {#if chosen && brain.local_phase.kind === "not_set_up"}
        <Row title="Private brain" detail="Runs on this PC, even offline. {chosen.download} download.">
          <InkButton size="small" label="Download" onclick={() => dispatch({ type: "set_up_local_brain" })} />
        </Row>
      {:else if brain.local_phase.kind === "downloading"}
        <div class="progress"><DownloadBar received={brain.local_phase.received} total={brain.local_phase.total} label="Downloading the brain" /></div>
      {:else if brain.local_phase.kind === "failed"}
        <Row title="Setup stopped" detail={pcKeys(brain.local_phase.message)}>
          <InkButton tier="secondary" size="small" label="Try again" onclick={() => dispatch({ type: "set_up_local_brain" })} />
        </Row>
      {:else if brain.local_phase.kind === "ready"}
        <Row title="Private brain" detail="Ready."><StatusMark kind="ok" /></Row>
      {/if}
    </Card>
    <Card title="Keep the brain loaded" footer="Perry also unloads the brain when this PC runs low on memory.">
      {#each budgets as budget (budget.value)}
        <button class="pressable choice" aria-pressed={preferences.local_memory_budget === budget.value} onclick={() => setLocal("perry.local.memoryBudget", budget.value)}>
          <RadioMark selected={preferences.local_memory_budget === budget.value} />
          <span class="text"><span class="t-body">{budget.title}</span><span class="t-secondary secondary-text">{budget.detail}</span></span>
        </button>
      {/each}
    </Card>
    <Card title="When this PC’s brain can’t do a task">
      {#each fallbacks as fallback (fallback.value)}
        <button class="pressable choice" aria-pressed={preferences.local_cloud_fallback === fallback.value} onclick={() => setLocal("perry.local.cloudFallback", fallback.value)}>
          <RadioMark selected={preferences.local_cloud_fallback === fallback.value} />
          <span class="text"><span class="t-body">{fallback.title}</span></span>
        </button>
      {/each}
    </Card>
    <Card title="Use a brain you already have" footer={brain.local_models.length ? "Perry uses only what passed the check. Check again after you change it." : "Start Ollama or LM Studio and load one, then look again."}>
      {#each brain.local_models as model (model.id)}
        {@const checking = localCheck(model.id)?.kind === "checking"}
        <div class="existing">
          <div class="line">
            <span class="t-body">{model.name} · {model.server}</span>
            {#if checking}
              <span class="inline"><span class="spinner" role="status" aria-label="Checking"></span><InkButton tier="secondary" size="small" label="Cancel" onclick={() => dispatch({ type: "cancel_local_check", id: model.id })} /></span>
            {:else}
              <InkButton tier="secondary" size="small" label="Check" onclick={() => dispatch({ type: "check_local_model", id: model.id })} />
            {/if}
          </div>
          <span class="t-secondary secondary-text">{localNote(model.id)}</span>
        </div>
      {/each}
      <Row title={brain.local_models.length ? "Look again" : "No brains found"}>
        <InkButton tier="secondary" size="small" label="Find brains" onclick={() => dispatch({ type: "refresh_brain" })} />
      </Row>
    </Card>
  {/if}
  <Advanced>
    <Card title="Coding agents" footer={agentsFooter}>
      {#each brain.runtime_commands as runtime (runtime.name)}
        <div class="agent"><StatusMark kind={runtime.ready ? "ok" : "attention"} /><span class="text"><span class="t-body">{runtime.name}</span><span class="t-secondary secondary-text">{pcKeys(runtime.status)}</span>{#if runtime.sign_in_here}<span class="t-secondary secondary-text">Sign in with ChatGPT under Brain above.</span>{/if}</span></div>
      {/each}
      <Row title="Status"><InkButton tier="secondary" size="small" label="Check again" onclick={() => dispatch({ type: "refresh_setup_states" })} /></Row>
    </Card>
    <Card title="Other coding agents">
      <div class="block">
        <label class="field agent-picker"><span class="t-body">Agent</span>
          <select class="t-body popup" aria-label="Agent" bind:value={agentId}>
            {#each knownAgents as agent (agent.id)}<option value={agent.id}>{installed(agent) ? agent.name : `${agent.name} (not installed)`}</option>{/each}
            <option value="custom">Custom command</option>
          </select>
        </label>
        {#if agentId === "custom"}
          <input class="t-body text-field" placeholder="Name" aria-label="Name" bind:value={agentName} />
          <input class="t-body text-field" placeholder="Command, for example /usr/local/bin/my-agent acp" aria-label="Command" bind:value={agentCommand} />
        {/if}
        <div class="field">
          <span class="t-secondary secondary-text">{activeAgent ? (setup("acp")?.kind === "not_installed" ? `${activeAgent.name} isn’t installed.` : `Using ${activeAgent.name}.`) : ""}</span>
          <InkButton tier="secondary" size="small" label="Use this agent" disabled={!pickedAgent || (agentId !== "custom" && !installed(pickedAgent)) || sameAgent(pickedAgent, activeAgent)} onclick={() => pickedAgent && dispatch({ type: "set_acp_agent", agent: pickedAgent })} />
        </div>
        <span class="t-secondary secondary-text">Perry starts the agent in its read-only mode when it has one and refuses the agent’s own requests to run commands or edit files. The agent can still read files without asking.</span>
        <div class="disclosure-group">
          <button class="pressable disclosure t-body" aria-expanded={moreAgents} onclick={() => (moreAgents = !moreAgents)}>
            <span class="chevron" class:expanded={moreAgents}><Icon name="chevron.right" size={10} /></span>More coding agents
          </button>
          {#if moreAgents}
            <div class="nested">
              {#if registry.entries}
                {#each registry.entries as entry (entry.id)}
                  <div class="registry">
                    <span class="text"><span class="t-secondary strong">{entry.name}</span><span class="t-secondary secondary-text clamp">{entry.summary}</span>{#if entry.availability.kind === "unavailable"}<span class="t-secondary secondary-text">{entry.availability.reason}</span>{/if}</span>
                    {#if entry.availability.kind === "ready"}
                      {@const agent = entry.availability.agent}
                      <InkButton tier="secondary" size="small" label={sameAgent(agent, activeAgent) ? "In use" : "Use"} disabled={sameAgent(agent, activeAgent)} onclick={() => dispatch({ type: "set_acp_agent", agent })} />
                    {:else if entry.availability.kind === "download"}
                      {#if registry.installing === entry.id}
                        <span class="spinner" role="status" aria-label="Installing"></span>
                      {:else}
                        <InkButton tier="secondary" size="small" label="Download and use" disabled={registry.installing != null} onclick={() => dispatch({ type: "install_acp_agent", id: entry.id })} />
                      {/if}
                    {/if}
                  </div>
                {/each}
              {:else}
                <div class="buttons">
                  <InkButton tier="secondary" size="small" label={registry.loading ? "Loading the list…" : "Load the list"} disabled={registry.loading} onclick={() => dispatch({ type: "load_acp_registry" })} />
                </div>
                <span class="t-secondary secondary-text">Perry contacts agentclientprotocol.com only when you press this.</span>
              {/if}
              {#if registry.error}<span class="t-secondary secondary-text status"><StatusMark kind="attention" /> {pcKeys(registry.error)}</span>{/if}
            </div>
          {/if}
        </div>
      </div>
    </Card>
    <Card title="Screen control" footer="Lets Perry see your screen and act in other apps.">
      <p class="t-body secondary-text screen" aria-label="Screen control status">{app.state!.settings.screen_status ?? "Checking…"}</p>
    </Card>
    {#if commands.length}
        <Card>
          {#each commands as runtime (runtime.name)}
            <Row title={runtime.name}>
              {#if runtime.sign_in}<InkButton tier="secondary" size="small" label={copied === runtime.sign_in ? "Copied" : "Copy sign-in"} onclick={() => copy(runtime.sign_in!)} />{/if}
              {#if runtime.sign_out}<InkButton tier="secondary" size="small" label={copied === runtime.sign_out ? "Copied" : "Copy sign-out"} onclick={() => copy(runtime.sign_out!)} />{/if}
            </Row>
          {/each}
          <Row title="Run the copied command in a terminal, then choose Check again."><InkButton tier="secondary" size="small" label="Open Terminal" onclick={openTerminal} /></Row>
        </Card>
    {/if}
  </Advanced>
</Scroll>

{#if failure}
  <Dialog title={failure.title} message={failure.message} cancelTitle="Close" onclose={() => (failure = null)} />
{/if}

{#if removing}
  <Dialog
    title="Remove this API key?"
    message="I’ll remove it from this PC’s credential store."
    actions={[{ title: "Remove API key", destructive: true, onclick: () => dispatch({ type: "remove_profile", id: removing! }) }]}
    onclose={() => (removing = null)}
  />
{/if}

{#snippet modelPicker(options: { id: string | null; title: string }[], selected: string | null, key: PreferenceKey)}
  <Row title="Model" detail="Automatic answers quick questions with a fast model and bigger tasks with a stronger one.">
    <select class="t-body popup" aria-label="Model" value={selected ?? ""} onchange={(event) => setModel(key, event.currentTarget.value)}>
      {#each options as option (option.title)}<option value={option.id ?? ""}>{option.title}</option>{/each}
    </select>
  </Row>
{/snippet}

<style>
  .choice { display: flex; align-items: center; gap: 10px; text-align: left; padding: var(--space-section) var(--space-panel); }
  .choice:focus-visible, .pick:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--accent); border-radius: var(--radius-control); }
  .choice:disabled { opacity: 0.5; }
  .choice .text { flex: 1; min-width: 0; }
  .text { display: flex; flex-direction: column; gap: 2px; }
  .title-line { display: flex; align-items: center; gap: 6px; }
  .badge { padding: 1px 6px; border-radius: 999px; color: var(--accent); background: color-mix(in srgb, var(--accent) 14%, transparent); }
  .size { font-variant-numeric: tabular-nums; }
  .row-status { flex-shrink: 1; max-width: 45%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .agent { display: flex; align-items: baseline; gap: 8px; padding: var(--space-section) var(--space-panel); }
  .block { display: flex; flex-direction: column; align-items: flex-start; gap: 10px; padding: var(--space-section) var(--space-panel); }
  .block > * { max-width: 100%; }
  .steady :global(.ink:first-child) { min-width: 148px; font-variant-numeric: tabular-nums; }
  .line { display: flex; align-items: center; justify-content: space-between; gap: 12px; width: 100%; }
  .buttons, .inline { display: flex; align-items: center; gap: 8px; }
  .status { display: inline-flex; align-items: baseline; gap: 6px; }
  .field { display: flex; align-items: center; justify-content: space-between; gap: 12px; width: 100%; }
  .agent-picker { flex-wrap: wrap; }
  .agent-picker select { min-width: 0; max-width: 100%; }
  .block input.text-field { width: 100%; }
  .profile { display: flex; flex-direction: column; gap: 6px; width: 100%; }
  .head { display: flex; align-items: center; gap: 8px; }
  .pick { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 0; text-align: left; }
  .name { font-weight: 500; color: var(--text); }
  .disclosure-group { display: flex; flex-direction: column; gap: 10px; width: 100%; }
  .disclosure { display: flex; align-items: center; gap: 6px; min-height: 28px; text-align: left; align-self: flex-start; }
  .chevron { display: inline-flex; color: var(--text-secondary); transition: transform var(--snap); }
  .chevron.expanded { transform: rotate(90deg); }
  .nested { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding-left: 16px; }
  .mono-small { font: 400 11px/13px var(--mono); }
  .registry { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 12px; width: 100%; }
  .registry .text { flex: 1 1 140px; min-width: 0; overflow-wrap: anywhere; }
  .strong { font-weight: 500; color: var(--text); }
  .clamp { display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .existing { display: flex; flex-direction: column; gap: 6px; padding: var(--space-section) var(--space-panel); }
  .progress { padding: var(--space-section) var(--space-panel); }
  .screen { margin: 0; padding: var(--space-section) var(--space-panel); }
  @container (max-width: 375px) {
    .choice { display: grid; grid-template-columns: auto minmax(0, 1fr); align-items: start; row-gap: 4px; }
    .choice .text { overflow-wrap: anywhere; }
    .title-line, .line, .field, .buttons { flex-wrap: wrap; }
    .row-status, .size { grid-column: 2; max-width: 100%; }
  }
</style>
