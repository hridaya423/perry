<script lang="ts">
  import { appIcon } from "../lib/applications.svelte.ts";

  let { id = "", name, wordmark = false, size = wordmark ? 22 : 28 }: { id?: string; wordmark?: boolean; name?: string; size?: number } = $props();
  const source = $derived(wordmark ? null : appIcon(id));
</script>

{#if wordmark}
  <img class="mark" src="./perry-wordmark.svg" height={size} width={size * 569.23 / 118} alt="Perry" />
{:else if source}
  <img class="mark" src={source} width={size} height={size} alt="" />
{:else}
  <span class="mark mono" style:width="{size}px" style:height="{size}px" style:border-radius="{size * 0.225}px" style:font-size="{size * 0.5}px">{(name ?? id).charAt(0).toUpperCase()}</span>
{/if}

<style>
  .mark { flex: none; object-fit: contain; }
  .mono { display: grid; place-items: center; background: var(--chip); color: var(--text); font-weight: 600; line-height: 1; }
</style>
