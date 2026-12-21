/// <reference lib="deno.ns" />

import { hello, helloFrame, splitMix } from "./ink.ts";

Deno.test("the ink generator is SplitMix64, as the Mac's InkStroke", () => {
  const unit = splitMix(0n);
  const first = unit();
  const want = Number(0xe220a8397b1dcdafn >> 11n) / 2 ** 53;
  if (first !== want) throw new Error(`first draw ${first}, not ${want}`);
});

Deno.test("hello writes in the Mac's beats: arrive, write, dot, leap away", () => {
  const arriving = helloFrame(0.2);
  if (arriving.stroke !== null || !arriving.mascot || arriving.mascot.opacity <= 0) throw new Error("the pen arrives before any ink");
  const writing = helloFrame(1.4);
  if (!writing.stroke || !writing.head || writing.dot !== null || writing.mascot?.pose.face !== "focused") throw new Error("mid-word the ink grows under a focused pen");
  const dotted = helloFrame(3.0);
  if (dotted.head !== null || dotted.dot === null || dotted.mascot?.pose.face !== "happy") throw new Error("after the lift the period lands and the pen is happy");
  const done = helloFrame(hello.duration);
  if (done.mascot !== null || done.dot !== 1 || !done.stroke) throw new Error("at the end the word and period stay and the pen is gone");
  const strokeLength = (frame: ReturnType<typeof helloFrame>) => frame.stroke!.split("L").length;
  if (strokeLength(writing) >= strokeLength(done)) throw new Error("the ink grows over time");
});
