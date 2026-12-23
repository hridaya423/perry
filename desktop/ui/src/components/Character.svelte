<script lang="ts">
  import { body, faceCenter, faces, strokePath, type Face } from "../lib/character.ts";

  type Status = "none" | "listening" | "thinking" | "working" | "done" | "needs_you" | "asleep";
  let {
    size = 24,
    face = "open",
    tint = "var(--accent)",
    gaze = [0, 0],
    status = "none",
    lean = 0,
    stretch = 1,
    stretchAngle = Math.PI / 2,
  }: { size?: number; face?: Face; tint?: string; gaze?: [number, number]; status?: Status; lean?: number; stretch?: number; stretchAngle?: number } = $props();

  const strokes = $derived(faces[face]);
  const look = $derived([gaze[0] * 0.035, gaze[1] * 0.03] as const);
  const degrees = (radians: number) => (radians * 180) / Math.PI;
  const posed = $derived(
    lean === 0 && stretch === 1
      ? undefined
      : `translate(-0.3 -0.4) rotate(${degrees(stretchAngle + lean)}) scale(${stretch} ${1 / stretch}) rotate(${degrees(-stretchAngle)}) translate(0.3 0.4)`,
  );
  const filter = `perry-rim-${Math.random().toString(36).slice(2, 8)}`;
</script>

<svg width={size} height={size} viewBox="-0.5 -0.5 1 1" overflow="visible" aria-hidden="true" class="character">
  <defs>
    <filter id={filter} x="-1" y="-1" width="3" height="3">
      <feDropShadow dx="0" dy="0.025" stdDeviation="0.0225" flood-color="#000" flood-opacity="0.3" />
    </filter>
  </defs>
  <g transform={posed}>
  <path d={body} fill="none" stroke="#fff" stroke-width="0.14" stroke-linejoin="round" filter="url(#{filter})" />
  <path d={body} fill={tint} stroke="var(--carbon)" stroke-width="0.055" stroke-linejoin="round" />
  {#each [-1, 1] as side}
    {#if strokes.eye.width > 0.004}
      <path
        d={strokePath(strokes.eye)}
        transform="translate({faceCenter[0] + side * 0.085 + look[0]} {faceCenter[1] - 0.03 + look[1]}) scale(1.15)"
        stroke="var(--carbon)"
        stroke-width={strokes.eye.width}
        stroke-linecap="round"
        fill="none"
      />
    {/if}
  {/each}
  {#if strokes.mouth.width > 0.004}
    <path
      d={strokePath(strokes.mouth)}
      transform="translate({faceCenter[0] + look[0] * 0.6} {faceCenter[1] + 0.18 + look[1] * 0.6}) scale(1.15)"
      stroke="var(--carbon)"
      stroke-width={strokes.mouth.width}
      stroke-linecap="round"
      fill="none"
    />
  {/if}
  </g>
  {#if status !== "none"}
    <g transform="translate(0.44 -0.33) scale(1.4)">
      {#if status === "working"}
        <rect x="-0.21" y="-0.21" width="0.42" height="0.42" rx="0.21" fill="var(--carbon)" stroke="#fff" stroke-width="0.07" />
        <path class="spin" d="M0.105 0A0.105 0.105 0 1 1 -0.0525 -0.0909" stroke={tint} stroke-width="0.065" stroke-linecap="round" fill="none" />
      {:else if status === "listening"}
        <rect x="-0.25" y="-0.18" width="0.5" height="0.36" rx="0.18" fill="var(--carbon)" stroke="#fff" stroke-width="0.07" />
        {#each [-1, 0, 1] as i}
          <rect x={i * 0.115 - 0.04} y={i === 0 ? -0.1 : -0.07} width="0.08" height={i === 0 ? 0.2 : 0.14} rx="0.04" fill={tint} />
        {/each}
      {:else if status === "thinking"}
        {#each [[-0.07, 0.06, 0.09], [0.035, -0.05, 0.125], [0.17, -0.19, 0.17]] as [x, y, d]}
          <circle cx={x} cy={y} r={d / 2} fill="var(--carbon)" stroke="#fff" stroke-width="0.06" />
        {/each}
      {:else if status === "done"}
        <rect x="-0.21" y="-0.21" width="0.42" height="0.42" rx="0.21" fill="var(--carbon)" stroke="#fff" stroke-width="0.07" />
        <path d="M-0.09 0L-0.025 0.065L0.095 -0.075" stroke={tint} stroke-width="0.075" stroke-linecap="round" stroke-linejoin="round" fill="none" />
      {:else if status === "needs_you"}
        <rect x="-0.21" y="-0.21" width="0.42" height="0.42" rx="0.21" fill="var(--amber)" stroke="#fff" stroke-width="0.07" />
        <rect x="-0.035" y="-0.13" width="0.07" height="0.15" rx="0.035" fill="var(--carbon)" />
        <circle cx="0" cy="0.098" r="0.038" fill="var(--carbon)" />
      {:else if status === "asleep"}
        {#each [0.25, 0.75] as p}
          <path
            d="M{-0.1 + 0.3 * p - (0.12 + 0.08 * p) / 2} {0.1 - 0.46 * p - (0.12 + 0.08 * p) / 2}h{0.12 + 0.08 * p}l{-(0.12 + 0.08 * p)} {0.12 + 0.08 * p}h{0.12 + 0.08 * p}"
            stroke="var(--carbon)"
            stroke-width="0.065"
            stroke-linecap="round"
            stroke-linejoin="round"
            fill="none"
            opacity={Math.sin(p * Math.PI)}
          />
        {/each}
      {/if}
    </g>
  {/if}
</svg>

<style>
  .character {
    display: block;
    flex: none;
  }
  .spin {
    transform-origin: 0 0;
    animation: spin 0.85s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
