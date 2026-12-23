import { bird } from './identity';
import { reduced } from './motion';

const { PI, cos, sin, min, max, hypot, atan2, exp } = Math;

// Flies from the pressed button to a real element on the page and rings it.
export function pointAt(layer, from, target, below, land) {
  const canvas = layer.querySelector('canvas'),
    label = layer.querySelector('p');
  const pen = canvas.getContext('2d');
  const swift = new Path2D(bird);
  const calm = reduced();
  const start = from.getBoundingClientRect();
  const trail = [];
  let x = start.left + start.width / 2,
    y = start.top + start.height / 2,
    dx = 0,
    dy = -500,
    angle = -PI / 2,
    ring = 0,
    last = 0,
    frame = 0,
    landed = false;
  function resize() {
    const scale = min(2, devicePixelRatio);
    canvas.width = innerWidth * scale;
    canvas.height = innerHeight * scale;
    pen.setTransform(scale, 0, 0, scale, 0, 0);
  }
  resize();
  target.scrollIntoView({
    block: 'center',
    inline: 'nearest',
    behavior: calm ? 'instant' : 'smooth',
  });
  function step(now) {
    const dt = min(0.034, (now - (last || now - 16)) / 1000);
    last = now;
    const box = target.getBoundingClientRect();
    const rx = box.width / 2 + 16,
      ry = box.height / 2 + 12;
    const cx = box.left + box.width / 2,
      cy = box.top + box.height / 2;
    const gx = max(48, cx - rx * 0.76 - 8);
    let gy = cy + ry * 0.76 + 8;
    if (!landed) gy = max(90, min(innerHeight - 90, gy));
    if (calm) {
      x = gx;
      y = gy;
      landed = true;
      ring = 1;
    } else if (!landed) {
      dx = (dx + (gx - x) * 34 * dt) * exp(-7 * dt);
      dy = (dy + (gy - y) * 34 * dt) * exp(-7 * dt);
      x += dx * dt;
      y += dy * dt;
      if (hypot(dx, dy) > 60) angle = atan2(dy, dx);
      landed = hypot(gx - x, gy - y) < 26 && box.top > 0 && box.bottom < innerHeight;
      if (landed) land();
    } else {
      x += (gx - x) * (1 - exp(-20 * dt));
      y += (gy - y) * (1 - exp(-20 * dt));
      let rest = -PI / 4 - angle;
      rest = atan2(sin(rest), cos(rest));
      angle += rest * (1 - exp(-9 * dt));
      ring = min(1, ring + dt * 2.1);
    }
    trail.push([x, y, now]);
    while (now - trail[0][2] > 620) trail.shift();
    pen.clearRect(0, 0, innerWidth, innerHeight);
    pen.lineCap = 'butt';
    for (let i = 1; i < trail.length; i++) {
      const u = 1 - (now - trail[i][2]) / 620;
      pen.strokeStyle = u > 0.72 ? '#ffd9a5' : u > 0.38 ? '#ff812c' : '#4d7dff';
      pen.globalAlpha = u * u;
      pen.lineWidth = 13 * u;
      pen.beginPath();
      pen.moveTo(trail[i - 1][0], trail[i - 1][1]);
      pen.lineTo(trail[i][0], trail[i][1]);
      pen.stroke();
    }
    pen.globalAlpha = 1;
    if (ring) {
      const sweep = 1 - (1 - ring) ** 3;
      pen.strokeStyle = '#ff812c';
      pen.lineWidth = 4;
      pen.beginPath();
      pen.ellipse(cx, cy, rx, ry, -0.035, 2.36, 2.36 + sweep * 6.5);
      pen.stroke();
    }
    pen.save();
    pen.translate(x, y);
    pen.rotate(calm ? -PI / 4 : angle);
    pen.scale(0.42, 0.42);
    pen.translate(-140, -52);
    pen.shadowColor = '#ff5a00';
    pen.shadowBlur = 26;
    pen.fillStyle = '#fff5df';
    pen.fill(swift, 'evenodd');
    pen.restore();
    label.style.opacity = ring;
    const half = label.offsetWidth / 2 + 12;
    label.style.transform = `translate(${max(half, min(innerWidth - half, cx))}px,${
      below || cy - ry - label.offsetHeight - 18 < 8 ? cy + ry + 46 : cy - ry - label.offsetHeight - 18
    }px) translateX(-50%)`;
    frame = requestAnimationFrame(step);
  }
  frame = requestAnimationFrame(step);
  if (calm) land();
  window.addEventListener('resize', resize);
  return () => {
    cancelAnimationFrame(frame);
    window.removeEventListener('resize', resize);
    pen.clearRect(0, 0, innerWidth, innerHeight);
    label.style.opacity = 0;
  };
}
