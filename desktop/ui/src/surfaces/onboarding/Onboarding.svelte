<script lang="ts">
  import { onDestroy } from "svelte";
  import { app, dispatch } from "../../lib/bridge.svelte.ts";
  import { measure } from "../../lib/measure.ts";
  import { reducedMotion } from "../../lib/platform.ts";
  import { isSubmit, onControl } from "../../lib/keys.ts";
  import type { Beat } from "../../../contract.ts";
  import Icon from "../../components/Icon.svelte";
  import WindowControl from "../../components/WindowControl.svelte";
  import BeatLayout from "./Beat.svelte";
  import Primary from "./Primary.svelte";
  import Footer from "./Footer.svelte";
  import Access from "./Access.svelte";
  import FirstGoal from "./FirstGoal.svelte";
  import Hello from "./Hello.svelte";
  import Interview from "./Interview.svelte";
  import Progress from "./Progress.svelte";
  import Setup from "./Setup.svelte";

  let { onheight }: { onheight: (height: number) => void } = $props();
  const beats: Beat[] = ["hello", "brain", "access", "interview", "first_goal"];
  const onboarding = $derived(app.state!.onboarding);
  const beat = $derived(onboarding.beat ?? "hello");
  const index = $derived(beats.indexOf(beat));
  const lead = $derived(onboarding.direction === "forward" ? 1 : -1);
  onDestroy(() => dispatch({ type: "measure_onboarding", height: null }));
  function submit(event: KeyboardEvent) {
    if (!isSubmit(event) || event.defaultPrevented || onControl(event.target) || (event.target as Element).closest("input, textarea, [role=tab], [role=radio]")) return;
    document.querySelector<HTMLButtonElement>(".content:last-child .ink.primary:not(:disabled)")?.click();
  }
  const interview = $derived(onboarding.interview);
  let resume = $state(false);
  $effect.pre(() => {
    if (beat !== "interview") resume = false;
    else if (interview && (interview.draft || interview.thinking || interview.extracting ||
    interview.import_failed || ["import_consent", "importing", "summary"].includes(interview.step.kind))) resume = true;
  });
  function step(_node: Element, { x, duration }: { x: number; duration: number }) {
    if (reducedMotion()) return { duration: 0 };
    return {
      duration,
      easing: (t: number) => 1 - (1 - t) ** 3,
      css: (t: number, u: number) => `transform:translateX(${u * x}px);opacity:${t}`,
    };
  }
</script>

<svelte:window onkeydown={submit} />

<div class="onboarding" role="presentation" use:measure={onheight}>
  <div class="top">
    {#if index > 0}
      <button class="link-text back t-chip" onclick={() => dispatch({ type: "onb_back" })}><Icon name="chevron.left" size={10} /> Back</button>
    {/if}
    {#if beat !== "hello"}
      <div class="progress"><Progress current={index} count={beats.length} /></div>
    {/if}
    <div class="close"><WindowControl icon="xmark" label="Close" onclick={() => dispatch({ type: "onb_close" })} /></div>
  </div>
  <div class="stage">
    {#key beat}
      <div class="content" in:step={{ x: 18 * lead, duration: 200 }} out:step={{ x: -12 * lead, duration: 120 }}>
        {#if beat === "hello"}<Hello />
        {:else if beat === "brain"}<Setup />
        {:else if beat === "access"}<Access />
        {:else if beat === "interview"}
          {#if resume}
            <Interview />
          {:else}
            <BeatLayout title="How I can help" message="Ask me to explain what’s on your screen or help you do something in an app. You can type or talk.">
              {#snippet actions()}
                <Footer>
                  {#snippet primary()}<Primary title="Try a request" onclick={() => dispatch({ type: "onb_skip" })} />{/snippet}
                  {#snippet trailing()}<button class="link link-text" onclick={() => dispatch({ type: "onb_close" })}>Skip</button>{/snippet}
                </Footer>
              {/snippet}
            </BeatLayout>
          {/if}
        {:else if beat === "first_goal"}<FirstGoal />{/if}
      </div>
    {/key}
  </div>
</div>

<style>
  .onboarding { width: 100%; max-width: 560px; margin: 0 auto; display: flex; flex-direction: column; }
  .top { position: relative; height: 32px; padding: 0 6px; display: flex; align-items: center; }
  .back { display: inline-flex; align-items: center; gap: 4px; padding: 6px 10px; border-radius: 999px; }
  .back:focus-visible { outline-offset: -2px; }
  .progress { position: absolute; left: 50%; transform: translateX(-50%); }
  .close { margin-left: auto; }
  .stage { display: grid; padding: 0 24px; }
  .content { grid-area: 1 / 1; min-width: 0; }
  @media (max-width: 545px) { .stage { padding: 0 10px; } }
</style>
