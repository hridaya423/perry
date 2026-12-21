/// <reference lib="deno.ns" />

import type { ThreadRow } from "../contract.ts";
import { historyDays } from "./history.ts";

const thread = (id: string, title: string, turns: [string, string, number][]): ThreadRow => ({
  id, title, created_at: 0, updated_at: 0, perry_id: null, source_service_id: null, waiting_inputs: [], draft: "", is_busy: false,
  displayed_turns: turns.map(([question, answer, at]) => ({ question, answer, at, answer_parts: [] })),
});

const noon = new Date(2026, 5, 10, 12).getTime() / 1000;
const threads = [
  thread("a", "Trip", [["Book a train", "Booked.", noon - 86_400], ["And a hotel", "Found one.", noon]]),
  thread("b", "Taxes", [["Sum the receipts", "412 euros.", noon - 60]]),
];

Deno.test("history lists every turn newest first, one group per day", () => {
  const got = historyDays(threads, "").map((day) => day.entries.map((entry) => entry.question));
  const want = [["And a hotel", "Sum the receipts"], ["Book a train"]];
  if (JSON.stringify(got) !== JSON.stringify(want)) throw new Error(JSON.stringify(got));
});

Deno.test("history search reads titles, questions and answers", () => {
  const found = (query: string) => historyDays(threads, query).flatMap((day) => day.entries.map((entry) => entry.key)).join();
  const cases = { " TRIP ": "a:1,a:0", receipts: "b:0", "412": "b:0", nothing: "" };
  for (const [query, want] of Object.entries(cases)) if (found(query) !== want) throw new Error(`${query}: ${found(query)}`);
});

Deno.test("an answer previews without its Markdown marks", () => {
  const [day] = historyDays([thread("c", "x", [["q", "## Plan\n- ship **Monday**\n```sh\nmake `all`\n```", noon]])], "");
  if (day.entries[0].answer !== "Plan ship Monday make all") throw new Error(JSON.stringify(day.entries[0].answer));
});
