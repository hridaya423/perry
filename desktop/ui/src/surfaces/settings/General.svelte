<script lang="ts">
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { gestureVerb, keys } from "../../lib/gesture.ts";
  import { system } from "../../lib/platform.ts";
  import InkButton from "../../components/InkButton.svelte";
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
      : `Perry stays reachable: ${gestureVerb(preferences.talk_gesture).toLowerCase()} ${keys(preferences.talk_gesture)} to talk, or use the ${icon}.`,
  );
</script>

<Scroll>
  <Card title="Top of the screen">
    <Toggle title="Show Perry’s eyes" detail="Perry’s eyes rest at the top of the screen. Turn this off to hide them. {reach}" on={preferences.notch_status_enabled} key="perry.notchStatus.enabled" />
    <Toggle title="Quick peek on hover" detail={wayland ? "Wayland doesn’t tell apps where the pointer is, so Perry can’t peek. Click Perry at the top of the screen instead." : "Point at Perry at the top of the screen to see what it’s doing."} on={preferences.notch_hover_peek && !wayland} disabled={wayland} key="perry.notch.hoverPeek" />
    <Toggle title="Sounds" detail="A soft cue when Perry starts listening and when a task is done." on={preferences.sounds_enabled} key="perry.sounds.enabled" />
  </Card>
  <Card title="Startup">
    <Toggle title="Open at login" on={preferences.open_at_login} key="perry.onboarding.openAtLogin" />
    <Row title="Replay the intro" detail="Walk through setup again. Your settings stay as they are.">
      <InkButton tier="secondary" size="small" label="Replay" onclick={() => dispatch({ type: "run_onboarding", force: true })} />
    </Row>
  </Card>
  <Card title={preferences.last_seen_version ? `Perry ${preferences.last_seen_version}` : "Perry"}>
    <Row title="Updates">
      <InkButton tier="secondary" size="small" label="Check for updates" onclick={() => dispatch({ type: "check_for_updates" })} />
    </Row>
    <Row title="What’s new">
      <InkButton tier="secondary" size="small" label="Show" onclick={() => dispatch({ type: "show_whats_new" })} />
    </Row>
  </Card>
</Scroll>
