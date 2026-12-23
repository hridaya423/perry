import { clamp, mix, launchLayout } from './trajectory';

// Canvas-only relief map. Both skies use the same occlusion and horizon data.
function paintSkies(day, dusk, rand) {
  const w = day.width,
    h = day.height;
  const colors = ['#00265a', '#06559c', '#74b9e3', '#fff0d4'];
  const sunset = ['#00091b', '#102d61', '#f5a079', '#ffcf8e'];
  const maps = [day, dusk].map((source, n) => {
    const ctx = source.getContext('2d');
    const g = ctx.createLinearGradient(0, 0, 0, h * 0.915);
    [0.0, 0.58, 0.801, 1].forEach((t, i) => g.addColorStop(t, (n ? sunset : colors)[i]));
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, w, h);
    return ctx.getImageData(0, 0, w, h);
  });
  const [sun, night] = maps.map((m) => m.data);
  const grid = Float32Array.from({ length: 65536 }, () => rand() - 0.5);
  function field(x, y) {
    const a = Math.floor(x),
      b = Math.floor(y);
    const x0 = a & 255,
      x1 = (a + 1) & 255,
      y0 = (b & 255) * 256,
      y1 = ((b + 1) & 255) * 256;
    const dx = x - a,
      dy = y - b;
    const t = dx * dx * (3 - 2 * dx);
    return mix(
      mix(grid[y0 + x0], grid[y0 + x1], t),
      mix(grid[y1 + x0], grid[y1 + x1], t),
      dy * dy * (3 - 2 * dy),
    );
  }
  const limit = new Int32Array(w).fill(h);
  const previous = new Float32Array(w);
  const previousFill = new Float32Array(w);
  for (let j = 0; j < 448; j++) {
    const depth = 0.674 * Math.pow(1 - j / 462, 1.59) + 0.009;
    const z = 1 / depth;
    let hill = -100,
      west = 0;
    for (let i = 0; i < w; i++) {
      if (limit[i] < h * 0.694) continue;
      const x = ((i - w * 0.5) * z) / h;
      let mass = field(x * 0.87, z * 0.87) * 0.61;
      let f = 1.85;
      for (let k = 0; k < 6; k++) {
        mass += (field(x * f + mass, z * f) * 0.558) / f;
        f *= 2.13;
      }
      const y = Math.max(Math.floor(h * (0.706 + depth * (0.76 - mass))), 0);
      const slope = (mass - west) * h * depth;
      const step = (mass - previous[i]) * h * depth;
      hill = Math.max(hill - 0.29 / (h * depth), mass);
      west = previous[i] = mass;
      if (y >= limit[i]) continue;
      const brightness = clamp(0.383 + 0.73 * mass + 0.077 * slope + 0.044 * step - (hill - mass) * 6.9);
      const shine = mix(brightness, previousFill[i], 0.46);
      previousFill[i] = brightness;
      const fill = clamp((shine - 0.25) * 1.9);
      const rim = clamp((shine - 0.66) * 3.2);
      const fog = 0.73 * Math.exp(-depth * 20);
      const r = 42 + 62 * shine + 157 * fill + 22 * rim;
      const g = 80 + 49 * shine + 95 * fill + 39 * rim;
      const b = 132 + 36 * shine + 36 * fill + 18 * rim;
      for (let row = y; row < limit[i]; row++) {
        const pix = (row * w + i) * 4;
        const grain = rand() * 7 - 3.5;
        sun[pix] = mix(r, 176, fog) + grain;
        sun[pix + 1] = mix(g, 199, fog) + grain;
        sun[pix + 2] = mix(b, 223, fog) + grain;
        night[pix] = r * 0.91 + grain;
        night[pix + 1] = g * 0.71 + grain;
        night[pix + 2] = b * 0.64 + grain;
      }
      limit[i] = y;
    }
  }
  day.getContext('2d').putImageData(maps[0], 0, 0);
  dusk.getContext('2d').putImageData(maps[1], 0, 0);
}

function wingbeat(ctx, rand) {
  ctx.fillStyle = '#ffebd0';
  for (let i = 0; i < 2000; i++) {
    const y = (rand() - 0.5) * 451;
    ctx.globalAlpha = (0.42 - 0.0018 * Math.abs(y)) * rand();
    ctx.fillRect(-344 - rand() * 2210, 177 + y, 28 + rand() * 362, 1 + rand());
  }
  ctx.fillStyle = '#fff5df';
  ctx.save();
  ctx.translate(-1730, 105);
  ctx.scale(1.56, 1.56);
  ctx.globalAlpha = 1;
  ctx.fill(new Path2D('M0 2Q133 -7 195 39Q222 30 250 44C207 50 166 99 0 110Q286 32 0 2Z'));
  ctx.restore();
  for (let j = 0; j < 5; j++) {
    for (let i = 0; i < 8400; i++) {
      const d = rand() * 2 - 1;
      const x = -1122 + j * 171 - (158 - 10 * j) * Math.abs(d) ** 1.22;
      ctx.globalAlpha = (1 - d * d) * rand();
      ctx.fillRect(x - rand() * 81 + 32 * (rand() - 0.5), 177 + 92 * d, rand() * 8, rand() * 5);
    }
  }
  ctx.shadowBlur = 16;
  ctx.shadowColor = '#ffd395b0';
  ctx.globalAlpha = 1;
  ctx.fill(new Path2D('M0 0L-484 127L-343 182L-498 333L-463 380L-244 251L-183 331Z'));
}

export function renderStill(root, skies) {
  let seed = 1998;
  const rand = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const poster = root.querySelector('.poster');
  const aspect = root.clientWidth / root.querySelector('.hero').clientHeight;
  const w = 1024,
    h = 640;
  const width = Math.round(Math.min(1600, 1000 * aspect));
  const height = Math.round(width / aspect);
  if (poster.width === width && poster.height === height) return;
  const day = document.createElement('canvas'),
    dusk = document.createElement('canvas');
  day.width = dusk.width = w;
  day.height = dusk.height = h;
  paintSkies(day, dusk, rand);
  for (const [name, view] of Object.entries(skies)) {
    const evening = ['dawn', 'evening', 'dusk'].includes(name);
    const crop = name === 'dusk' ? 0.32 : name === 'canopy' ? 0.68 : 0.51;
    view.width = ['print', 'dusk', 'wing', 'canopy'].includes(name) ? w : 220;
    view.height = (view.width * (1 - crop) * h) / w;
    view
      .getContext('2d')
      .drawImage(evening ? dusk : day, 0, h * crop, w, h * (1 - crop), 0, 0, view.width, view.height);
  }
  poster.width = width;
  poster.height = height;
  const ctx = poster.getContext('2d');
  const { scale, startX, startY } = launchLayout(width, height);
  const view = Math.min(w, h * aspect);
  ctx.drawImage(day, (w - view) / 2, 0, view, h, 0, 0, width, height);
  ctx.translate(startX * width, startY * height);
  ctx.scale(scale, scale);
  wingbeat(ctx, rand);
}
