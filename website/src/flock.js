import { bird } from './identity';
import { reduced, onMotion } from './motion';
export function flock(canvas) {
  const ctx = canvas.getContext('2d', { alpha: false }),
    W = 1500,
    H = 630;
  let seed = 35149;
  function rand() {
    seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
    return seed / 4294967296;
  }
  const { sin, cos, PI, min, max, exp } = Math;
  const bell = () => rand() + rand() + rand() - 1.5;
  const palette = [
    '#142052',
    '#183392',
    '#2156e6',
    '#347fff',
    '#85bfff',
    '#d5e5ff',
    '#fff8eb',
    '#54220f',
    '#ac360b',
    '#f44c0a',
    '#ff8223',
    '#ffbe70',
    '#ffe2b6',
    '#fff9ed',
  ];
  const swift = new Path2D(bird);
  const atlas = document.createElement('canvas'),
    pen = atlas.getContext('2d');
  atlas.width = 48 * 32;
  atlas.height = palette.length * 32;
  palette.forEach((col, row) => {
    for (let j = 0; j < 48; j++) {
      pen.setTransform(0.174, 0, 0, 0.174, j * 32 + 16, row * 32 + 16);
      pen.rotate((j / 24) * PI);
      pen.fillStyle = col;
      pen.translate(-79, -48);
      pen.fill(swift, 'evenodd');
    }
  });
  const glow = document.createElement('canvas');
  glow.width = 192;
  glow.height = 96;
  const haze = glow.getContext('2d');
  for (const [i, color] of ['#205aff', '#ff5b09'].entries()) {
    const cx = 48 + 96 * i;
    const gradient = haze.createRadialGradient(cx, 48, 0, cx, 48, 48);
    gradient.addColorStop(0, color + '25');
    gradient.addColorStop(0.46, color + '09');
    gradient.addColorStop(1, color + '00');
    haze.fillStyle = gradient;
    haze.fillRect(96 * i, 0, 96, 96);
  }
  const mask = document.createElement('canvas');
  mask.width = W / 2;
  mask.height = H / 2;
  const silhouette = mask.getContext('2d');
  silhouette.setTransform(3.9, 0, 0, 2.6, 60, 32.5);
  silhouette.fill(swift, 'evenodd');
  const pixels = silhouette.getImageData(0, 0, mask.width, mask.height).data;
  const filled = [];
  for (let i = 3; i < pixels.length; i += 4) if (pixels[i] > 127) filled.push(i >> 2);
  const small = canvas.clientWidth < 600;
  const flock = Array.from({ length: small ? 3600 : 7800 }, () => {
    const at = filled[Math.floor(rand() * filled.length)];
    let rx = (at % mask.width + rand()) * 2;
    let ry = (Math.floor(at / mask.width) + rand()) * 2;
    const z = rand(),
      u = rx / W;
    const spray = rand() < 0.15;
    const loose = spray ? 80 : 7;
    rx += bell() * loose;
    ry += bell() * loose;
    return {
      rx,
      ry,
      x: rx,
      y: ry,
      dx: 0,
      dy: 0,
      u,
      z,
      v: rand(),
      spray,
      size: (4.6 + z ** 6 * 19 + rand() * 5) * (small ? 1.35 : 1),
      phase: rand() * PI * 2,
    };
  });
  flock.sort((a, b) => a.z - b.z);
  let paused = reduced(),
    visible = true,
    anim = 0,
    last = 0,
    clock = 0;
  const mouse = { x: 0, y: 0, inside: false, power: 0 };
  const radius = 150;
  function paint(step = 0, reset = false) {
    const { x: pointerX, y: pointerY, power } = mouse;
    ctx.setTransform(canvas.width / W, 0, 0, canvas.height / H, 0, 0);
    ctx.fillStyle = '#000';
    ctx.fillRect(0, 0, W, H);
    const decay = exp(-step * 9.5);
    const time = clock * 1.22;
    for (const p of flock) {
      const r = p.phase;
      const glide = sin(time + r);
      const wave = sin(time * 1.2 - p.rx * 0.008 + p.ry * 0.003);
      const wings = 1 - p.u;
      const loose = p.spray ? 4 : 1;
      const wind = sin(time * 1.7 - p.u * 9 + p.ry * 0.004);
      let x = p.rx + loose * (6 * glide + 4 * wave) + 22 * wings * wind;
      let y = p.ry + loose * cos(time + r) * 4 + wings * (27 * wave + 12 * wind);
      let gleam = 0,
        turn = 0;
      if (power > 0.001) {
        const dx = x - pointerX,
          dy = y - pointerY;
        const d2 = dx * dx + dy * dy;
        if (d2 < radius ** 2) {
          const wake = (1 - d2 / radius ** 2) ** 2 * power;
          const bank = (0.1 + 0.12 * p.z) * wake;
          x -= dy * bank;
          y += dx * bank;
          turn = bank * 1.5;
          gleam = wake * 0.2;
        }
      }
      if (!paused && arrival < 1) {
        const open = 1 - Math.pow(1 - min(1, arrival / (0.6 + 0.4 * p.u)), 3);
        y = 315 + (y - 315) * open;
        x -= (1 - open) * 400;
      }
      if (reset) {
        p.x = x;
        p.y = y;
        p.dx = p.dy = 0;
      } else {
        const force = step * (107 + 67 * p.z);
        p.dx = (p.dx + (x - p.x) * force) * decay;
        p.dy = (p.dy + (y - p.y) * force) * decay;
        p.x += p.dx * step;
        p.y += p.dy * step;
      }
      const speed = Math.abs(p.dx) + Math.abs(p.dy);
      const length = p.size * (1 + min(0.48, speed * 0.00035));
      const glint = exp(-(((p.u - ((time * 0.37) % 1.65) + 0.28) / 0.095) ** 2));
      const warmth = sin(p.ry * 0.035 + p.rx * 0.006 - time * 0.95) * 0.5 + 0.5;
      const light = 0.12 + p.u * 0.54 + warmth * 0.23 + (p.z - 0.5) * 0.48 + glide * 0.12 + glint * 0.35;
      const band = (p.ry > 308 + 55 * wave && p.v > 0.15) || p.v < 0.105 ? 0 : 7;
      const col = band + max(0, min(6, Math.floor(7 * (light + gleam + (p.spray ? -0.29 : 0)))));
      const direction = wave * 0.18 + wind * 0.24 + glide * 0.15 + turn;
      const rotation = direction + Math.atan2(p.dy, 310 + Math.abs(p.dx)) * 0.94;
      const index = (Math.round((rotation * 24) / PI) + 96) % 48;
      if (p.z < 0.086 && !p.spray) {
        const span = 54 + 44 * glint;
        ctx.drawImage(glow, (band / 7) * 96, 0, 96, 96, p.x - span, p.y - span * 0.61, span * 2, span * 1.22);
      }
      ctx.drawImage(
        atlas,
        index * 32,
        col * 32,
        32,
        32,
        p.x - length * 0.5,
        p.y - length * 0.5,
        length,
        length,
      );
    }
  }
  let arrival = 0;
  function unfold() {
    const rect = canvas.getBoundingClientRect();
    arrival = min(1, max(0, (innerHeight - rect.top) / min(innerHeight * 0.84, rect.height * 0.92)));
  }
  function tick(now) {
    anim = 0;
    if (!visible) return;
    const dt = min(0.034, (now - (last || now - 16)) / 1000);
    last = now;
    if (!paused) {
      clock += dt;
      mouse.power *= exp(-dt * 9);
      paint(dt);
      schedule();
    } else paint(0, true);
  }
  function schedule() {
    if (!anim && visible) anim = requestAnimationFrame(tick);
  }
  function point(e) {
    if (paused || e.pointerType === 'touch') return;
    const bounds = canvas.getBoundingClientRect();
    const x = ((e.clientX - bounds.left) * W) / bounds.width;
    const y = ((e.clientY - bounds.top) * H) / bounds.height;
    if (mouse.inside) {
      const distance = Math.hypot(x - mouse.x, y - mouse.y);
      mouse.power += (1 - mouse.power) * (1 - exp(-distance / 48));
    }
    mouse.inside = true;
    mouse.x = x;
    mouse.y = y;
  }
  function depart() {
    mouse.inside = false;
  }

  canvas.addEventListener('pointermove', point);
  canvas.addEventListener('pointerleave', depart);
  const off = onMotion(() => {
    paused = reduced();
    if (paused) {
      mouse.inside = false;
      mouse.power = 0;
    }
    last = 0;
    schedule();
  });
  const observer = new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    if (visible) {
      last = 0;
      schedule();
    }
  });
  observer.observe(canvas);
  unfold();
  window.addEventListener('scroll', unfold, { passive: true });
  window.addEventListener('resize', unfold);
  paint(0, true);
  return {
    dispose() {
      cancelAnimationFrame(anim);
      observer.disconnect();
      window.removeEventListener('scroll', unfold);
      window.removeEventListener('resize', unfold);
      off();
      canvas.removeEventListener('pointermove', point);
      canvas.removeEventListener('pointerleave', depart);
    },
  };
}
