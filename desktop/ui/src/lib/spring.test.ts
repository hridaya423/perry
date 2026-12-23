/// <reference lib="deno.ns" />
/// <reference lib="dom" />

import { SpringGroup, motion } from "./spring.ts";

Deno.test("a spring lands on its target when the page gets no animation frames", async () => {
  const frames = globalThis as unknown as { requestAnimationFrame: (callback: FrameRequestCallback) => number; cancelAnimationFrame: (id: number) => void };
  const [request, cancel] = [frames.requestAnimationFrame, frames.cancelAnimationFrame];
  frames.requestAnimationFrame = () => 1;
  frames.cancelAnimationFrame = () => {};
  try {
    let shown = { width: 780, height: 520 };
    const group = new SpringGroup(shown, (values) => (shown = values));
    group.to({ width: 404, height: 156 }, motion.resize);
    await new Promise((resolve) => setTimeout(resolve, 1400));
    if (shown.width !== 404 || shown.height !== 156) throw new Error(`stuck at ${shown.width}x${shown.height}`);
  } finally {
    frames.requestAnimationFrame = request;
    frames.cancelAnimationFrame = cancel;
  }
});
