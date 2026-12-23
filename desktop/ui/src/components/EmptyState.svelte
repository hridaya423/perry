<script lang="ts">
  import type { Face } from "../lib/character.ts";
  import Character from "./Character.svelte";
  import InkButton from "./InkButton.svelte";

  let { title, message, action, face = "asleep", onaction }: { title: string; message: string; action?: string; face?: Face; onaction?: () => void } = $props();
</script>

<div class="empty">
  <span class="mark"><Character size={34} {face} /></span>
  <div class="t-heading">{title}</div>
  <div class="t-body secondary-text message">{message}</div>
  {#if action}<div class="action"><InkButton size="small" label={action} onclick={onaction} /></div>{/if}
</div>

<style>
  .empty { display: flex; flex-direction: column; align-items: center; gap: 10px; text-align: center; margin: auto; }
  .mark { opacity: 0.9; }
  .message { max-width: 300px; }
  .action { margin-top: 8px; }
</style>
