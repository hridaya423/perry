<script lang="ts">
  import { connect, invoke, SLICES } from "./lib/bridge.svelte.ts";
  import Notch from "./surfaces/notch/Notch.svelte";
  import PermissionHelper from "./surfaces/permissions/PermissionHelper.svelte";

  let { window: kind }: { window: string } = $props();
  const connection = connect(SLICES);

  function reportHit(panel: HTMLElement) {
    if (kind === "permission_helper") return;
    const update = () => {
      const { x, y, width, height } = panel.getBoundingClientRect();
      invoke("perry_notch_metrics", {
        metrics: { device_pixel_ratio: devicePixelRatio, hit: [{ x, y, width, height }] },
      });
    };
    const observer = new ResizeObserver(update);
    observer.observe(panel);
    window.addEventListener("resize", update);
    return { destroy() {
      observer.disconnect();
      window.removeEventListener("resize", update);
    } };
  }
</script>

{#await connection then}
  {#if kind === "permission_helper"}<PermissionHelper />{:else}<Notch />{/if}
{:catch}
  <div use:reportHit>
    <span role="alert">Perry couldn’t connect.</span>
    <button onclick={() => location.reload()}>Try again</button>
  </div>
{/await}

<style>
  div {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 16px;
    flex-wrap: wrap;
    width: fit-content;
    margin: 0 auto;
    padding: 16px 20px;
    border-radius: 0 0 22px 22px;
    background: #000;
    color: #fff9ef;
    font: 14px system-ui, sans-serif;
  }

  button {
    padding: 8px 16px;
    border-radius: 999px;
    background: #fff9ef;
    color: #080707;
    font-weight: 600;
  }

  button:active {
    opacity: 0.8;
  }
</style>
