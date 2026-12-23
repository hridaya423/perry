import { bankAt, clamp, depthAt, pitch, smooth } from './swift';

const steps = 512;

function cubic(a, b, c, d, t) {
  const q = 1 - t;
  return q * q * q * a + 3 * q * t * (q * b + t * c) + t * t * t * d;
}

// Sample at equal distances, so the short corner above the sentence doesn't
// take as long as the dive. Coordinates are relative to the beak at rest.
export function course(hero, examples, origin, target, angle, scale) {
  const box = hero.getBoundingClientRect();
  const { left, top } = origin.getBoundingClientRect();
  const rect = target.getBoundingClientRect();
  const column = examples.querySelector('.demo-top').getBoundingClientRect();
  const copy = examples.querySelector('.sentence,.point');
  const button = hero.querySelector('.download').getBoundingClientRect();
  const w = box.width;
  const x = rect.left + rect.width / 2;
  const y = rect.top + rect.height / 2;
  const blurb = hero.querySelector('.hero-bottom p').getBoundingClientRect();
  const headline = hero.querySelector('h1').getBoundingClientRect();
  const clearance = 1 - smooth(-0.012, 0.075, (top - headline.bottom) / w);
  const tabs = examples.querySelector('.switcher').getBoundingClientRect();
  const stacked = tabs.top >= examples.querySelector('h2').getBoundingClientRect().bottom;
  const fullTabs = stacked && tabs.width > w * 0.75;
  const through = fullTabs ? box.right - 0.167 * w : (blurb.right + button.left) * 0.5;
  const cross = button.top + button.height * 0.5;
  const gap = (copy?.getBoundingClientRect().top ?? column.bottom + 46) - column.bottom;
  const over = column.bottom + gap * (stacked ? 0.43 : 0.54);
  const rail = (column.left + box.left) * 0.5;
  const arc = Math.min(0.062 * w, gap * 1.2);
  const lead = rail + arc * 1.45;
  const legs = [
    [left, top],
    [
      left + w * 0.055,
      top - w * 0.054,
      through + (fullTabs ? 0.041 : 0.177) * w,
      cross - (cross - top) * 0.42,
      through,
      cross,
    ],
  ];
  if (target.id !== 'play') {
    legs.push([through - (angle ? 0.026 : 0.09) * w, cross + (over - cross) * 0.47, x, y - 0.062 * w, x, y]);
  } else {
    if (fullTabs) {
      const [, second, third] = Array.from(examples.querySelectorAll('.switcher button'), (b) =>
        b.getBoundingClientRect(),
      );
      const opening = second.right + (third.left - second.right) * 0.25;
      const mid = tabs.top + tabs.height / 2;
      legs.push(
        [through, cross + (mid - cross) * 0.7, opening, mid - 42, opening, mid],
        [opening, over, lead + w * 0.38, over, lead, over],
      );
    } else {
      const tight = !stacked && tabs.left - through < -w * 0.04;
      legs.push([
        through - (stacked ? 0.018 : tight ? 0.164 : 0.104) * w,
        tight ? cross + (over - cross) * 0.67 : over,
        lead + w * (stacked ? 0.416 : tight ? 0.31 : 0.36),
        over,
        lead,
        over,
      ]);
    }
    legs.push(
      [rail + arc * 0.56, over, rail, over + arc * 0.21, rail, over + arc],
      [rail, over + arc * 2, rail, y - (x - rail) * 2.1, rail, y - (x - rail) * 1.38],
      [rail, y - (x - rail) * 0.66, rail + 0.54 * (x - rail), y - (x - rail) * 0.22, x, y],
    );
  }
  const samples = [[0, 0, 0]];
  let length = 0,
    crossing = 0;
  for (let i = 1; i < legs.length; i++) {
    const [x0, y0] = legs[i - 1].slice(-2);
    const [x1, y1, x2, y2, x3, y3] = legs[i];
    for (let j = 1; j <= 96; j++) {
      const dx = cubic(x0, x1, x2, x3, j / 96) - left;
      const dy = cubic(y0, y1, y2, y3, j / 96) - top;
      const [px, py] = samples.at(-1);
      length += Math.hypot(dx - px, dy - py);
      samples.push([dx, dy, length]);
    }
    if (i === 1) crossing = length;
  }
  const xs = new Float32Array(steps + 1),
    ys = new Float32Array(steps + 1),
    headings = new Float32Array(steps + 1);
  const c = Math.cos(angle) / scale,
    s = Math.sin(angle) / scale;
  for (let i = 0, j = 1; i <= steps; i++) {
    const d = (length * i) / steps;
    while (j < samples.length - 1 && samples[j][2] < d) j++;
    const [ax, ay, start] = samples[j - 1],
      [bx, by, end] = samples[j];
    const t = (d - start) / (end - start || 1);
    xs[i] = ax + t * (bx - ax);
    ys[i] = ay + t * (by - ay);
  }
  for (let i = 0; i <= steps; i++) {
    const a = Math.max(0, i - 9),
      b = Math.min(steps, i + 9);
    const theta = Math.atan2(ys[b] - ys[a], xs[b] - xs[a]);
    headings[i] = bankAt(i / steps) * (pitch + angle + (theta < -1.5 ? theta + 2 * Math.PI : theta));
  }
  for (let i = 0; i <= steps; i++) {
    const p = i / steps;
    const pull = smooth(0.088, 0.312, p);
    const lift = smooth(0.008, 0.214, p);
    const roll = Math.sin(Math.PI * smooth(0, 0.239, p));
    const across = xs[i] * (angle ? 0.4 + 0.6 * pull : pull) + w * roll * (angle ? 0.01 : 0.021);
    const rise =
      ys[i] * lift - w * 0.012 * roll + clearance * w * 0.115 * Math.sin(Math.PI * smooth(0.044, 0.303, p));
    xs[i] = across * c - rise * s;
    ys[i] = across * s + rise * c;
  }
  function at(values, p) {
    const u = clamp(p) * steps;
    const i = Math.min(steps - 1, Math.floor(u));
    return values[i] + (values[i + 1] - values[i]) * (u - i);
  }
  const range = Math.max(box.height * 0.8, y - box.top - innerHeight * 0.8);
  return {
    length: length / scale,
    range,
    reflection(p) {
      const y = p * length - crossing + button.height * 0.5 - w * 0.055;
      if (!fullTabs || y < -48 || y > button.height + 48) return '';
      return `${through - button.left}px ${y}px`;
    },
    // Keep 64px above the viewport for composited scrolling between frames.
    horizon: angle ? null : (p) => 77 + (p * range - (top - box.top) - 64) / scale - at(ys, p),
    x: (p) => at(xs, p),
    y: (p) => at(ys, p),
    heading: (p) => at(headings, p),
  };
}

