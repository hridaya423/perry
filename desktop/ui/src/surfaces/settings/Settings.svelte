<script lang="ts">
  import { app } from "../../lib/bridge.svelte.ts";
  import { page } from "./pages.ts";
  import General from "./General.svelte";
  import Memory from "./Memory.svelte";
  import Voice from "./Voice.svelte";
  import Dictation from "./Dictation.svelte";
  import Shortcuts from "./Shortcuts.svelte";
  import Brain from "./Brain.svelte";
  import Apps from "./Apps.svelte";
  import Privacy from "./Privacy.svelte";

  const pages = { general: General, you: Memory, voice: Voice, dictation: Dictation, shortcuts: Shortcuts, brain: Brain, apps: Apps, privacy: Privacy };
  const Current = $derived(pages[page(app.state!.settings.preferences.settings_tab)]);
</script>

{#key Current}<Current />{/key}
