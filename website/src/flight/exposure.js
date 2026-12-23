import { outline, arrowPath, smooth } from './swift';
import { bird } from '../identity';
import { project } from './course';
const { sin, cos, pow } = Math;

const warm = ['#ff4508', '#ff7211', '#ea3104', '#ff9d38'],
  cool = ['#1b4bef', '#2a60ff', '#3524ed'];
let cached;
export function exposure() {
  return (cached ??= develop());
}
async function develop() {
  const release = () => globalThis.scheduler?.yield?.() ?? new Promise((resolve) => setTimeout(resolve, 0));

  const layer = document.createElement('canvas'),
    c = layer.getContext('2d');
  layer.width = 2400;
  layer.height = 825;
  c.scale(1.5, 1.5);
  c.globalCompositeOperation = 'lighter';
  let seed = 923;
  function rand() {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return seed / 4294967296;
  }
  function grain(x, y, l, h, col, a) {
    c.fillStyle = col;
    c.globalAlpha = Math.min(a, 1);
    c.fillRect(x - l, y, l, h);
  }
  // Each band has a height, slope, width, brightest point, falloff, intensity and palette.
  const bands = [
    [218, -0.084, 11, 865, 342, 0.55, cool],
    [310, -0.106, 24, 1235, 256, 1.18, warm],
    [333, -0.09, 18, 450, 238, 0.8, warm],
    [433, -0.161, 22, 592, 485, 1.21, cool],
    [447, -0.073, 18, 1098, 354, 1.24, warm],
    [476, -0.072, 8, 836, 286, 1.09, warm],
    [234, -0.043, 21, 1372, 219, 1.28, warm],
    [284, -0.064, 14, 425, 172, 1.02, warm],
    [409, -0.39, 6, 112, 115, 0.63, warm],
    [435, -0.162, 34, 1079, 270, 1.2, cool],
    [267, -0.028, 14, 1196, 240, 0.86, warm],
    [484, -0.082, 15, 1172, 160, 1.25, warm],
  ];
  const streams = Array.from({ length: 144 }, (_, i) => [
    ...bands[i % bands.length],
    rand() - 0.5,
    rand() * 12,
    rand(),
  ]);
  for (let i = 0; i < 156000; i++) {
    if (i % 12000 === 0) await release();
    const [base, tilt, width, focus, reach, energy, palette, line, phase, level] =
      streams[i % streams.length];
    const x = rand() * 1630,
      u = x / 1600;
    const scatter = rand() + rand() + rand() - 1.5;
    const spread = 0.59 + 0.7 * u;
    const y =
      base +
      tilt * x +
      spread *
        (line * width * 2.3 +
          5 * sin(phase + u * 7) +
          3 * cos(phase + u * 22) +
          scatter * (width * 0.63 + rand() ** 5 * 187 + 3));
    const pulse = 0.105 + 1.65 * Math.exp(-(((x - focus) / reach) ** 2));
    const flicker = 0.39 + 0.98 * pow(cos(7 * u - phase), 6);
    const gain =
      energy * pulse * flicker * (0.53 + 1.1 * level) * smooth(0, 154, 1560 - x - Math.max(0, y - 77) * 0.99);
    const l = 0.8 + rand() ** 6 * 155;
    grain(
      x,
      y,
      l,
      0.47 + rand() * 1.43,
      palette[Math.floor(rand() * palette.length)],
      gain * (0.043 + 0.45 / (l + 1)),
    );
  }
  for (const [x, y, s, t, power] of [
    [232, 320, 1, 0, 1.12],
    [596, 294, 0.75, 0.55, 0.6],
    [990, 264, 1, 0.985, 0.61],
    [1512, 77, 1, 1, 0.72],
  ]) {
    await release();
    const form = new Path2D(t === 1 ? arrowPath : outline(t, 0));
    c.save();
    c.translate(x, y);
    c.scale(s, s);
    for (let n = 0; n < 90; n++) {
      c.globalAlpha = 0.013 * power * (1 - n / 90);
      c.fillStyle = n > 16 ? '#fe5207' : '#ffb375';
      c.save();
      c.translate(-n * 2.4, rand() * 11 - 5);
      c.fill(form);
      c.restore();
    }
    c.globalAlpha = t === 1 ? 0 : t === 0 ? 0.91 : t < 0.6 ? 0.03 : 0.205;
    c.shadowColor = '#ff5a09';
    c.shadowBlur = 30;
    c.fillStyle = t === 1 ? '#fff9ed' : '#ffb666';
    c.fill(form);
    c.shadowBlur = 0;
    for (let j = 0; j < 23900; j++) {
      const px = -rand() * (t === 1 ? 365 : 315),
        py = rand() * (t === 1 ? 330 : 238) - (t === 1 ? 0 : 96);
      if (!c.isPointInPath(form, 1.5 * (x + px * s), 1.5 * (y + py * s))) continue;
      const l = rand() ** 4 * (t === 1 ? 270 : 148);
      grain(
        px - (t === 1 ? l * 0.6 : 0),
        py + (rand() - 0.5) * (6 + l * 0.17),
        l + 1,
        0.95 + l * 0.01,
        rand() < 0.54 ? '#ff7828' : '#ffe7da',
        power * (0.009 + 0.87 / (l + 4)),
      );
    }
    c.restore();
  }

  const bloom = document.createElement('canvas');
  bloom.width = 264;
  bloom.height = 116;
  const halo = bloom.getContext('2d');
  halo.imageSmoothingQuality = 'high';
  halo.drawImage(layer, 0, 0, bloom.width, bloom.height);
  c.globalAlpha = 0.33;
  c.drawImage(bloom, 0, 0, 1600, 550);
  c.globalAlpha = 0.92;
  c.globalCompositeOperation = 'source-over';
  c.fillStyle = '#fff3df';
  c.translate(232 - 158, 320 - 55);
  c.fill(new Path2D(bird), 'evenodd');
  return layer;
}

