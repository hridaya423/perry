export type Point = { x: number; y: number };

export function splitMix(seed: bigint) {
  const mask = (1n << 64n) - 1n;
  let state = (seed * 0x9e3779b97f4a7c15n) & mask;
  return () => {
    state = (state + 0x9e3779b97f4a7c15n) & mask;
    let z = state;
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & mask;
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & mask;
    z = z ^ (z >> 31n);
    return Number(z >> 11n) / 2 ** 53;
  };
}

export function sampled(points: Point[], step = 2.5, jitter = 0.6, seed = 0n): Point[] {
  if (points.length < 2) return points;
  const knot = (index: number) => points[Math.min(Math.max(index, 0), points.length - 1)];
  const output: Point[] = [];
  for (let i = 0; i < points.length - 1; i++) {
    const [p0, p1, p2, p3] = [knot(i - 1), knot(i), knot(i + 1), knot(i + 2)];
    const t0 = 0;
    const t1 = t0 + Math.max(Math.hypot(p1.x - p0.x, p1.y - p0.y) ** 0.5, 1e-4);
    const t2 = t1 + Math.max(Math.hypot(p2.x - p1.x, p2.y - p1.y) ** 0.5, 1e-4);
    const t3 = t2 + Math.max(Math.hypot(p3.x - p2.x, p3.y - p2.y) ** 0.5, 1e-4);
    const substeps = Math.max(1, Math.ceil(Math.hypot(p2.x - p1.x, p2.y - p1.y) / step));
    for (let s = 0; s < substeps; s++) {
      const t = t1 + ((t2 - t1) * s) / substeps;
      const lerp = (a: Point, b: Point, ta: number, tb: number) => {
        const w = (t - ta) / Math.max(tb - ta, 1e-6);
        return { x: a.x + (b.x - a.x) * w, y: a.y + (b.y - a.y) * w };
      };
      const a1 = lerp(p0, p1, t0, t1);
      const a2 = lerp(p1, p2, t1, t2);
      const a3 = lerp(p2, p3, t2, t3);
      output.push(lerp(lerp(a1, a2, t0, t2), lerp(a2, a3, t1, t3), t1, t2));
    }
  }
  output.push(points[points.length - 1]);
  if (jitter <= 0 || output.length <= 2) return output;
  const unit = splitMix(seed);
  for (let i = 1; i < output.length - 1; i++) {
    const dx = output[i + 1].x - output[i - 1].x;
    const dy = output[i + 1].y - output[i - 1].y;
    const length = Math.max(Math.hypot(dx, dy), 1e-4);
    const amount = (unit() * 2 - 1) * jitter;
    output[i] = { x: output[i].x + (-dy / length) * amount, y: output[i].y + (dx / length) * amount };
  }
  return output;
}

export function widths(count: number, baseWidth: number, seed = 0n): number[] {
  const unit = splitMix(seed ^ 0xa5a5a5a5n);
  return Array.from({ length: count }, (_, i) => {
    const progress = i / Math.max(count - 1, 1);
    const taper = 0.35 + 0.65 * Math.min(1, Math.min(progress, 1 - progress) / 0.15);
    return Math.max(0.5, baseWidth * taper * (0.82 + 0.36 * unit()));
  });
}

export function outline(samples: Point[], widths: number[], progress: number): string {
  const count = Math.max(2, Math.ceil(samples.length * Math.min(Math.max(progress, 0), 1)));
  const center = samples.slice(0, count);
  const normal = (i: number) => {
    const previous = center[Math.max(i - 1, 0)];
    const next = center[Math.min(i + 1, center.length - 1)];
    const length = Math.max(Math.hypot(next.x - previous.x, next.y - previous.y), 1e-4);
    return { x: -(next.y - previous.y) / length, y: (next.x - previous.x) / length };
  };
  const side = (i: number, sign: number) => {
    const n = normal(i);
    const half = widths[i] / 2;
    return `${(center[i].x + sign * n.x * half).toFixed(2)} ${(center[i].y + sign * n.y * half).toFixed(2)}`;
  };
  const forward = center.map((_, i) => side(i, 1));
  const back = center.map((_, i) => side(center.length - 1 - i, -1));
  return `M${forward.join("L")}L${back.join("L")}Z`;
}

const origin = { x: 18, y: 20 };
const knots: [number, number][] = [
  [10, 150], [43, 116], [77, 64], [94, 30], [91, 16], [79, 24], [68, 60], [57, 110], [48, 150],
  [55, 128], [70, 108], [88, 100], [99, 108], [98, 128], [96, 146], [102, 153], [117, 147],
  [135, 134], [156, 118], [161, 104], [152, 98], [137, 104], [125, 124], [126, 144], [141, 153],
  [164, 148], [186, 128], [215, 74], [232, 34], [232, 16], [220, 22], [206, 66], [195, 124],
  [198, 149], [214, 150], [236, 130], [265, 74], [282, 34], [282, 16], [270, 22], [256, 66],
  [245, 124], [248, 149], [264, 150], [284, 132], [298, 110], [316, 100], [331, 106], [331, 124],
  [319, 144], [302, 152], [289, 145], [289, 127], [300, 109], [314, 101], [329, 99], [341, 102],
];

function smoothed(values: number[], radius: number): number[] {
  return values.map((_, i) => {
    const window = values.slice(Math.max(i - radius, 0), Math.min(i + radius, values.length - 1) + 1);
    return window.reduce((sum, value) => sum + value, 0) / window.length;
  });
}

