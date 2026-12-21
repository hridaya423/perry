<script lang="ts">
  import { onMount } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { reducedMotion } from "../../lib/platform.ts";
  import { isSubmit } from "../../lib/keys.ts";
  import { hello, helloFrame } from "../../lib/ink.ts";
  import Character from "../../components/Character.svelte";
  import Primary from "./Primary.svelte";

  let name = $state(app.state!.onboarding.interview?.facts.name ?? "");
  const reduced = reducedMotion();
  let settled = $state(reduced);
  let field = $state<HTMLInputElement | null>(null);
  let time = $state(reduced ? hello.duration : 0);
  const frame = $derived(helloFrame(time));
  const mascot = hello.mascot;
  onMount(() => {
    dispatch({ type: "refresh_setup_states" });
    let start: number | null = null;
    let request = 0;
    const tick = (now: number) => {
      if (start === null && !app.state?.notch.open) {
        request = requestAnimationFrame(tick);
        return;
      }
      start ??= now;
      time = Math.min((now - start) / 1000, hello.duration);
      if (time >= hello.lift.end) settled = true;
      if (time < hello.duration) request = requestAnimationFrame(tick);
    };
    if (time < hello.duration) request = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(request);
  });
  function finish() {
    settled = true;
    time = hello.duration;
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
  <button class="ink" onclick={finish} aria-hidden="true" tabindex="-1">
    <svg viewBox="0 0 {hello.canvas.width} {hello.canvas.height}" overflow="visible">
      {#if frame.stroke}<path d={frame.stroke} fill="var(--text)" />{/if}
      {#if frame.head}<circle cx={frame.head.point.x} cy={frame.head.point.y} r={frame.head.width / 2} fill="var(--text)" />{/if}
      {#if frame.dot !== null}<circle cx={hello.period.x} cy={hello.period.y} r={hello.periodRadius * (0.4 + 0.6 * frame.dot)} fill="var(--text)" />{/if}
      {#if frame.mascot}
        <g transform="translate({frame.mascot.point.x + 0.3 * mascot - mascot / 2} {frame.mascot.point.y + 0.4 * mascot - mascot / 2})" opacity={frame.mascot.opacity}>
          <Character size={mascot} face={frame.mascot.pose.face} gaze={frame.mascot.pose.gaze} lean={frame.mascot.pose.lean} stretch={frame.mascot.pose.stretch} stretchAngle={frame.mascot.pose.stretchAngle} />
        </g>
      {/if}
    </svg>
  </button>
  {#if settled}
    <div class="peek"><Character size={30} face="happy" gaze={[0, 0.9]} /></div>
    <p class="t-input secondary-text late" style:--delay="0.06s">I’m Perry. I live at the top of your screen.{"\n"}What should I call you?</p>
    <input class="t-input late" style:--delay="0.1s" placeholder="Your name" bind:this={field} bind:value={name} aria-label="Your name" onkeydown={(event) => isSubmit(event) && accept()} />
    <div class="late button" style:--delay="0.14s"><Primary title="Continue" onclick={accept} /></div>
  {/if}
</div>

<style>
  .hello { position: relative; display: flex; flex-direction: column; align-items: center; }
  .ink { width: 100%; max-width: 340px; height: 116px; margin-top: 4px; padding: 0; cursor: default; overflow: visible; }
  .ink > svg { width: 100%; height: 100%; }
  .peek { position: absolute; top: -26px; width: 30px; height: 24px; display: flex; align-items: flex-end; animation: drop 859ms 0.81s var(--peek) both; }
  @keyframes drop { from { transform: translateY(-48px); } }
  p { margin: 0; line-height: 1.4; white-space: pre-line; }
  input { width: 220px; height: 40px; margin-top: 16px; border-radius: 22px; background: var(--surface); border: 1px solid var(--separator); color: var(--text); text-align: center; padding: 0 18px; outline: none; user-select: text; -webkit-user-select: text; }
  input:focus { outline: none; border-color: color-mix(in srgb, var(--accent) 50%, transparent); }
  .button { margin-top: 20px; margin-bottom: 4px; }
  .late { animation: rise 0.5s var(--delay) var(--ease-enter) both; }
  @keyframes rise { from { opacity: 0; transform: translateY(8px); } }
  @media (prefers-reduced-motion: reduce) { .late, .peek { animation: none; } }
</style>
