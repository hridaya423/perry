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
