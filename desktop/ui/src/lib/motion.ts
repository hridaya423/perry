import type { TransitionConfig } from "svelte/transition";
import { reducedMotion } from "./platform.ts";

const shown = () => document.visibilityState === "visible";
const easeOut = (t: number) => 1 - (1 - t) ** 2;

export function pageIn(_node: Element): TransitionConfig {
  if (reducedMotion() || !shown()) return { duration: 0 };
  return { duration: 160, easing: easeOut, css: (t, u) => `opacity: ${t}; transform: translateY(${u * 3}px)` };
}

export function edge(_node: Element, { y }: { y: number }): TransitionConfig {
  if (reducedMotion() || !shown()) return { duration: 0 };
  return { duration: 160, easing: easeOut, css: (t, u) => `opacity: ${t}; transform: translateY(${u * y * 100}%)` };
}
