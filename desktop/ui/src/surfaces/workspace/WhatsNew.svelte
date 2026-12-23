<script lang="ts">
  import { dispatch, showNotice } from "../../lib/bridge.svelte.ts";
  import { openUrl } from "../notch/links.ts";
  import InkButton from "../../components/InkButton.svelte";
  import SymbolTile from "../../components/SymbolTile.svelte";

  const rows = [
    { icon: "rectangle.topthird.inset.filled", tint: "var(--accent)", title: "Perry lives at the top of your screen", body: "Click it for conversations, tasks, routines and files." },
    { icon: "cursorarrow.rays", tint: "var(--tint-blue)", title: "Works next to your cursor", body: "I listen, point and work beside you in any app." },
    { icon: "puzzlepiece.extension", tint: "var(--tint-peach)", title: "Connect more apps", body: "Add your own connectors in Settings > Apps." },
  ];
  const releases = "https://github.com/hridaya423/perry/releases";

  function releaseNotes() {
    openUrl(releases).catch(() => showNotice(`I couldn’t open your browser. The notes are at ${releases}`));
  }
</script>

<div class="page">
  <div class="t-display">What’s new in Perry</div>
  <div class="rows">
    {#each rows as row}
      <div class="row">
        <SymbolTile icon={row.icon} tint={row.tint} size={32} />
        <div class="text"><span class="t-row-title">{row.title}</span><span class="t-body secondary-text">{row.body}</span></div>
      </div>
    {/each}
  </div>
  <div class="buttons">
    <InkButton label="Done" onclick={() => dispatch({ type: "whats_new_done" })} />
    <InkButton tier="secondary" label="Release notes" onclick={releaseNotes} />
  </div>
</div>

<style>
  .page { flex: 1; padding: 32px; display: flex; flex-direction: column; gap: 24px; max-width: 520px; }
  .rows { display: flex; flex-direction: column; gap: 18px; }
  .row { display: flex; gap: 14px; align-items: flex-start; }
  .text { display: flex; flex-direction: column; gap: 3px; }
  .buttons { display: flex; gap: 10px; }
</style>
