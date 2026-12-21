export type Page = "general" | "you" | "voice" | "dictation" | "shortcuts" | "brain" | "apps" | "privacy";

const aliases: Record<string, Page> = { runtimes: "brain", integrations: "apps", memory: "you", safety: "privacy", perrys: "brain" };

export const pages: Record<Page, { title: string; icon: string; tint: string }> = {
  general: { title: "General", icon: "gearshape.fill", tint: "var(--tint-blue)" },
  you: { title: "Memory", icon: "person.crop.circle.fill", tint: "var(--tint-peach)" },
  voice: { title: "Voice", icon: "waveform", tint: "var(--tint-pink)" },
  dictation: { title: "Dictation", icon: "mic.fill", tint: "var(--tint-teal)" },
  shortcuts: { title: "Shortcuts", icon: "keyboard", tint: "var(--tint-blue)" },
  brain: { title: "Brain", icon: "sparkles", tint: "var(--tint-lilac)" },
  apps: { title: "Apps", icon: "square.grid.2x2.fill", tint: "var(--tint-pink)" },
  privacy: { title: "Privacy", icon: "lock.fill", tint: "var(--tint-teal)" },
};

export const groups: Array<{ title: string | null; pages: Page[] }> = [
  { title: null, pages: ["general", "you"] },
  { title: "Talk", pages: ["voice", "dictation", "shortcuts"] },
  { title: "Connect", pages: ["brain", "apps"] },
  { title: "Trust", pages: ["privacy"] },
];

export function page(stored: string): Page {
  return aliases[stored] ?? (stored in pages ? (stored as Page) : "general");
}

export function pageTitle(stored: string): string {
  return pages[page(stored)].title;
}
