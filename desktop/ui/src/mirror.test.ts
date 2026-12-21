import type { AppState, Snapshot, StateUpdate } from "./contract.ts";
import { cardAnswers, Mirror } from "./mirror.ts";

const fixture = (name: string): AppState =>
  JSON.parse(Deno.readTextFileSync(new URL(`../fixtures/${name}.json`, import.meta.url)));

Deno.test("a mirror applies only newer updates, per slice", () => {
  const running = fixture("running");
  const snapshot: Snapshot = { revision: 4, slices: [{ slice: "activity", value: running.activity }] };
  const mirror = new Mirror(fixture("empty"), snapshot);
  if (mirror.state.activity.title !== running.activity.title) throw new Error("snapshot not applied");
  const stale: StateUpdate = { revision: 4, slice: "activity", value: { ...running.activity, title: "stale" } };
  const newer: StateUpdate = { revision: 5, slice: "activity", value: { ...running.activity, title: "newer" } };
  if (mirror.apply(stale) || !mirror.apply(newer) || mirror.state.activity.title !== "newer") throw new Error("rule 3 broken");
});

Deno.test("every card kind is handled", () => {
  if (cardAnswers({ kind: "task_question", prompt: "Which?", choices: ["A"] })[0] !== "notch_answer") throw new Error();
});
