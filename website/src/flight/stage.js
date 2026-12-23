import { gsap } from 'gsap';
import { createRenderer } from './renderer';
import { clamp, smooth } from './trajectory';
import { renderStill } from './still';

function expose(canvas, print, crop = 0, maxWidth = 1440) {
  if (!print) return;
  const height = canvas.height;
  const w = Math.min(maxWidth, canvas.width);
  const h = Math.round((w * height * (1 - crop)) / canvas.width);
  if (print.width !== w || print.height !== h) {
    print.width = w;
    print.height = h;
  }
  const context = print.getContext('2d', { alpha: false });
  context.drawImage(canvas, 0, height * crop, canvas.width, height * (1 - crop), 0, 0, w, h);
}

export function mountFlight(root) {
  const $ = (selector) => root.querySelector(selector);
  const scene = $('.scene'),
    canvas = $('.atmosphere'),
    guide = $('.guide'),
    hero = $('.hero');
  const title = $('.intro'),
    header = $('header'),
    voice = $('.voice'),
    motion = $('.motion');
  const preview = $('.preview'),
    menu = $('.menu'),
    pointer = $('.pointer'),
    copy = $('.point-copy');
  const media = matchMedia('(prefers-reduced-motion: reduce)');
  const coarse = matchMedia('(pointer:coarse)');
  const events = new AbortController();
  const { signal } = events;
  const skies = Object.fromEntries(
    [...document.querySelectorAll('[data-sky]')].map((c) => [c.dataset.sky, c]),
  );
  const frame = {
    progress: 0,
    time: 0,
    launch: 0,
    lookX: 0,
    lookY: 0,
    impulse: [0, 0, 0],
    stir: 0,
    velocity: 0,
  };
  let renderer = null,
    ratio = 1,
    width = 1,
    height = 1,
    span = 1,
    position = 0,
    speed = 0,
    quality = 1;
  let visible = true,
    duskVisible = false,
    wingVisible = false,
    prepared = false,
    paused = false,
    active = false;
  let slow = 0,
    stable = 0,
    lastSky = -1,
    lastDusk = -1,
    lastWing = -1,
    needDraw = true,
    lastPaint = -1;
  let aimX = 0,
    aimY = 0,
    pressAt = -Infinity,
    commitAt = -Infinity,
    landing = false;
  let start = 0,
    tour = null;

  function cancelTour() {
    tour?.kill();
    tour = null;
    landing = false;
  }
  function guideHash() {
    if (location.hash !== '#guide') history.pushState(null, '', '#guide');
  }
  function jumpToGuide() {
    cancelTour();
    const target = $('#guide');
    window.scrollTo({ top: target.getBoundingClientRect().top + scrollY, behavior: 'instant' });
    if (!staticMode()) {
      position = 1;
      speed = 0;
      updateDOM(1);
      needDraw = true;
    }
  }
  function flyToGuide(event) {
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || event.defaultPrevented) return;
    if (guide.dataset.done === 'true') $('.modes button').click();
    event.preventDefault();
    if (staticMode() || paused || event.currentTarget.classList.contains('skip')) {
      jumpToGuide();
      guideHash();
      $('.modes button').focus({ preventScroll: true });
      return;
    }
    cancelTour();
    const from = scrollY;
    const top = root.getBoundingClientRect().top + from;
    const journey = { p: 0 };
    landing = true;
    tour = gsap.to(journey, {
      p: 1,
      duration: 2.58 * (1 - position),
      ease(t) {
        const a = 2 * Math.PI * t;
        return t - (0.31 * Math.sin(a) + 0.345 * Math.sin(2 * a)) / (2 * Math.PI);
      },
      onUpdate() {
        window.scrollTo({ top: from + (top + span - from) * journey.p, behavior: 'instant' });
      },
      onComplete() {
        tour = null;
        guideHash();
      },
    });
  }

  function bind(el, event, fn) {
    el.addEventListener(event, fn, { signal });
  }
  function staticMode() {
    return media.matches || !renderer;
  }
  function updateLoop() {
    const run = !document.hidden && (visible || duskVisible || wingVisible) && !staticMode();
    if (run === active) return;
    active = run;
    if (run) gsap.ticker.add(tick);
    else gsap.ticker.remove(tick);
  }
  function firstLight(source) {
    expose(source, skies.print, 0.51);
    if (staticMode()) expose(source, skies.canopy, 0.68, 1050);
    expose(source, skies.wing, 0.51);
    expose(source, skies.noon, 0.57, 240);
  }
  function daylight() {
    renderer.draw({
      ...frame,
      night: 0,
      progress: 0,
      resolution: Math.min(1, Math.sqrt((426000 * quality) / (frame.width * frame.height))),
      quality: 0.74,
      lookX: 0,
      lookY: 0,
      reuseSky: false,
      plain: true,
    });
    expose(canvas, skies.wing, 0.51, 1080);
    lastWing = frame.time;
    lastSky = -1;
  }
  function twilight() {
    renderer.draw({
      ...frame,
      night: 1,
      progress: 0,
      resolution: Math.min(1, Math.sqrt((787000 * quality) / (frame.width * frame.height))),
      quality: 0.82,
      lookX: 0,
      lookY: 0,
      reuseSky: false,
      capture: null,
    });
    expose(canvas, skies.dusk, 0.32, 1680);
    if (!prepared) {
      expose(canvas, skies.dawn, 0.53, 264);
      expose(canvas, skies.evening, 0.46, 252);
    }
    lastDusk = frame.time;
    lastSky = -1;
  }

  function measure() {
    width = scene.clientWidth;
    height = staticMode() ? hero.clientHeight : scene.clientHeight;
    if (!width || !height) return;
    ratio = Math.min(devicePixelRatio, 2.5, Math.sqrt(2650000 / (width * height)));
    frame.width = Math.round(width * ratio);
    frame.height = Math.round(height * ratio);
    span = Math.max(1, root.clientHeight - height);
    const win = preview.getBoundingClientRect();
    const box = menu.getBoundingClientRect();

    const stage = scene.getBoundingClientRect();
    const shift = win.top - stage.top - preview.offsetTop;
    const bounds = (rect) => [
      (rect.left - stage.left) * ratio,
      (rect.top - stage.top - shift) * ratio,
      (rect.right - stage.left) * ratio,
      (rect.bottom - stage.top - shift) * ratio,
    ];
    frame.menu = bounds(box);
    frame.preview = bounds(win);
    frame.landingSize = (pointer.firstElementChild.getBoundingClientRect().width * ratio) / 600;
    frame.target = [
      (box.left + box.width * 0.888 - stage.left) / width,
      (box.bottom - box.height * 0.135 - stage.top - shift) / height,
    ];
    lastSky = -1;
    needDraw = true;
    if (staticMode()) {
      if (renderer) {
        twilight();
        renderer.draw({
          ...frame,
          progress: 0,
          time: 0,
          still: true,
          launch: 1,
          resolution: Math.min(1, 1550 / frame.width),
          plain: false,
          reuseSky: false,
          capture: firstLight,
        });
      } else renderStill(root, skies);
      prepared = true;
    }
  }

  function setup() {
    cancelTour();
    root.classList.toggle('live', !staticMode());
    root.classList.toggle('static', staticMode());
    root.classList.toggle('fallback', !renderer);
    for (const el of [hero, header, title, voice, guide, preview, copy, pointer, motion]) {
      el.style.removeProperty('transform');
      el.style.removeProperty('visibility');
      el.style.removeProperty('opacity');
    }
    motion.hidden = false;
    hero.inert = false;
    guide.inert = false;
    root.classList.add('ready');
    measure();
    position = staticMode() ? 0 : clamp(-root.getBoundingClientRect().top / span);
    speed = 0;
    if (!staticMode()) updateDOM(position);
    frame.progress = position;
    frame.launch = position > 0 || staticMode() ? 1 : 0;
    start = frame.time;
    updateLoop();
  }
  function initialize() {
    try {
      renderer = createRenderer(canvas);
    } catch (error) {
      console.error('Perry flight', error);
    }
    prepared = false;
    setup();
    if (location.hash === '#guide' && scrollY <= span + 16) jumpToGuide();
  }

  function updateDOM(p) {
    const exiting = smooth(0.012, 0.226, p),
      reveal = smooth(0.71, 0.895, p);
    const leaving = exiting === 1;
    hero.inert = leaving;
    hero.style.visibility = leaving ? 'hidden' : '';
    guide.inert = p < 0.939;
    motion.hidden = leaving;
    header.style.transform = 'translate3d(0,' + -133 * smooth(0.009, 0.17, p) + '%,0)';
    title.style.transform =
      'translate3d(0,' + -exiting * height * 0.545 + 'px,0) scale(' + (1 + 0.11 * exiting) + ')';
    voice.style.transform = 'translate3d(0,' + height * 0.156 * smooth(0.005, 0.159, p) + 'px,0)';
    guide.style.visibility = reveal ? 'visible' : 'hidden';
    copy.style.transform = 'translate3d(0,' + (1 - smooth(0.711, 0.902, p)) * height * 0.24 + 'px,0)';
    preview.style.transform = 'translate3d(0,' + (1 - smooth(0.727, 0.939, p)) * height * 0.44 + 'px,0)';
    guide.style.opacity = reveal;
    pointer.style.transform = 'translate3d(' + (1 - smooth(0.94, 1, p)) * 18 + 'px,0,0)';
    pointer.style.opacity = smooth(0.94, 1, p);
    if (landing && p > 0.9996) {
      landing = false;
      $('.modes button').focus({ preventScroll: true });
    }
  }

  function tune(delta) {
    if (frame.time < 1.24 || delta > 120) return;
    if (delta > 23) {
      slow++;
      stable = 0;
      if (slow >= 4) {
        quality = Math.max(0.29, quality * 0.78);
        slow = 0;
      }
    } else if (delta < 19) {
      slow = Math.max(0, slow - 1);
      if (++stable === 152) {
        quality = Math.min(1, quality * 1.09);
        stable = 0;
      }
    }
  }

  function tick(_, delta) {
    const dt = Math.min(1 / 24, delta / 1000);
    if (!paused) frame.time += dt;
    if (!visible) {
      if (!paused || needDraw) {
        if (duskVisible && (needDraw || frame.time - lastDusk > 0.065)) twilight();
        if (wingVisible && (needDraw || frame.time - lastWing > 0.083)) daylight();
        needDraw = false;
      }
      return;
    }
    const scroll = -root.getBoundingClientRect().top;
    const y = scroll >= span - 0.75 ? 1 : clamp(scroll / span);
    const prev = position;
    const rate = 28;
    const error = position - y;
    const c = speed + rate * error;
    const decay = Math.exp(-rate * dt);
    position = clamp(y + (error + c * dt) * decay);
    speed = (speed - rate * c * dt) * decay;
    if (Math.abs(position - y) < 0.00008 && Math.abs(speed) < 0.01) {
      position = y;
      speed = 0;
    }
    if (paused) {
      position = y;
      speed = 0;
    }
    const moving = position !== prev;
    const now = performance.now();
    if (!moving && !needDraw && lastSky >= 0) {
      if (paused) return;
      if (position === 1 && now - lastPaint < 47 && now - pressAt > 790 && now - commitAt > 670) return;
    }
    if (now - lastPaint < 120 && (moving || position < 1)) tune(delta);
    lastPaint = now;
    frame.velocity = clamp(Math.abs(speed) * 0.36);
    frame.progress = position;
    if (!paused || position > 0.02)
      frame.launch = Math.max(frame.launch, position > 0.02 ? 1 : clamp((frame.time - start) / 1.05));
    frame.complete = guide.dataset.done === 'true';
    const ease = 1 - Math.exp(-dt * 8.6);
    frame.lookX += (aimX - frame.lookX) * ease;
    frame.lookY += (aimY - frame.lookY) * ease;
    frame.stir += (aimY - frame.stir) * ease * 0.41;
    frame.impulse[2] *= Math.exp(-dt * 3.2);
    frame.press = Math.exp(-(((now - pressAt - 535) / 98) ** 2));
    if (moving || needDraw) updateDOM(position);
    if (!prepared) {
      twilight();
      renderer.draw({
        ...frame,
        progress: 0,
        resolution: Math.min(1, 1270 / frame.width),
        quality: 0.92,
        plain: true,
        capture: firstLight,
      });
      prepared = true;
    }
    const budget =
      (moving ? 358000 : position === 0 || position === 1 ? 942000 : 505000) *
      (coarse.matches ? 0.64 : 1) *
      quality;
    frame.resolution = Math.min(1, Math.sqrt(budget / (frame.width * frame.height)));
    frame.quality = moving ? 0.48 : position === 0 || position === 1 ? 0.87 : 0.66;
    frame.reuseSky = !moving && lastSky > 0 && frame.time - lastSky < 0.045 && !needDraw;
    if (!frame.reuseSky) lastSky = frame.time;
    renderer.draw(frame);
    needDraw = false;
  }

  const sizes = new ResizeObserver(measure);
  sizes.observe(scene);
  sizes.observe(menu);
  const view = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (e.target === root) visible = e.isIntersecting;
      else if (e.target === skies.dusk) duskVisible = e.isIntersecting;
      else wingVisible = e.isIntersecting;
    }
    needDraw = true;
    updateLoop();
  });
  view.observe(root);
  if (skies.dusk) view.observe(skies.dusk);
  if (skies.wing) view.observe(skies.wing);
  bind(root, 'pointermove', (event) => {
    if (paused || staticMode() || position > 0.1) return;
    aimX = event.clientX / width - 0.5;
    aimY = event.clientY / height - 0.5;
    frame.impulse[0] = event.clientX * ratio;
    frame.impulse[1] = event.clientY * ratio;
    frame.impulse[2] = clamp(Math.hypot(event.movementX, event.movementY) / 22 + frame.impulse[2] * 0.91);
  });
  bind(root, 'pointerleave', () => {
    aimX = aimY = 0;
  });
  bind(root, 'pointerdown', (e) => {
    if (!e.target.closest('a,button') && !paused && position === 0) {
      frame.impulse = [e.clientX * ratio, e.clientY * ratio, 1.5];
    }
  });
  bind(motion, 'click', () => {
    paused = !paused;
    if (paused && frame.launch < 0.12) frame.launch = 1;
    root.classList.toggle('paused', paused);
    motion.title = paused ? 'Play animation' : 'Pause animation';
    motion.setAttribute('aria-label', motion.title);
    needDraw = true;
  });
  bind($('.brand'), 'click', () => {
    if (position === 0 && !paused) {
      start = frame.time;
      frame.launch = 0;
    }
  });
  for (const link of document.querySelectorAll('a[href="#guide"]')) bind(link, 'click', flyToGuide);
  for (const event of ['wheel', 'touchstart', 'pointerdown', 'keydown', 'popstate']) {
    window.addEventListener(event, cancelTour, { passive: true, signal });
  }
  bind($('.modes button:last-child'), 'click', () => {
    pressAt = performance.now();
    needDraw = true;
  });
  const results = new MutationObserver(() => {
    commitAt = performance.now();
    needDraw = true;
  });
  results.observe(guide, { attributeFilter: ['data-done'] });
  bind(document, 'visibilitychange', () => {
    needDraw = true;
    updateLoop();
  });
  bind(media, 'change', () => {
    const atGuide =
      guide.getBoundingClientRect().top <= 1 && !guide.inert && guide.getBoundingClientRect().bottom > 0;
    setup();
    if (atGuide) jumpToGuide();
  });
  bind(canvas, 'webglcontextlost', (e) => {
    e.preventDefault();
    renderer = null;
    setup();
  });
  bind(canvas, 'webglcontextrestored', initialize);
  initialize();
  return () => {
    cancelTour();
    events.abort();
    sizes.disconnect();
    results.disconnect();
    view.disconnect();
    gsap.ticker.remove(tick);
    renderer?.dispose();
  };
}
