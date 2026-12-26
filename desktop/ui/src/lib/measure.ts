export function measure(node: HTMLElement, report: (height: number) => void) {
  let last = -1;
  const observer = new ResizeObserver(() => {
    const height = Math.ceil(node.getBoundingClientRect().height);
    if (height !== last) {
      last = height;
      report(height);
    }
  });
  observer.observe(node);
  return { destroy: () => observer.disconnect() };
}

// Only intrinsic rows contribute. The scroll viewport itself stretches to the target.
export function measureWorkspace(node: HTMLElement, report: (height: number) => void) {
  let last = -1;
  function read() {
    const center = node.querySelector<HTMLElement>(".resting > .center");
    const column = node.querySelector<HTMLElement>(".page-body [role=tabpanel] .column");
    if (!center && !column) return;
    const rows = node.querySelectorAll<HTMLElement>(selector);
    let height = parseFloat(getComputedStyle(node).paddingBottom);
    for (const row of rows) {
      const style = getComputedStyle(row);
      height += row.getBoundingClientRect().height + parseFloat(style.marginTop) + parseFloat(style.marginBottom);
    }
    if (center) {
      const style = getComputedStyle(center);
      height += parseFloat(style.paddingTop) + parseFloat(style.paddingBottom)
        + Math.max(0, center.childElementCount - 1) * parseFloat(style.rowGap);
    }
    height = Math.ceil(height);
    if (Number.isFinite(height) && height !== last) {
      last = height;
      report(height);
    }
  }
  const selector = ".storage-error, .resting > .controls, .resting > .center > *, .unsaved, .page-head, .page-head + .rule, .page-body [role=tablist], .page-body [role=tabpanel] .column, .back-to-task";
  const resize = new ResizeObserver(read);
  function observe() {
    resize.disconnect();
    node.querySelectorAll(selector).forEach(row => resize.observe(row));
    read();
  }
  const changes = new MutationObserver(observe);
  changes.observe(node, { childList: true, subtree: true });
  observe();
  return () => { changes.disconnect(); resize.disconnect(); };
}
