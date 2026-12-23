<script lang="ts">
  import type { FileToApprove } from "../contract.ts";

  let { file }: { file: FileToApprove } = $props();
  const bytes = $derived(new TextEncoder().encode(file.contents).length);
</script>

<div class="t-body">I’ll create one file in this task’s folder. I’ll not overwrite an existing file.</div>
<div class="t-code selectable path">{file.path}</div>
<div class="t-meta">File contents · {bytes} bytes</div>
<div class="contents scroll t-code selectable">{file.contents === "" ? "This file will be empty." : file.contents}</div>

<style>
  .path { overflow-wrap: anywhere; }
  .contents { flex: 1; min-height: 140px; white-space: pre-wrap; overflow-wrap: anywhere; }
  .selectable { user-select: text; -webkit-user-select: text; }
</style>
