export const clamp = (x) => Math.min(1, Math.max(0, x));
export const mix = (a, b, t) => a + (b - a) * t;
export const smooth = (a, b, x) => {
  const t = clamp((x - a) / (b - a));
  return t * t * (3 - 2 * t);
};

function cubic(a, b, c, d, t) {
  const s = 1 - t;
  return s * s * s * a + 3 * s * t * (s * b + t * c) + t * t * t * d;
}

// The last two curves pass behind the Preview window, then through the
// empty space to its right. All coordinates are relative to the sticky stage.
export function approach(t, target, aspect) {
  const [x, y] = target;
  const portrait = aspect < 1;
  const margin = portrait ? 0.16 : 0.079;
  const bend = portrait ? 0.57 : 0.32;
  const startX = portrait ? 0.86 : 0.612,
    startY = portrait ? 0.043 : 0.116;
  if (t < 0.38) {
    const f = t / 0.38;
    return [
      cubic(startX, startX, portrait ? 0.86 : 0.2, portrait ? 0.92 : 0.44, f),
      cubic(startY, 0.245, bend - 0.128, bend + 0.09, f),
    ];
  }
  const f = (t - 0.38) / 0.62;
  return [
    cubic(portrait ? 0.92 : 0.44, portrait ? 0.97 : 0.62, x + margin * 2, x, f),
    cubic(bend + 0.09, bend + 0.18, y - 0.06, y, f),
  ];
}

export function launchLayout(w, h) {
  const aspect = w / h,
    compact = aspect < 1;
  const scale = Math.min(w * (compact ? 0.000523 : 0.000395), h * 0.000663);
  const startX = (compact ? 0.498 : 0.524) + (865 * scale) / w;
  const startY = compact ? 0.515 : aspect < 1.2 ? 0.46 : 0.399;
  return { scale, startX, startY };
}

export function flightState(frame) {
  const {
    width: w,
    height: h,
    time,
    progress: p,
    lookX = 0,
    lookY = 0,
    launch = 1,
    still = false,
    target = [0.716, 0.657],
  } = frame;
  const aspect = w / h,
    compact = aspect < 1;
  const { startX, startY, scale } = launchLayout(w, h);
  const energy = still ? 0 : 1;
  const entry = 1 - Math.pow(1 - launch, 2.6);
  const drift = energy * (1 - smooth(0.0, 0.19, p));
  const x = startX * w + drift * (lookX * 20 + 5.1 * Math.sin(time * 2.65)) * scale - (1 - entry) * w * 0.98;
  const y =
    startY * h + drift * (lookY * 31 + 5.7 * Math.sin(time * 3.26) + 2 * Math.sin(time * 6.52)) * scale;
  const fold = smooth(0.21, 0.68, launch);
  const nose = y + scale * 176 * (1 - fold);
  const fall = smooth(0.09, 0.61, p);
  const lift = smooth(0.545, 0.745, p);
  const settle = smooth(0.735, 1, p);
  const arrive = approach(settle, target, aspect);
  const from = x + w * (compact ? 0.017 : 0.048) * Math.sin(smooth(0, 0.19, p) * Math.PI);
  const px = mix(mix(from, w * 0.377, fall), arrive[0] * w, lift);
  const drop = clamp((p - 0.09) / 0.49);
  // Free fall with linear air resistance, normalized to the height of the opening.
  const gravity = (drop - (1 - Math.exp(-2.7 * drop)) / 2.7) / 0.65452;
  const py = mix(
    nose - 0.068 * h * Math.sin(smooth(0, 0.25, p) * Math.PI) + gravity * h * (0.817 - startY),
    arrive[1] * h,
    lift,
  );
  const bank = smooth(0.035, 0.305, p),
    exit = smooth(0.61, 0.86, p);
  const angle =
    bank * 3.13 +
    exit * 1.71 +
    (0.015 * Math.sin(time * 2.9) + lookY * 0.029) * drift +
    Math.sin(Math.PI * fall) * 0.36 -
    0.267 * smooth(0.329, 0.478, p) * (1 - smooth(0.541, 0.698, p)) -
    0.27 * Math.sin(2 * Math.PI * settle);
  const depth = 1 - (0.73 - 0.164 * (1 - smooth(0.51, 0.95, aspect))) * smooth(0.093, 0.515, p);
  const size = mix(
    scale * depth,
    frame.landingSize ?? w * (compact ? 0.00014 : 0.000065),
    smooth(0.514, 0.951, p),
  );
  return {
    tip: [px, py],
    size,
    angle,
    scale,
    origin: [x, y],
    bank: 1 - 0.52 * Math.sin(bank * Math.PI) - 0.27 * Math.sin(exit * Math.PI),
    fold,
    land: smooth(0.68, 0.96, p),
    entry,
    target,
  };
}
