<script lang="ts">
  import Icon from "./Icon.svelte";

  let { icon, tint, size = 22 }: { icon: string; tint: string; size?: number } = $props();
</script>

<span class="tile" style="--tint: {tint}; width: {size}px; height: {size}px; border-radius: {size * 0.29}px">
  <Icon name={icon} size={size * 0.48} weight="semibold" />
</span>

<style>
  .tile {
    display: grid;
    place-items: center;
    flex: none;
    color: var(--tint);
    background: color-mix(in srgb, var(--tint) 18%, transparent);
  }
</style>
