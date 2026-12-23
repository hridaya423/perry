import type { ThreadRow } from "../contract.ts";

export type HistoryEntry = { key: string; thread: string; title: string; question: string; answer: string; at: number };
export type HistoryDay = { day: string; entries: HistoryEntry[] };

/** A one-line preview reads as text, without the answer's Markdown marks. */
const plain = (markdown: string) => markdown.replace(/```\w*|\*\*|__|`|^\s*(?:#{1,6}|[-*+])\s+/gm, "").replace(/\s+/g, " ").trim();

const dayName = (at: number) => new Date(at * 1000).toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" });

/** Every conversation turn that matches `query`, newest first, grouped by local day. `at` is in seconds since 1970. */
export function historyDays(threads: ThreadRow[], query: string): HistoryDay[] {
  const needle = query.trim().toLowerCase();
  const entries = threads
    .flatMap((thread) => thread.displayed_turns.map((turn, index) => ({ key: `${thread.id}:${index}`, thread: thread.id, title: thread.title, question: turn.question, answer: plain(turn.answer), at: turn.at })))
    .filter((entry) => !needle || `${entry.title} ${entry.question} ${entry.answer}`.toLowerCase().includes(needle))
    .sort((a, b) => b.at - a.at);
  const days: HistoryDay[] = [];
  for (const entry of entries) {
    const day = dayName(entry.at);
    if (days.at(-1)?.day === day) days.at(-1)!.entries.push(entry);
    else days.push({ day, entries: [entry] });
  }
  return days;
}
