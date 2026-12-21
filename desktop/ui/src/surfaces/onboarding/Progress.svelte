<script lang="ts">
  let { current, count }: { current: number; count: number } = $props();
</script>

{#if count > 0}
  <div class="progress" role="img" aria-label="Step {current + 1} of {count}">
    {#each { length: count } as _, position}<span class="dot" class:current={position === current} class:past={position < current}></span>{/each}
  </div>
{/if}

<style>
  .progress { display: flex; gap: 6px; }
  .dot { width: 6px; height: 6px; border-radius: 3px; background: color-mix(in srgb, var(--text) 40%, transparent); transition: width 0.32s var(--ease-enter), background-color 0.32s var(--ease-enter); }
  .dot.past { background: color-mix(in srgb, var(--text) 70%, transparent); }
  .dot.current { width: 18px; background: var(--accent); }
</style>
