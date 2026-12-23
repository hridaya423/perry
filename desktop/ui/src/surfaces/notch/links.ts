import { invoke } from "../../lib/bridge.svelte.ts";

/** Opens a web page in the person's browser; rejects with the system's reason when it can't. */
export async function openUrl(url: string): Promise<void> {
  const sent = invoke<void>("perry_open_url", { url });
  if (sent) await sent;
  else window.open(url, "_blank", "noopener,noreferrer");
}

export function openLink(event: MouseEvent) {
  const anchor = (event.target as Element).closest("a");
  if (!anchor) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.type === "auxclick" && event.button !== 1) return;
  const url = anchor.getAttribute("href") ?? "";
  if (!/^https?:\/\//i.test(url)) return;
  openUrl(url).catch((error) => couldNotOpen(anchor, url, String(error)));
}

function couldNotOpen(anchor: HTMLAnchorElement, url: string, reason: string) {
  if (anchor.nextElementSibling?.classList.contains("link-failed")) anchor.nextElementSibling.remove();
  const note = document.createElement("span");
  note.className = "link-failed";
  note.setAttribute("role", "status");
  note.textContent = ` (${reason.replace(/\.$/, "")}. Link copied.)`;
  anchor.after(note);
  navigator.clipboard?.writeText(url).catch(() => {
    note.textContent = ` (${reason.replace(/\.$/, "")}. Copy the link: ${url})`;
  });
}
