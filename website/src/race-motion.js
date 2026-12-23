const trails = new Map();
const mix = (a, b, p) => a + (b - a) * p;
function smooth(a, b, x) {
  const t = Math.max(0, Math.min(1, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
}

function drawExposure(ctx, ink) {
  let seed = 629;
  const random = () => (seed = Math.imul(seed, 16807) >>> 0) / 4294967296;
  const ramp = ctx.createLinearGradient(0, 0, 1000, 0);
  ramp.addColorStop(0, ink + '00');
  ramp.addColorStop(0.56, ink + '65');
  ramp.addColorStop(0.9, ink);
  ramp.addColorStop(0.965, ink + 'e0');
  ramp.addColorStop(0.989, ink + '00');
  ctx.clearRect(0, 0, 1000, 128);
  ctx.globalCompositeOperation = 'lighter';
  ctx.strokeStyle = ramp;
  for (let i = 0; i < 1100; i++) {
    const y = (random() + random() - 1) * 58;
    const x = random() ** 1.5 * 845;
    ctx.beginPath();
    ctx.moveTo(x, 64 + y);
    ctx.bezierCurveTo(x + 124, 64 + y, 870, 64 + y * 0.88 + random() * 9 - 4.5, 988, 64 + y * 0.03);
    ctx.lineWidth = random() * 1.15;
    ctx.globalAlpha = 0.014 + random() * 0.043;
    ctx.stroke();
  }
  ctx.fillStyle = ramp;
  for (let i = 0; i < 14000; i++) {
    const x = random() * 987;
    const spread = (62 - 0.032 * x) * (1 - Math.exp((x - 987) / 87));
    ctx.globalAlpha = random() * 0.36;
    ctx.fillRect(x, 63.5 + (random() + random() - 1) * spread, random() * 2 + 1, 1);
  }
}

function plate(ink) {
  if (!trails.has(ink)) {
    const canvas = document.createElement('canvas');
    canvas.width = 1000;
    canvas.height = 128;
    drawExposure(canvas.getContext('2d'), ink);
    trails.set(ink, canvas);
  }
  return trails.get(ink);
}

function paint(ctx, ink, t = 0, bend = 0) {
  const streak = plate(ink);
  ctx.clearRect(0, 0, 1000, 128);
  if (Math.abs(bend) < 0.01) {
    ctx.drawImage(streak, 0, 0);
    return;
  }
  ctx.globalCompositeOperation = 'lighter';
  for (let x = 0; x < 1000; x += 4) {
    const u = x / 1000;
    const y = bend * Math.cos(u * Math.PI * 0.5);
    const inset = Math.abs(y) * 0.83;
    const front = u + 1.5 * t - 1.22;
    ctx.globalAlpha = 1;
    ctx.drawImage(streak, x, 0, 4, 128, x, y + inset, 4, 128 - 2 * inset);
    if (Math.abs(front) < 0.23) {
      ctx.globalAlpha = smooth(0.23, 0, Math.abs(front));
      ctx.drawImage(streak, x, 0, 4, 128, x, y + inset, 4, 128 - 2 * inset);
    }
  }
  ctx.globalAlpha = 1;
  ctx.globalCompositeOperation = 'source-over';
}

export function raceMotion(track, boards, progress, select, still) {
  const board = track.querySelector('.standings');
  const buttons = [...track.querySelectorAll('.events button')];
  const line = track.querySelector('.events i');
  const chart = track.querySelector('.elapsed-chart');
  const lanes = [...chart.querySelectorAll('.elapsed')].map((el) => ({
    el,
    row: el.closest('li'),
    ctx: el.querySelector('canvas').getContext('2d'),
  }));
  const end = boards.length - 1;
  let stops, top, step;
  let ready = false,
    moving = false;
  let active = -1,
    position = 0,
    target = 0,
    last = 0,
    input = 0,
    frame = 0;

  function underline(start, t) {
    const a = stops[start],
      b = stops[start + 1] ?? a;
    const left = mix(a.left, b.left, smooth(0.14, 1, t));
    const right = mix(a.right, b.right, smooth(0, 0.86, t));
    line.style.transform = 'translateX(' + left + 'px) scaleX(' + (right - left) + ')';
  }

  function show(index) {
    if (still) active = index;
    if (!ready || moving) return;
    lanes.forEach(({ ctx }, i) => {
      const run = boards[index].runs[i];
      if (run?.time != null) paint(ctx, run.ink);
    });
  }

  function render() {
    const t = position;
    const [a, b] = boards;
    const open = smooth(0.06, 0.94, 1 - t);
    underline(0, t);
    const roll = smooth(0.09, 0.65, t);
    board.style.setProperty('--roll', roll);
    board.style.setProperty('--fold', smooth(0.26, 0.74, t));
    chart.style.setProperty('--ticks', roll);
    chart.style.setProperty('--unfold', smooth(0.29, 0.92, open));
    chart.style.setProperty('--spacing', mix(a.grid, b.grid, smooth(0.15, 0.85, t)) * 100 + '%');
    chart.style.setProperty('--open', open);
    const swap = a.runs[0].ink === b.runs[1].ink && a.runs[1].ink === b.runs[0].ink;
    lanes.forEach(({ row, el, ctx }, i) => {
      const extra = i === 2;
      const crossing = !extra && swap;
      // At the crossing the two canvases trade paths so each ends in its own row.
      const from = crossing && t >= 0.5 ? 1 - i : i;
      const to = crossing ? 1 - from : i;
      const start = a.runs[from];
      const finish = extra ? start : b.runs[to];
      const k = smooth(from * 0.09, 0.81 + from * 0.09, t);
      const turn = Math.sin(Math.PI * (crossing ? t : k));
      let span;
      if (extra) {
        span = (start.time / a.horizon) * smooth(0.03, 0.94, open);
      } else {
        const width = mix(start.time / a.horizon, finish.time / b.horizon, k);
        span = crossing ? mix(width, from === 0 ? 0.39 : 0.76, turn ** 2) : width - 0.16 * turn ** 2;
      }
      row.style.setProperty('--roll', smooth(0.11 + i * 0.12, 0.75 + i * 0.12, t));
      const bend = i === 0 ? turn : -turn;
      const lift = crossing ? mix(from, to, smooth(0.12, 0.88, t)) - i : 0.088 * bend;
      const bank = crossing ? turn * (to - from) : 0.45 * bend;
      el.style.setProperty('--lane-y', lift * 100 + '%');
      el.style.setProperty('--glow', start.ink);
      el.style.setProperty('--span', span * 100 + '%');
      el.style.setProperty('--bank', bank * 11 + 'deg');
      if (ready) paint(ctx, start.ink, k, -bank * 49);
    });
  }

  function settle() {
    target = position = active;
    moving = false;
    board.removeAttribute('data-moving');
    underline(active, 0);
    show(active);
  }

  function tick(now) {
    const dt = last ? Math.min(36, now - last) : 16;
    last = now;
    // A paused wheel should always leave a complete, readable result.
    if (now - input >= 108) target = active;
    const delta = target - position;
    const limit = (dt / 200) * Math.max(1, 2 * Math.abs(delta));
    position += Math.sign(delta) * Math.min(limit, Math.abs(delta) * (1 - Math.exp(-dt / 47)));
    if (target === active && Math.abs(position - active) < 0.005) {
      frame = last = 0;
      settle();
      return;
    }
    render();
    frame = requestAnimationFrame(tick);
  }

  function scroll() {
    if (!step) return;
    const next = Math.max(0, Math.min(end, (top - track.getBoundingClientRect().top) / step));
    const travel = next - progress.current;
    if (!travel && active >= 0) return;
    progress.current = next;
    const index = Math.round(next);
    const desired = smooth(0.09, 0.91, next);
    if (active !== index) {
      const first = active < 0;
      active = index;
      select(index);
      if (first) return settle();
      target = desired;
    } else {
      // After settling, a tiny nudge can only move the reels in the direction of travel.
      const limit = target + 2 * travel;
      target =
        travel > 0 ? Math.max(target, Math.min(desired, limit)) : Math.min(target, Math.max(desired, limit));
    }
    if (target === position && !moving) return;
    input = performance.now();
    if (!moving) {
      moving = true;
      render();
      board.setAttribute('data-moving', '');
    }
    if (!frame) frame = requestAnimationFrame(tick);
  }

  function measure() {
    top = Math.min(0, innerHeight - board.offsetHeight);
    step = (track.offsetHeight - board.offsetHeight) / end;
    stops = buttons.map((button) => ({
      left: button.offsetLeft,
      right: button.offsetLeft + button.offsetWidth,
    }));
    board.style.top = top + 'px';
    if (!moving && active >= 0) underline(active, 0);
    scroll();
  }

  function go(i) {
    const offset = track.getBoundingClientRect().top - top;
    const pinned = offset <= 1 && offset >= -step * end - 1;
    window.scrollBy({ top: offset + i * step, behavior: pinned ? 'instant' : 'smooth' });
    if (pinned) scroll();
  }

  const preload = new IntersectionObserver(
    (entries) => {
      if (!entries.at(-1).isIntersecting) return;
      preload.disconnect();
      ready = true;
      if (moving) render();
      else show(active);
    },
    { rootMargin: '320px' },
  );
  preload.observe(chart);
  const sizing = new ResizeObserver(measure);
  if (!still) {
    sizing.observe(track);
    for (const button of buttons) sizing.observe(button);
    window.addEventListener('resize', measure);
    window.addEventListener('scroll', scroll, { passive: true });
    measure();
  }
  return {
    show,
    go,
    dispose() {
      cancelAnimationFrame(frame);
      board.removeAttribute('data-moving');
      preload.disconnect();
      sizing.disconnect();
      window.removeEventListener('resize', measure);
      window.removeEventListener('scroll', scroll);
    },
  };
}
