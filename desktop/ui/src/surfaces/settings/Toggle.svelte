<script lang="ts">
  import { dispatch } from "../../lib/bridge.svelte.ts";
  import type { PreferenceKey } from "../../../contract.ts";
  import Switch from "../../components/Switch.svelte";

  let { title, detail, on, key, disabled = false, onchange }: { title: string; detail?: string | null; on: boolean; key?: PreferenceKey; disabled?: boolean; onchange?: (on: boolean) => void } = $props();
</script>

<div class="row">
  <Switch {on} {disabled} label={title} onchange={(value) => (onchange ? onchange(value) : key && dispatch({ type: "set_preference", key, value }))}>
    <span class="t-body">{title}</span>
    {#if detail}<span class="t-secondary secondary-text">{detail}</span>{/if}
  </Switch>
</div>

<style>
  .row { padding: var(--space-section) var(--space-panel); }
</style>
