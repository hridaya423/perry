export const pages = {
  general: { title: "General", icon: "gearshape.fill", tint: "var(--tint-blue)" },
  voice: { title: "Voice", icon: "waveform", tint: "var(--tint-pink)" },
  brain: { title: "Brain", icon: "sparkles", tint: "var(--tint-lilac)" },
  privacy: { title: "Privacy", icon: "lock.fill", tint: "var(--tint-teal)" },
};

export type Page = keyof typeof pages;
export const tabs = Object.keys(pages) as Page[];
export const groups = [{ title: null, pages: tabs }];

export function page(stored: string): Page {
  switch (stored) {
    case "dictation": return "voice";
    case "perrys":
    case "runtimes": return "brain";
    case "memory":
    case "you":
    case "safety": return "privacy";
    default: return tabs.find(id => id === stored) ?? "general";
  }
}

export function pageTitle(stored: string): string {
  return pages[page(stored)].title;
}
