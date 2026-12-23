import { afterburn } from './afterburn-shader';
import { course } from './flight/course';
import { exposure, projectExposure } from './flight/exposure';
import { reduced, onMotion } from './motion';
import { outline, bankAt, depthAt, pitch, launch, clamp, smooth } from './flight/swift';

const { sin } = Math;

export function fly(stage) {
  const canvas = stage.querySelector('.plume'),
    fallback = stage.querySelector('.fallback');
  const hero = stage.parentElement,
    field = stage.querySelector('.frame'),
    tip = stage.querySelector('.tip');
  const ink = tip.querySelector('path'),
    origin = stage.querySelector('.origin');
  const examples = document.querySelector('#examples');
  const download = hero.querySelector('.download');
  const hand = new Float32Array(3),
    nose = new Float32Array(2),
    tips = new Float32Array(6);
  let renderer,
    disposed = false,
    calm = reduced(),
    visible = false;
  let aimX = 0,
    aimY = 0,
    tilt = 0,
    pressure = 0,
    frame = 0,
    last = 0,
    clock = 0,
    age = 0,
    surge = 0;
  let size = 1,
    zoom = 1,
    angle = 0,
    path,
    progress = 0,
    previous = -1,
    top = 0;
  let left = 0,
    fieldTop = 0;
  let distance = 0,
    prevScroll = 0,
    density,
    pixelRatio,
    lastFlight = -1,
    height = 0;
  function backup(event) {
    event?.preventDefault();
    cancelAnimationFrame(frame);
    frame = 0;
    renderer?.dispose?.();
    renderer = null;
    canvas.hidden = true;
    fallback.hidden = false;
    exposure().then((img) => {
      if (!disposed && !renderer) {
        renderer = projectExposure(fallback, img);
        measure();
      }
    });
  }
  function init() {
    canvas.hidden = false;
    renderer = null;
    try {
      renderer = afterburn(canvas);
    } catch (err) {
      console.warn('Using the fallback trail', err);
    }
    if (!renderer) backup();
    else fallback.hidden = true;
    measure();
  }
  function steer(event) {
    if (event.pointerType !== 'mouse' || calm || angle || progress > 0.02) return;
    aimX = (event.clientX - left) / size;
    aimY = (event.pageY - fieldTop) / size;
    if (hand[2] < 0.015) {
      hand[0] = aimX;
      hand[1] = aimY;
    }
    pressure = 1;
  }
  function center() {
    pressure = 0;
  }
  function watchDensity() {
    density = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
    density.addEventListener('change', watchDensity, { once: true });
    if (renderer) {
      resizeSurface();
      start();
    }
  }
  function resizeSurface() {
    pixelRatio = devicePixelRatio;
    renderer?.resize(angle !== 0);
    previous = -1;
  }
  function measure() {
    const base = hero.getBoundingClientRect();
    const bounds = field.getBoundingClientRect();
    left = bounds.left;
    fieldTop = scrollY + bounds.top;
    top = scrollY + base.top;
    height = base.height;
    angle = field.clientWidth > base.width * 1.2 ? Math.PI / 12 : 0;
    size = field.clientWidth / 1600;
    if (!size) return;
    zoom = Math.min(1, (angle ? 16 : Math.min(31, base.width * 0.024)) / (360 * size));
    const target =
      examples.querySelector('#play') || examples.querySelector('.switcher [aria-pressed="true"]');
    path = course(hero, examples, origin, target, angle, size);
    const anchor = Math.floor(examples.getBoundingClientRect().top - base.top - path.range) - 1;
    examples.style.setProperty('--landing', anchor + 'px');
    resizeSurface();
    scroll();
  }
  function scroll() {
    if (!path) return;
    distance = Math.max(0, scrollY - top);
    progress = calm ? 0 : clamp(distance / path.range);
    const arrived = progress === 1;
    if (arrived !== stage.hasAttribute('data-landed')) {
      stage.toggleAttribute('data-landed', arrived);
      if (arrived) examples.dispatchEvent(new Event('perry-landing'));
    }
    const active =
      scrollY + innerHeight > top && (calm ? distance < height : distance <= path.range + innerHeight);
    if (active !== visible) {
      visible = active;
      last = 0;
      previous = -1;
    }
    if (progress > 0) center();
    if (arrived) age = Math.max(age, 1);
    if (progress !== previous) start();
  }
  function start() {
    if (renderer && !frame && visible && !document.hidden) frame = requestAnimationFrame(paint);
  }
  function visibility() {
    last = 0;
    if (document.hidden) {
      cancelAnimationFrame(frame);
      frame = 0;
      center();
    } else start();
  }
  function paint(now) {
    frame = 0;
    if (!visible || disposed || document.hidden) return;
    if (pixelRatio !== devicePixelRatio) resizeSurface();
    if (previous < 0) {
      try {
        if (renderer.ready?.() === false) return start();
      } catch (error) {
        console.warn('Using the fallback trail', error);
        return backup();
      }
    }
    const dt = last ? Math.max(0, Math.min(0.05, (now - last) / 1000)) : 0;
    last = now;
    const p = progress;
    const delta = (distance - prevScroll) / path.range;
    prevScroll = distance;
    const impulse = dt ? Math.max(-1, Math.min(1, (delta / dt) * 0.42)) : 0;
    surge += (impulse - surge) * (1 - Math.exp(-dt * (Math.abs(impulse) > Math.abs(surge) ? 38 : 8)));
    if (!calm) {
      const opening = 1 - smooth(0.6, 1.28, age);
      const flightStep = dt * (1 - 0.12 * opening);
      clock += flightStep * (0.64 + 0.27 * Math.abs(surge) + 0.42 * opening);
      age += flightStep;
    }
    age = Math.max(age, 0.77 * smooth(0, 0.14, p));
    const elapsed = calm ? 2 : age;
    const u = launch(elapsed);
    const span = smooth(0, 0.6, u);
    const fold = smooth(0.53, 0.97, u);
    const sway = calm ? 0 : smooth(0.45, 0.84, elapsed) * (1 - smooth(0, 0.17, p));
    const recoil = sin(Math.PI * smooth(0.53, 0.91, elapsed));
    const t = calm ? 0 : clock;
    const follow = 1 - Math.exp(-dt * 28);
    hand[0] += (aimX - hand[0]) * follow;
    hand[1] += (aimY - hand[1]) * follow;
    hand[2] += (pressure - hand[2]) * (1 - Math.exp(-dt * 13));
    const leanTarget = (clamp(hand[1] / 550) * 2 - 1) * hand[2];
    tilt += (leanTarget - tilt) * (1 - Math.exp(-dt * 12));
    pressure *= Math.exp(-dt * 2.5);
    const x = 1512 - (1 - u) * (angle ? 869 : 1283);
    const y = 340 - 0.081 * x - 140.53 * fold;
    nose[0] = x;
    nose[1] = y;
    const depth = depthAt(p, zoom);
    const turn = path.heading(p);
    const phase = (t * 2300) % 9280;
    const kick = sway * (smooth(1130, 1450, phase) - smooth(1450, 2150, phase));
    const lean = (0.009 * sin(t * 1.95) + 0.052 * tilt) * sway - 0.017 * kick;
    const coil = sin(Math.PI * smooth(0, 0.157, p));
    const rotation = turn + lean - 0.063 * coil;
    const scale = depth * (1 + 0.037 * recoil);
    const bank = -0.938 * sin(Math.PI * bankAt(p)) ** 1.55 - 0.16 * sin(Math.PI * u);
    const ax =
      path.x(p) + sway * (4 * sin(t * 1.7) + 11 * hand[2] * (hand[0] / 800 - 1)) + recoil * 8 + kick * 7;
    const ay = path.y(p) + sway * (4 * sin(t * 2.24) + tilt * 19) - kick * 2;
    if (u !== lastFlight) {
      ink.setAttribute('d', outline(span, fold, tips));
      lastFlight = u;
    }
    if (previous !== p) {
      renderer.bend(p, size, zoom, path);
      download.style.setProperty('--reflection', path.reflection(p));
    }
    const surface = canvas.hidden ? fallback : canvas;
    surface.style.translate = `${ax * size}px ${ay * size}px`;
    renderer.paint(t, u, elapsed, p, nose, hand, surge * 0.53, tips);
    if (previous < 0) {
      stage.dataset.ready = '';
      tip.style.opacity = 1;
    }
    previous = p;
    tip.style.transform = `translate3d(${(x - 1512 + ax) * size}px,${(y - 77 + ay) * size}px,0) rotate(${rotation - pitch}rad) perspective(${size * 1100}px) scale3d(${scale},${scale},${scale}) rotateX(${bank}rad) rotate(${pitch}rad)`;
    if (!calm && p < 0.96) start();
  }
  function sync() {
    calm = reduced();
    age = 2;
    center();
    tilt = surge = hand[2] = 0;
    measure();
  }
  watchDensity();
  const sizing = new ResizeObserver(measure);
  sizing.observe(hero);
  sizing.observe(examples);
  sizing.observe(hero.querySelector('h1'));
  const variants = new MutationObserver(measure);
  variants.observe(examples, { childList: true });
  const off = onMotion(sync);
  stage.addEventListener('pointermove', steer);
  stage.addEventListener('pointerleave', center);
  canvas.addEventListener('webglcontextlost', backup);
  canvas.addEventListener('webglcontextrestored', init);
  window.addEventListener('resize', measure);
  window.addEventListener('scroll', scroll, { passive: true });
  document.addEventListener('visibilitychange', visibility);
  init();
  return () => {
    disposed = true;
    stage.removeEventListener('pointermove', steer);
    stage.removeEventListener('pointerleave', center);
    canvas.removeEventListener('webglcontextlost', backup);
    canvas.removeEventListener('webglcontextrestored', init);
    renderer?.dispose?.();
    download.style.removeProperty('--reflection');
    examples.style.removeProperty('--landing');
    off();
    sizing.disconnect();
    density.removeEventListener('change', watchDensity);
    variants.disconnect();
    window.removeEventListener('resize', measure);
    cancelAnimationFrame(frame);
    window.removeEventListener('scroll', scroll);
    document.removeEventListener('visibilitychange', visibility);
  };
}
