<script lang="ts">
  import { moodFace, shape, tip, type Face, type Status } from "../lib/character.ts";

  let {
    size = 24, status = "none", face = moodFace[status], tint = "var(--text)",
    gaze = [0, 0], lean = 0, stretch = 1, stretchAngle = Math.PI / 2,
    fold = 0, wingbeat = 1, level = 0.5, phase = 0.25,
  }: {
    size?: number; face?: Face; tint?: string; gaze?: [number, number]; status?: Status;
    lean?: number; stretch?: number; stretchAngle?: number; fold?: number;
    wingbeat?: number; level?: number; phase?: number;
  } = $props();

  const id = $props.id();
  const f = $derived(Math.min(1, Math.max(0, fold)));
  const bird = $derived(shape(face, f, wingbeat));
  const angle = $derived(lean + (bird.tilt + gaze[1] * 0.08) * (1 - f));
  const degrees = (radians: number) => radians * 180 / Math.PI;
  const posed = $derived(
    `translate(${tip[0] * f} ${tip[1] * f}) rotate(${degrees(stretchAngle + angle)}) scale(${stretch} ${1 / stretch}) rotate(${degrees(-stretchAngle)}) translate(${-tip[0] * f} ${-tip[1] * f})`,
  );
  const carbon = "#050504";
  const cream = "#fff7e8";
</script>

{#snippet plate(width: number, height: number, fill: string)}
  <rect x={-width/2} y={-height/2} {width} {height} rx={height/2} stroke={carbon} stroke-width="0.08" {fill} paint-order="stroke" />
  {#if fill === carbon}
    <rect x={-width/2} y={-height/2} {width} {height} rx={height/2} stroke={cream} stroke-opacity="0.28" stroke-width="0.035" {fill} paint-order="stroke" />
  {/if}
{/snippet}

<svg width={size} height={size} viewBox="-0.5 -0.5 1 1" overflow="visible" aria-hidden="true" class="character">
  <defs>
    {#if f > 0}
      <filter id="{id}-edge" x="-1" y="-1" width="3" height="3">
        <feDropShadow dx="0" dy="0.03" stdDeviation="0.05" flood-color="#000" flood-opacity="0.4" />
      </filter>
    {/if}
    {#if status === "working"}
      <linearGradient id="{id}-wake">
        <stop stop-color="var(--accent)" stop-opacity="0" />
        <stop offset="1" stop-color="var(--accent)" />
      </linearGradient>
    {/if}
  </defs>
  <g transform={posed} fill-rule="evenodd">
    {#if status === "working" && f < 1}
      {#each bird.wake as d}
        <path {d} fill="url(#{id}-wake)" />
      {/each}
    {/if}
    <g opacity={face === "asleep" ? 0.5 + 0.2 * f : 1}>
      {#if f > 0}
        <path d={bird.path} fill="none" stroke={carbon} stroke-width="0.07" stroke-linejoin="round" opacity={f} filter="url(#{id}-edge)" />
      {/if}
      <path d={bird.path} fill={tint} />
      {#if f > 0 || status === "listening"}
        <path d={bird.path} fill="var(--accent)" opacity={status === "listening" ? 1 : f} />
      {/if}
    </g>
  </g>
  {#if status !== "none"}
    <g transform="translate(0.47 {-0.5 + 0.14 * f}) scale(1.2)" fill={carbon}>
      {#if status === "working"}
        {@render plate(0.42, 0.42, carbon)}
        <path class="spin" d="M0.105 0A0.105 0.105 0 1 1 {0.105*Math.cos(4.2)} {0.105*Math.sin(4.2)}" stroke="var(--accent)" stroke-width="0.065" stroke-linecap="round" fill="none" />
      {:else if status === "listening"}
        {@render plate(0.5, 0.36, "var(--accent)")}
        {#each [0, 1, 2] as i}
          {@const wave = 0.5 + 0.5 * Math.sin(phase * 9 + i * 2.1)}
          {@const h = 0.08 + (0.06 + 0.12 * level) * (i === 1 ? 1 : 0.7) * (0.45 + 0.55 * wave)}
          <rect x={(i - 1) * 0.115 - 0.035} y={-h / 2} width="0.07" height={h} rx="0.035" fill="var(--on-accent)" />
        {/each}
      {:else if status === "thinking"}
        {@render plate(0.5, 0.3, carbon)}
        {#each [0, 1, 2] as i}
          {@const pulse = Math.max(0, Math.sin((phase - i * 0.22) * 2 * Math.PI))}
          <circle cx={(i - 1) * 0.125} r={0.0375 * (1 + 0.35 * pulse)} fill={cream} />
        {/each}
      {:else if status === "speaking"}
        {#each [0.17, 0.32] as r, i}
          {@const x = r * Math.cos(Math.PI / 15)}
          {@const y = r * Math.sin(Math.PI / 15)}
          <path d="M{y-0.16} {0.16-x}A{r} {r} 0 0 1 {x-0.16} {0.16-y}" stroke="var(--accent)" stroke-width="0.07" stroke-linecap="round" fill="none" opacity={i ? 0.35 + 0.65 * level : 1} />
        {/each}
      {:else if status === "done"}
        {@render plate(0.42, 0.42, "var(--success)")}
        <path d="M-0.09 0L-0.025 0.065L0.095 -0.075" stroke={carbon} stroke-width="0.075" stroke-linecap="round" stroke-linejoin="round" fill="none" />
      {:else if status === "needs_you"}
        {@render plate(0.42, 0.42, "var(--caution)")}
        <rect x="-0.035" y="-0.13" width="0.07" height="0.15" rx="0.035" />
        <circle cy="0.098" r="0.038" />
      {:else if status === "asleep"}
        {#each [phase % 1, (phase + 0.5) % 1] as p}
          {@const k = 0.12 + 0.08 * p}
          {@const d = `M${-0.1 + 0.3*p - k/2} ${0.1 - 0.46*p - k/2}h${k}l${-k} ${k}h${k}`}
          <g opacity={Math.sin(p * Math.PI)} fill="none">
            {#if f > 0}
              <path {d} stroke={carbon} stroke-width="0.13" stroke-linecap="round" stroke-linejoin="round" />
            {/if}
            <path {d} stroke={f > 0 ? cream : tint} stroke-width="0.06" stroke-linecap="square" />
          </g>
        {/each}
      {/if}
    </g>
  {/if}
</svg>

<style>
  .character { display: block; flex: none; }
  @media (prefers-reduced-motion: no-preference) {
    .spin { transform-origin: 0 0; animation: spin 0.85s linear infinite; }
  }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
