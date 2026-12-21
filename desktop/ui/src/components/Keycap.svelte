<script lang="ts">
  let { keys }: { keys: string } = $props();
</script>

<span class="keycap">{keys}</span>

<style>
  .keycap {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 22px;
    min-height: 20px;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--surface);
    box-shadow: inset 0 0 0 1px var(--separator), 0 1px 0 rgba(0, 0, 0, 0.5);
    font: 500 12px/1 var(--rounded);
    color: var(--text);
  }
</style>
