type Layer = { node: HTMLElement; close: () => void };

const layers: Layer[] = [];

function onkeydown(event: KeyboardEvent) {
  if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
  const top = layers.findLast((layer) => !layer.node.closest("[inert]"));
  if (!top) return;
  event.preventDefault();
  event.stopPropagation();
  top.close();
}

/**
 * Escape closes the newest open layer and goes no further, so the panel stays up. It listens in the capture
 * phase: the panel's own Escape handler is registered first and would otherwise collapse the panel too.
 * A layer in a parked (`inert`) view is skipped.
 */
export function dismissable(node: HTMLElement, close: () => void) {
  if (!layers.length) addEventListener("keydown", onkeydown, true);
  const layer = { node, close };
  layers.push(layer);
  return {
    update(next: () => void) {
      layer.close = next;
    },
    destroy() {
      layers.splice(layers.indexOf(layer), 1);
      if (!layers.length) removeEventListener("keydown", onkeydown, true);
    },
  };
}

const focusable = "button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), a[href]";

/** A dialog or sheet: focus moves in, Tab stays in, Escape closes it, and focus returns to what opened it. */
export function modal(node: HTMLElement, close: () => void) {
  const opener = document.activeElement as HTMLElement | null;
  const layer = dismissable(node, close);
  node.querySelector<HTMLElement>(focusable)?.focus();
  const tab = (event: KeyboardEvent) => {
    if (event.key !== "Tab") return;
    const items = [...node.querySelectorAll<HTMLElement>(focusable)];
    const edge = event.shiftKey ? items[0] : items.at(-1);
    if (document.activeElement !== edge) return;
    event.preventDefault();
    (event.shiftKey ? items.at(-1) : items[0])?.focus();
  };
  node.addEventListener("keydown", tab);
  return {
    update: layer.update,
    destroy() {
      node.removeEventListener("keydown", tab);
      layer.destroy();
      if (opener?.isConnected) opener.focus({ preventScroll: true });
    },
  };
}
