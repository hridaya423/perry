<script lang="ts">
  let { selected }: { selected: boolean } = $props();
</script>

<span class="ring" class:selected><span class="dot"></span></span>

<style>
  .ring { width: 15px; height: 15px; border-radius: 50%; box-shadow: inset 0 0 0 1.5px var(--icon); display: grid; place-items: center; flex: none; }
  .selected { box-shadow: inset 0 0 0 1.5px var(--accent); }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--accent); opacity: 0; }
  .selected .dot { opacity: 1; }
</style>
