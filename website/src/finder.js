import { gsap } from 'gsap';
import { clamp, mix, smooth } from './flight/trajectory';

export function attachFinder(root) {
  const $ = (s) => root.querySelector(s);
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const canvas = $('.signal'),
    ctx = canvas.getContext('2d');
  const files = $('.files'),
    buttons = [...root.querySelectorAll('.views button')];
  const bars = [...root.querySelectorAll('.wave rect')];
  const play = $('.play'),
    rate = $('.rate'),
    range = $('input');
  const commands = ['Show as icons', 'Show it as a list', 'Use column view'];
  const views = ['icons', 'list', 'columns'];
  const pointer = new Path2D('M0 0L-20 59L-29 36L-50 55L-57 48L-38 29L-59 20Z');
  const events = new AbortController();
  const bind = (el, event, fn) => el.addEventListener(event, fn, { signal: events.signal });
  let playing = false,
    active = 1,
    desired = 1,
    previous = 0,
    fraction = reduced.matches ? 1 : 0,
    speed = 1;
  let w,
    h,
    toX,
    toY,
    fromX,
    fromY,
    entered = false,
    touched = false;
  function measure() {
    const rect = canvas.getBoundingClientRect(),
      source = $('.wave').getBoundingClientRect();
    const target = buttons[desired].getBoundingClientRect();
    fromX = source.left - rect.left + source.width * 0.88;
    fromY = source.top - rect.top + source.height * 0.5;
    toX = target.left - rect.left + target.width * 0.57;
    toY = target.top - rect.top + target.height * 0.75;
    w = rect.width;
    h = rect.height;
    const ratio = Math.min(2, devicePixelRatio);
    canvas.width = Math.round(w * ratio);
    canvas.height = Math.round(h * ratio);
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    paint();
  }
  function switchView(next) {
    if (next === active) return;
    const items = [...files.querySelectorAll('canvas,span')];
    const positions = items.map((node) => node.getBoundingClientRect());
    active = next;
    files.className = 'files ' + views[active];
    buttons.forEach((button, i) => button.setAttribute('aria-pressed', active === i));
    $('.views').style.setProperty('--index', active);
    if (reduced.matches || !playing) return;
    const end = items.map((node) => node.getBoundingClientRect());
    items.forEach((node, i) => {
      const start = positions[i],
        finish = end[i];
      node.animate(
        [
          {
            transform: `translate(${start.left - finish.left}px,${start.top - finish.top}px) scale(${start.width / finish.width})`,
          },
          { transform: 'none' },
        ],
        {
          duration: 240,
          delay: Math.floor(i / 2) * 32,
          easing: 'cubic-bezier(.2,.9,.23,1)',
          fill: 'backwards',
        },
      );
    });
  }
  function paint() {
    const f = fraction;
    range.value = String(Math.round(f * 1000));
    range.setAttribute('aria-valuetext', Math.round(100 * f) + '%');
    const phase = smooth(0.236, 0.503, f);
    const press = smooth(0.465, 0.51, f) * (1 - smooth(0.51, 0.56, f));
    switchView(f < 0.51 ? previous : desired);
    for (let i = 0; i < bars.length; i++) {
      const loc = i / bars.length;
      bars[i].style.opacity = loc <= f * 3.3 ? '1' : '.24';
      const impulse = Math.exp(-(((loc - f * 3.3) * 7) ** 2));
      bars[i].style.transform = 'scaleY(' + (1 + impulse * 0.68) + ')';
    }
    ctx.clearRect(0, 0, w, h);
    if (phase === 0) return;
    const mobile = innerWidth <= 740;
    const x = mix(fromX, toX, phase),
      y = mix(fromY, toY, phase);
    const gradient = ctx.createLinearGradient(fromX, fromY, x, y);
    gradient.addColorStop(0, '#0054ff00');
    gradient.addColorStop(0.38, '#0054ffce');
    gradient.addColorStop(1, '#0044ff');
    ctx.save();
    ctx.strokeStyle = gradient;
    ctx.lineWidth = Math.max(0.6, w / 1010);
    ctx.lineCap = 'round';
    const px = mobile ? 0.52 : w / 1440;
    for (let i = 0; i < 105; i++) {
      const seed = ((i * 2321) % 79) / 79;
      const wind = Math.sin(i * 922.49 + 0.46 * Math.sin(f * 8 + i)) * (0.72 + seed * 0.42);
      ctx.globalAlpha = (0.1 + 0.37 * seed) * (mobile ? 0.62 : 1);
      ctx.setLineDash([w * (0.026 + 0.147 * seed), w * (0.046 + 0.08 * seed)]);
      ctx.lineDashOffset = -w * (seed + f * (1.7 + seed));
      ctx.beginPath();
      if (mobile) {
        ctx.moveTo(fromX + wind * w * 0.07, fromY);
        ctx.bezierCurveTo(fromX + wind * 18, fromY + 74 * phase, x - 44 + wind * 5, y + 13, x - 9, y + 9);
      } else {
        ctx.moveTo(fromX - w * 0.127, fromY + wind * h * 0.143);
        ctx.bezierCurveTo(
          fromX + w * 0.391 * phase,
          fromY + wind * h * 0.143,
          x - w * 0.42 * phase,
          y + px * 20 + wind * h * 0.039,
          x - 12 * px,
          y + 16 * px,
        );
      }
      ctx.stroke();
    }
    ctx.restore();
    ctx.save();
    ctx.globalAlpha = 1;
    ctx.translate(x, y);
    const scale = px * (1 - 0.2 * press) * (0.76 + 0.24 * phase);
    ctx.scale(scale, scale);
    ctx.fillStyle = '#004afa';
    ctx.strokeStyle = 'white';
    ctx.lineWidth = 2;
    ctx.shadowColor = '#00287866';
    ctx.shadowBlur = 9;
    ctx.fill(pointer);
    ctx.stroke(pointer);
    ctx.restore();
  }
  function toggle(run) {
    playing = run;
    play.classList.toggle('running', run);
    play.title = run ? 'Pause Finder demo' : 'Play Finder demo';
    play.setAttribute('aria-label', play.title);
    if (run) gsap.ticker.add(tick);
    else gsap.ticker.remove(tick);
  }
  function tick(_, delta) {
    fraction = clamp(fraction + (delta * speed) / 2990);
    paint();
    if (fraction === 1) toggle(false);
  }
  function select(i, animate) {
    touched = true;
    previous = active;
    desired = (i + 3) % 3;
    fraction = animate && !reduced.matches ? 0 : 1;
    $('.saying p').textContent = '“' + commands[desired] + '”';
    measure();
    toggle(fraction === 0);
  }
  bind(play, 'click', () => {
    if (playing) {
      toggle(false);
      return;
    }
    if (fraction === 1) {
      previous = (desired + 2) % 3;
      fraction = 0;
    }
    touched = true;
    toggle(true);
  });
  bind(range, 'pointerdown', () => {
    touched = true;
    toggle(false);
  });
  bind(range, 'input', () => {
    touched = true;
    toggle(false);
    fraction = range.valueAsNumber / 1000;
    paint();
  });
  bind(rate, 'click', () => {
    speed = speed === 1 ? 0.5 : 1;
    rate.firstChild.textContent = speed + '×';
    rate.title = 'Toggle demo speed';
  });
  bind($('.next'), 'click', () => select(desired + 1, true));
  bind($('.prev'), 'click', () => select(desired - 1, true));
  buttons.forEach((el, i) => bind(el, 'click', () => select(i, false)));
  const observer = new IntersectionObserver(
    ([entry]) => {
      if (!entry.isIntersecting) {
        toggle(false);
        return;
      }
      if (entered || touched || reduced.matches) return;
      entered = true;
      fraction = 0;
      toggle(true);
    },
    { threshold: 0.49 },
  );
  observer.observe(canvas);
  const size = new ResizeObserver(measure);
  size.observe(canvas);
  bind(document, 'visibilitychange', () => {
    if (document.hidden) toggle(false);
  });
  bind(reduced, 'change', () => {
    toggle(false);
    fraction = 1;
    paint();
  });
  measure();
  return () => {
    events.abort();
    observer.disconnect();
    size.disconnect();
    gsap.ticker.remove(tick);
  };
}
