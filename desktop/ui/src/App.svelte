<script lang="ts">
  import { app } from "./lib/bridge.svelte.ts";
  import Notch from "./surfaces/notch/Notch.svelte";
  import PermissionHelper from "./surfaces/permissions/PermissionHelper.svelte";

  let { window: kind }: { window: string } = $props();
</script>

{#if app.state}
  {#if kind === "permission_helper"}<PermissionHelper />{:else}<Notch />{/if}
{/if}
