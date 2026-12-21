<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, message, art, detail, actions }: { title?: string; message?: string; art?: Snippet; detail?: Snippet; actions?: Snippet } = $props();
</script>

<div class="beat">
  {#if art}<div class="art">{@render art()}</div>{:else}<div class="spacer"></div>{/if}
  {#if title}<h2 class="t-display">{title}</h2>{/if}
  {#if message}<p class="t-input secondary-text">{message}</p>{/if}
  {#if detail}<div class="detail">{@render detail()}</div>{/if}
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
</div>

<style>
  .beat { display: flex; flex-direction: column; align-items: center; text-align: center; }
  .art { height: 56px; width: 100%; display: grid; place-items: center; }
  .spacer { height: 12px; }
  h2 { margin: 0; letter-spacing: -0.4px; }
  p { margin: 6px 0 0; max-width: 400px; line-height: 1.4; white-space: pre-line; }
  .detail { width: 100%; max-width: 420px; padding-top: 10px; }
  .actions { padding-top: 20px; width: 100%; }
</style>
