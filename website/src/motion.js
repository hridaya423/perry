let preference;
export function reduced() {
  return preference ?? matchMedia('(prefers-reduced-motion: reduce)').matches;
}
export function setMotion(paused) {
  preference = paused;
  window.dispatchEvent(new Event('perry-motion'));
}
export function onMotion(update) {
  const query = matchMedia('(prefers-reduced-motion: reduce)');
  function change() {
    preference = undefined;
    update();
  }
  query.addEventListener('change', change);
  window.addEventListener('perry-motion', update);
  return () => {
    query.removeEventListener('change', change);
    window.removeEventListener('perry-motion', update);
  };
}