export function project(canvas, strip, p, size, zoom, path, overscan = 0) {
  const span = 1512 + overscan;
  const rise = span * 0.081;
  const steps = strip.length / 10 - 1;
  const turn = smooth(0.034, 0.22, p);
  const depth = depthAt(p, zoom);
  const offset = 140.5 * (1 - turn) * depth;
  let x = 1512 - Math.sin(path.heading(p)) * offset;
  let y = 77 + Math.cos(path.heading(p)) * offset;
  let left = 1512,
    top = 77,
    right = 1512,
    bottom = 77;
  let when = p;
  const direction = (s) => path.heading(s) - smooth(0.034, 0.22, s) * (pitch - 0.081);
  // Each slice was shed earlier in the turn, when the bird was closer to the camera.
  for (let i = 0; i <= steps; i++) {
    const age = i / steps;

    const localDepth = depthAt(when, zoom);
    const a = direction(when);
    const c = Math.cos(a),
      s = Math.sin(a);
    const length = (0.1 + 0.9 * localDepth) / steps;
    const delay = 0.065 + 0.935 * smooth(0.075, 0.47, age);
    const curvature = ((direction(when + 0.026) - direction(when - 0.026)) * delay) / (0.052 * path.length);
    when = Math.max(0, when - ((span * length) / path.length) * delay);
    if (i) {
      x -= (span * c + rise * s) * length;
      y += (rise * c - span * s) * length;
    }
    const width = localDepth * (1 - turn * 0.913 * (1 - smooth(0.09, 0.428, age)));
    for (let side = 0; side < 2; side++) {
      const v = 550 * side;
      const offset = (v - 217.5 - rise * age) * width;
      const bend = Math.max(0, curvature * offset);
      const across = offset / Math.sqrt(1 + bend * bend);
      const px = x - s * across,
        py = y + c * across;
      const j = i * 10 + side * 5;
      strip[j] = px;
      strip[j + 1] = py;
      strip[j + 2] = 1512 - span * age;
      strip[j + 3] = v;
      strip[j + 4] = width;
      left = Math.min(left, px);
      top = Math.min(top, py);
      right = Math.max(right, px);
      bottom = Math.max(bottom, py);
    }
  }
  if (path.horizon) top = Math.max(top, path.horizon(p));
  for (let j = 0; j < strip.length; j += 5) {
    strip[j] = (2 * (strip[j] - left)) / (right - left) - 1;
    strip[j + 1] = 1 - (2 * (strip[j + 1] - top)) / (bottom - top);
  }
  canvas.style.transform = `translate(${left * size}px,${top * size}px) scale(${(right - left) / 1600},${(bottom - top) / 550})`;
}
