<script lang="ts">
  import Icon from "./Icon.svelte";

  let { kind }: { kind: "ok" | "attention" | "failed" } = $props();
  const glyph = { ok: ["checkmark", "var(--success)"], attention: ["exclamationmark.triangle", "var(--caution)"], failed: ["xmark", "var(--danger)"] } as const;
</script>

<span style="color: {glyph[kind][1]}"><Icon name={glyph[kind][0]} size={13} weight="semibold" /></span>