const range = (start: number, end: number) => ({ start, end });
const phase = (time: number, { start, end }: { start: number; end: number }) => Math.min(Math.max((time - start) / (end - start), 0), 1);
const easeOut = (t: number) => 1 - (1 - t) ** 3;
const easeInOut = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
const quadratic = (a: Point, c: Point, b: Point, t: number) => {
  const u = 1 - t;
  return { x: u * u * a.x + 2 * u * t * c.x + t * t * b.x, y: u * u * a.y + 2 * u * t * c.y + t * t * b.y };
};

export const hello = (() => {
  const canvas = { width: 440, height: 220 };
  const samples = sampled(knots.map(([x, y]) => ({ x: x + origin.x, y: y + origin.y })), 1.2, 0.22, 11n);
  const base = smoothed(widths(samples.length, 8.2, 5n), 10);
  const slant = smoothed(
    samples.map((_, i) => {
      const a = samples[Math.max(i - 2, 0)];
      const b = samples[Math.min(i + 2, samples.length - 1)];
      const length = Math.max(Math.hypot(b.x - a.x, b.y - a.y), 0.001);
      return 0.58 + 0.42 * Math.max(0, (b.y - a.y) / length);
    }),
    8,
  );
  return {
    canvas,
    samples,
    widths: base.map((width, i) => width * slant[i]),
    period: { x: 356 + origin.x, y: 147 + origin.y },
    periodRadius: 5.2,
    mascot: 56,
    arrival: range(0, 0.42),
    writing: range(0.42, 2.45),
    lift: range(2.45, 2.74),
    crouch: range(2.78, 2.92),
    leap: range(2.92, 3.36),
    exit: { x: canvas.width / 2, y: -150 },
    duration: 3.4,
  };
})();

export function inkProgress(time: number): number {
  const t = phase(time, hello.writing);
  return t * t * (3 - 2 * t) * 0.18 + t * 0.82;
}

export type Pose = { face: "focused" | "happy"; gaze: [number, number]; lean: number; stretch: number; stretchAngle: number };

export type HelloFrame = {
  stroke: string | null;
  head: { point: Point; width: number } | null;
  dot: number | null;
  mascot: { point: Point; opacity: number; pose: Pose } | null;
};

function pen(time: number): { point: Point; heading: Point } {
  const { samples, writing, leap, lift, period, exit } = hello;
  const first = samples[0];
  const last = samples[samples.length - 1];
  if (time < writing.start) {
    const t = easeOut(phase(time, hello.arrival));
    return { point: quadratic({ x: first.x + 70, y: first.y - 90 }, { x: first.x + 30, y: first.y - 80 }, first, t), heading: { x: -0.4, y: 0.9 } };
  }
  if (time < writing.end) {
    const index = Math.min(Math.round((samples.length - 1) * inkProgress(time)), samples.length - 1);
    const ahead = samples[Math.min(index + 4, samples.length - 1)];
    const behind = samples[Math.max(index - 4, 0)];
    const length = Math.max(Math.hypot(ahead.x - behind.x, ahead.y - behind.y), 0.001);
    return { point: samples[index], heading: { x: (ahead.x - behind.x) / length, y: (ahead.y - behind.y) / length } };
  }
  if (time >= leap.start) {
    const t = phase(time, leap);
    const control = { x: period.x - 10, y: -40 };
    const point = quadratic(period, control, exit, t * t);
    const ahead = quadratic(period, control, exit, Math.min(t * t + 0.05, 1));
    const length = Math.max(Math.hypot(ahead.x - point.x, ahead.y - point.y), 0.001);
    return { point, heading: { x: (ahead.x - point.x) / length, y: (ahead.y - point.y) / length } };
  }
  const t = easeInOut(phase(time, lift));
  const control = { x: (last.x + period.x) / 2 + 6, y: Math.min(last.y, period.y) - 34 };
  return { point: quadratic(last, control, period, t), heading: { x: 0.3, y: 0.95 } };
}

export function helloFrame(time: number): HelloFrame {
  const progress = inkProgress(time);
  const index = Math.max(Math.ceil(hello.samples.length * progress) - 1, 0);
  const writing = time >= hello.writing.start;
  const { point, heading } = pen(time);
  const crouch = Math.sin(Math.PI * phase(time, hello.crouch));
  const flight = phase(time, hello.leap);
  const pose: Pose = {
    face: time >= hello.lift.end ? "happy" : "focused",
    gaze: time >= hello.crouch.start ? [-0.3, -0.95] : [heading.x * 0.8, heading.y * 0.6],
    lean: time >= hello.crouch.start ? 0 : heading.x * 0.08,
    stretch: 1 - 0.2 * crouch + 0.35 * Math.min(flight * 3, 1),
    stretchAngle: flight > 0 ? Math.atan2(heading.y, heading.x) : Math.PI / 2,
  };
  return {
    stroke: writing ? outline(hello.samples, hello.widths, progress) : null,
    head: writing && progress < 1 ? { point: hello.samples[index], width: hello.widths[index] } : null,
    dot: time >= hello.lift.end ? easeOut(Math.min(Math.max((time - hello.lift.end) / 0.16, 0), 1)) : null,
    mascot: time < hello.leap.end
      ? { point, opacity: easeOut(phase(time, hello.arrival)) * (1 - phase(time, hello.leap)), pose }
      : null,
  };
}
