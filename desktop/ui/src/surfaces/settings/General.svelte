<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { gestureVerb, keys } from "../../lib/gesture.ts";
  import { system } from "../../lib/platform.ts";
  import InkButton from "../../components/InkButton.svelte";
  import Advanced from "./Advanced.svelte";
  import Shortcuts from "./Shortcuts.svelte";
  import Card from "./Card.svelte";
  import Row from "./Row.svelte";
  import Scroll from "./Scroll.svelte";
  import Toggle from "./Toggle.svelte";

  const preferences = $derived(app.state!.settings.preferences);
  const wayland = $derived(app.state!.settings.wayland);
  const icon = system === "windows" ? "tray icon" : "panel icon";
  const reach = $derived(
    wayland
      ? `Perry stays reachable from its ${icon}.`
      : `When hidden, ${gestureVerb(preferences.talk_gesture).toLowerCase()} ${keys(preferences.talk_gesture)} to talk, or use the ${icon}.`,
  );
</script>

<Scroll>
  <Card>
    <Toggle title="Open at login" on={preferences.open_at_login} key="perry.onboarding.openAtLogin" />
    <Toggle title="Show Perry at the top of the screen" detail={preferences.notch_status_enabled ? null : reach} on={preferences.notch_status_enabled} key="perry.notchStatus.enabled" />
    <Toggle title="Sounds" on={preferences.sounds_enabled} key="perry.sounds.enabled" />
  </Card>
  <Shortcuts />
  <Card>
    <Row title={preferences.last_seen_version ? `Perry ${preferences.last_seen_version}` : "Perry"}>
      <InkButton tier="secondary" size="small" label="Check for updates" onclick={() => dispatch({ type: "check_for_updates" })} />
      <InkButton tier="secondary" size="small" label="Quit" onclick={() => dispatch({ type: "quit" })} />
    </Row>
  </Card>
  <Advanced>
    <Card>
      <Row title="Replay the intro" detail="Walk through setup again. Your settings stay as they are.">
        <InkButton tier="secondary" size="small" label="Replay" onclick={() => dispatch({ type: "run_onboarding", force: true })} />
      </Row>
      <Row title="What’s new">
        <InkButton tier="secondary" size="small" label="Show" onclick={() => dispatch({ type: "show_whats_new" })} />
      </Row>
    </Card>
  </Advanced>
</Scroll>