export function projectExposure(canvas, plate) {
  const ctx = canvas.getContext('2d');
  const swift = new Path2D(bird);
  const steps = 84;
  const strip = new Float32Array((steps + 1) * 10);
  const lanes = [
    [-68, '#f96008'],
    [24, '#2557ff'],
    [122, '#ff640d'],
  ];
  let redraw = true,
    narrow = false;
  return {
    resize(portrait) {
      narrow = portrait;
      const width = Math.min(1600, Math.round(canvas.clientWidth * devicePixelRatio));
      if (width !== canvas.width) {
        canvas.width = width;
        canvas.height = Math.round((width * 550) / 1600);
      }
    },
    bend(p, size, zoom, path) {
      project(canvas, strip, p, size, zoom, path, 48);
      redraw = true;
    },
    paint(t, travel, age, p, nose) {
      if (p > 0 && !redraw) return;
      redraw = false;
      ctx.resetTransform();
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      const strength = smooth(0.012, 0.128, p);
      if (strength > 0) {
        ctx.setTransform(canvas.width / 2, 0, 0, -canvas.height / 2, canvas.width / 2, canvas.height / 2);
        ctx.globalCompositeOperation = 'lighter';
        for (const [offset, color] of lanes) {
          for (let lane = 0; lane < 20; lane++) {
            const spread = 1 + lane * lane * 0.148;
            ctx.beginPath();
            for (const side of [1, -1]) {
              for (let i = 0; i <= steps; i++) {
                const index = side > 0 ? i : steps - i;
                const j = index * 10,
                  a = index / steps;
                const wave = 5 * sin(a * 12 + lane) + (22 + 6 * cos(a * 20 + lane)) * sin(lane * 37);
                const width = spread * smooth(0, 0.16, a) * (1 - smooth(0.64 - p * 0.4, 1 - p * 0.41, a));
                const v = (217.5 + 122.5 * a + (offset + wave + side * width) * (1.21 - 0.6 * a)) / 550;
                ctx.lineTo(
                  strip[j] + (strip[j + 5] - strip[j]) * v,
                  strip[j + 1] + (strip[j + 6] - strip[j + 1]) * v,
                );
              }
            }
            ctx.fillStyle = color;
            ctx.globalAlpha = strength * (1 - smooth(0.71, 1, p)) * (0.19 - lane * 0.009);
            ctx.fill();
          }
        }
        ctx.globalCompositeOperation = 'source-over';
        ctx.globalAlpha = 1 - strength;
        if (strength >= 1) {
          ctx.globalAlpha = 1;
          return;
        }
      }
      const scale = canvas.width / 1560;
      ctx.setTransform(scale, 0, 0, canvas.height / 550, 48 * scale, 0);
      ctx.drawImage(plate, -48, 0, 1648, 550);
      if (narrow) {
        ctx.save();
        ctx.translate(643 - 158, 288 - 55);
        ctx.fillStyle = '#fff1d7';
        ctx.shadowColor = '#ff771b';
        ctx.shadowBlur = 9;
        ctx.fill(swift, 'evenodd');
        ctx.restore();
      }
      ctx.globalCompositeOperation = 'lighter';
      for (let i = 0; i < 180; i++) {
        const x = 1330 - ((i * 463 + t * (987 + (i % 13) * 191)) % 1350);
        const [offset, color] = lanes[i % 3];
        const y = 340 - 0.09 * x + (0.52 + (0.62 * x) / 1600) * (offset + sin(i * 34) * 27);
        ctx.fillStyle = color;
        ctx.globalAlpha = 0.18 * smooth(-48, 230, x) * (1 - smooth(978, 1330, x)) * (1 - strength);
        ctx.fillRect(x, y, 18 + (i % 8) * 9, 0.7);
      }
      ctx.globalAlpha = 1;
      if (travel < 1) {
        const x = nose[0],
          y = 340 - x * 0.081;
        const open = 1 - smooth(0.71, 1, travel);
        ctx.scale(1, 1 - 0.66 * open);
        const sweep = ctx.createRadialGradient(
          x - 900,
          y / (1 - 0.66 * open),
          740,
          x - 900,
          y / (1 - 0.66 * open),
          907,
        );
        sweep.addColorStop(0, 'black');
        sweep.addColorStop(1, 'transparent');
        ctx.globalCompositeOperation = 'destination-in';
        ctx.fillStyle = sweep;
        ctx.fillRect(-48, 0, 1648, 1700);
      }
      ctx.globalCompositeOperation = 'source-over';
    },
  };
}
