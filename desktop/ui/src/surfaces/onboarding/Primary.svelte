<script lang="ts">
  import Icon from "../../components/Icon.svelte";
  import InkButton from "../../components/InkButton.svelte";

  let { title, icon, disabled = false, onclick }: { title: string; icon?: string; disabled?: boolean; onclick?: () => void } = $props();
</script>

<InkButton size="large" {disabled} {onclick}>
  <span class="label">
    {#if icon}<Icon name={icon} size={14} weight="semibold" />{/if}
    {title}
    <span class="hint"><Icon name="return" size={11} weight="semibold" /></span>
  </span>
</InkButton>

<style>
  .hint { display: inline-flex; opacity: 0.55; }
  .label { display: inline-flex; align-items: center; justify-content: center; gap: 10px; min-width: 168px; white-space: nowrap; font-variant-numeric: tabular-nums; }
</style>
