/// <reference lib="deno.ns" />
/// <reference lib="dom" />

import type { ScrollPosition } from "../contract.ts";
import { trackTranscript } from "./transcript.ts";

Deno.test("reading survives streamed content and only the final scroll offset is saved", async () => {
  const original = globalThis.ResizeObserver;
  let resized = () => {};
  globalThis.ResizeObserver = class {
    constructor(callback: ResizeObserverCallback) { resized = () => callback([], this); }
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  const viewport = Object.assign(new EventTarget(), {
    scrollTop: 0, scrollHeight: 1000, clientHeight: 340, firstElementChild: {},
  });
  const positions: ScrollPosition[] = [];
  let following = true;
  const reading = trackTranscript(
    viewport as unknown as HTMLElement, { offset: 156, follows_latest: false },
    (latest) => following = latest, (position) => positions.push(position),
  );
  try {
    if (following || viewport.scrollTop !== 156) throw new Error("lost reading position on mount");
    for (let n = 0; n < 12; n++) {
      viewport.scrollTop = 190 + n * 8;
      viewport.dispatchEvent(new Event("scroll"));
    }
    viewport.scrollHeight += 500;
    resized();
    if (viewport.scrollTop !== 278 || positions.at(0)) throw new Error("streaming moved the reader or saved a partial scroll");
    await new Promise((resolve) => setTimeout(resolve, 160));
    const saved = positions.shift();
    if (saved?.offset !== 278 || saved.follows_latest || positions.at(0)) throw new Error(JSON.stringify({ saved, positions }));
    reading.jump();
    viewport.scrollHeight += 300;
    resized();
    viewport.dispatchEvent(new Event("scroll"));
    if (!following || viewport.scrollTop !== viewport.scrollHeight) throw new Error("Latest lost the stream");
  } finally {
    reading.destroy();
    globalThis.ResizeObserver = original;
  }
  if (positions.length !== 1 || !positions[0].follows_latest) throw new Error("programmatic scroll echoed");
});
