/// <reference lib="dom" />

import type { ScrollPosition } from "../contract.ts";

/** Follow content and composer resizes until the reader scrolls away. Save once after a scroll gesture. */
export function trackTranscript(
  viewport: HTMLElement,
  initial: ScrollPosition | undefined,
  follow: (latest: boolean) => void,
  save: (position: ScrollPosition) => void,
) {
  let latest = initial?.follows_latest ?? true;
  let timer: ReturnType<typeof setTimeout> | undefined;
  viewport.scrollTop = initial && !latest ? initial.offset : viewport.scrollHeight;
  let offset = viewport.scrollTop;
  follow(latest);

  function flush() {
    clearTimeout(timer);
    timer = undefined;
    save({ offset, follows_latest: latest });
  }

  function read() {
    if (viewport.scrollTop === offset) return;
    offset = viewport.scrollTop;
    latest = offset + viewport.clientHeight >= viewport.scrollHeight - 32;
    follow(latest);
    clearTimeout(timer);
    timer = setTimeout(flush, 120);
  }

  function pin() {
    if (!latest) return;
    viewport.scrollTop = viewport.scrollHeight;
    offset = viewport.scrollTop;
  }

  const resize = new ResizeObserver(pin);
  resize.observe(viewport);
  resize.observe(viewport.firstElementChild!);
  viewport.addEventListener("scroll", read);
  return {
    jump() {
      latest = true;
      follow(true);
      pin();
      flush();
    },
    destroy() {
      resize.disconnect();
      viewport.removeEventListener("scroll", read);
      if (timer !== undefined) flush();
    },
  };
}
