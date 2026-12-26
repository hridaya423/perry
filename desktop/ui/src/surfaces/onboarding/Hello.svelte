<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { reducedMotion } from "../../lib/platform.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import Character from "../../components/Character.svelte";
  import Primary from "./Primary.svelte";

  let name = $state(app.state!.onboarding.interview?.facts.name ?? "");
  const reduced = reducedMotion() || app.state!.onboarding.direction === "backward";
  let settled = $state(reduced);
  let field = $state<HTMLInputElement | null>(null);
  const duration = 1.7;
  let time = $state(reduced ? duration : 0);
  let word = $state<SVGTextElement>();
  let dot = $state(350);
  let request = 0;

  function flight(seconds: number, x: number) {
    const phase = (start: number, end: number) => Math.min(1, Math.max(0, (seconds - start) / (end - start)));
    const ease = (t: number) => 1 - (1 - t) ** 3;
    const curve = (a: number, b: number, c: number, t: number) => (1 - t) ** 2 * a + 2 * t * (1 - t) * b + t * t * c;
    const sweep = phase(0, .62);
    const turn = phase(.62, .98);
    const press = phase(.98, 1.16);
    const leap = phase(1.24, 1.66);
    const open = ease(Math.min(1, leap * 1.8));
    const fold = turn * turn * (3 - 2 * turn) * (1 - open);
    const lean = sweep < 1 ? Math.atan2(-20 - 18 * sweep, 300 + (x - 458) * sweep) : -.13 * (1 - fold - open) - 1.75 * open;
    const px = sweep < 1 ? curve(-90, 210, x + 52, sweep) : leap ? curve(x, x - 30, 220, leap ** 2) : curve(x + 52, x + 66, x, ease(turn));
    const py = sweep < 1 ? curve(104, 84, 46, sweep) : leap ? curve(104, 10, -150, leap ** 2) : curve(46, -6, 104, ease(turn));
    const edge = sweep < 1 ? px - 40 : 440 + 200 * turn;
    return { px, py, edge, fold, lean, opacity: 1 - leap ** 4, radius: 10 * ease(press), stretch: 1 - .14 * Math.sin(Math.PI * press) };
  }
  const frame = $derived(flight(time, dot));
  onMount(() => {
    dispatch({ type: "refresh_setup_states" });
    let start: number | null = null;
    if (word) dot = 224 + word.getComputedTextLength() / 2;
    const tick = (now: number) => {
      if (start === null && !app.state?.notch.open) {
        request = requestAnimationFrame(tick);
        return;
      }
      start ??= now;
      time = Math.min((now - start) / 1000, duration);
      if (time >= 1.16) settled = true;
      if (time < duration) request = requestAnimationFrame(tick);
    };
    if (time < duration) request = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(request);
  });
  function finish() {
    cancelAnimationFrame(request);
    settled = true;
    time = duration;
  }
  $effect(() => {
    if (settled && field) {
      field.focus();
      field.setSelectionRange(field.value.length, field.value.length);
    }
  });
  const accept = () => dispatch({ type: "onb_accept_name", name });
</script>

<div class="hello" aria-label="Hello">
  <button class="flight" onclick={finish} aria-label="Skip greeting" disabled={settled}>
    <svg viewBox="0 0 440 150" overflow="visible" aria-hidden="true">
      <defs>
        <linearGradient id="reveal" gradientUnits="userSpaceOnUse" x1={frame.edge - 170} x2={frame.edge}>
          <stop stop-color="var(--text)" />
          <stop offset="1" stop-color="var(--accent)" />
        </linearGradient>
        <clipPath id="sweep"><rect width={Math.max(0, frame.edge)} height="150" /></clipPath>
      </defs>
      <text bind:this={word} x="206" y="114" text-anchor="middle" fill="url(#reveal)" clip-path="url(#sweep)">Hello</text>
      <circle cx={dot} cy="104" r={frame.radius} fill="var(--accent)" />
      {#if frame.opacity > 0}
        <g transform="translate({frame.px} {frame.py}) rotate({frame.lean * 180 / Math.PI}) scale(1 {frame.stretch}) translate({-84 * (1 - .8 * frame.fold)} {-42 - 84 * (.0414 - .4414 * frame.fold)})" opacity={frame.opacity}>
          <Character size={84} fold={frame.fold} />
        </g>
      {/if}
    </svg>
  </button>
  {#if settled}
    <div class="peek"><Character size={30} fold={1} /></div>
    <p class="t-input secondary-text late" style:--delay="0.06s">I’m Perry. I live at the top of your screen.{"\n"}What should I call you?</p>
    <input class="t-input late" style:--delay="0.1s" placeholder="Your name" bind:this={field} bind:value={name} aria-label="Your name" onkeydown={(event) => isSubmit(event) && accept()} />
    <div class="late button" style:--delay="0.14s"><Primary title="Continue" onclick={accept} /></div>
  {/if}
</div>

<style>
  .hello { position: relative; display: flex; flex-direction: column; align-items: center; }
  .flight { width: 100%; max-width: 340px; height: 116px; margin-top: 4px; padding: 0; cursor: default; overflow: visible; }
  .flight > svg { width: 100%; height: 100%; }
  .peek { position: absolute; top: -26px; width: 30px; height: 24px; display: flex; align-items: flex-end; animation: drop 859ms 0.56s var(--peek) both; }
  @keyframes drop { from { transform: translateY(-48px); } }
  .flight:disabled { opacity: 1; }
  text { font: 600 116px system-ui, sans-serif; letter-spacing: -6px; }
  p { text-align: center; margin: 0; line-height: 1.4; white-space: pre-line; }
  input { width: 220px; height: 40px; margin-top: 16px; border-radius: 22px; background: var(--surface); border: 1px solid var(--separator); color: var(--text); text-align: center; padding: 0 18px; outline: none; user-select: text; -webkit-user-select: text; }
  input:focus { outline: none; border-color: color-mix(in srgb, var(--accent) 50%, transparent); }
  .button { margin-top: 20px; margin-bottom: 4px; }
  .late { animation: rise 0.5s var(--delay) var(--ease-enter) both; }
  @keyframes rise { from { opacity: 0; transform: translateY(8px); } }
  @media (prefers-reduced-motion: reduce) { .late, .peek { animation: none; } }
</style>
