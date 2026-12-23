import { dismissable } from "./dismiss.ts";

const items = "[role^=menuitem]:not(:disabled)";

export function popover(node: HTMLElement, close: () => void) {
  const owner = node.parentElement ?? node;
  const focused = document.activeElement as HTMLElement | null;
  const opener = focused && focused !== document.body ? focused : owner.querySelector<HTMLElement>(":scope > button");
  const panel = node.closest(".content") ?? document.body;
  if (node.getBoundingClientRect().bottom > panel.getBoundingClientRect().bottom - 12) node.classList.add("above");
  const press = (event: PointerEvent) => {
    if (!owner.contains(event.target as Node)) close();
  };
  const escape = dismissable(node, () => {
    close();
    opener?.focus();
  });
  const move = (event: KeyboardEvent) => {
    if (event.key === "Tab") return close();
    const list = [...node.querySelectorAll<HTMLElement>(items)];
    const at = list.indexOf(document.activeElement as HTMLElement);
    const next = { ArrowDown: at + 1, ArrowUp: at < 0 ? -1 : at - 1, Home: 0, End: -1 }[event.key];
    if (next === undefined || !list.length) return;
    event.preventDefault();
    list.at(next % list.length)?.focus();
  };
  addEventListener("pointerdown", press, true);
  node.addEventListener("keydown", move);
  (node.querySelector<HTMLElement>("[aria-checked=true]") ?? node.querySelector<HTMLElement>(items))?.focus({ preventScroll: true });
  return {
    destroy() {
      removeEventListener("pointerdown", press, true);
      node.removeEventListener("keydown", move);
      escape.destroy();
    },
  };
}
