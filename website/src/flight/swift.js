export const clamp = (x) => Math.max(0, Math.min(1, x));
export function smooth(a, b, value) {
  const t = clamp((value - a) / (b - a));
  return t * t * (3 - 2 * t);
}

// Corresponding beak, leading edges, elbows and tail. Open the wings before
// drawing out the shaft, so neither elbow ever crosses the other wing.
const swift = [
  -14, -13, -35, -8, -66, -41, -100, -54, -154, -52, -111, -39, -93, -16, -85, -5, -96, -4, -128, -2, -128,
  -1, -102, 0, -85, 3, -97, 15, -120, 28, -157, 39, -114, 39, -72, 31, -40, 12, -19, 0, 0, 0,
];
const wing = [
  -27, -10, -66, -23, -144, -52, -246, -91, -321, -94, -270, -74, -210, -35, -169, -12, -198, 3, -261, 23,
  -258, 26, -215, 25, -168, 19, -196, 64, -246, 107, -311, 137, -213, 104, -114, 54, -61, 31, -28, 14, 0, 0,
];
const arrow = [
  -42, 12.5, -84, 25, -174, 52, -264, 79, -354, 106, -318, 115, -282, 124, -247, 133, -305, 230, -363, 327,
  -345, 320, -263, 263.5, -181, 207, -172, 235, -163, 263, -154, 291, -113, 213, -72, 136, -41, 77, -20, 37.5,
  0, 0,
];
export const pitch = Math.atan2(327, 363);
const level = arrow.map((x, i) => x * Math.cos(pitch) + arrow[i ^ 1] * Math.sin(pitch) * (i % 2 ? 1 : -1));

const commands = { 0: 'Q', 4: 'C', 16: 'Q', 20: 'L', 22: 'Q', 26: 'C', 38: 'Q' };
export function outline(span, fold, tips) {
  const a = -pitch * fold;
  const c = Math.cos(a),
    s = Math.sin(a);
  let path = 'M0 0';
  for (let i = 0; i < swift.length; i += 2) {
    const x = (1 - fold) * (swift[i] + (wing[i] - swift[i]) * span) + fold * level[i];
    const y = (1 - fold) * (swift[i + 1] + (wing[i + 1] - swift[i + 1]) * span) + fold * level[i + 1];
    const px = c * x - s * y,
      py = s * x + c * y;
    if (tips && (i === 8 || i === 20 || i === 30)) {
      const j = i === 8 ? 0 : i === 20 ? 2 : 4;
      tips[j] = px;
      tips[j + 1] = py;
    }
    path += (commands[i] ?? ' ') + px.toFixed(2) + ' ' + py.toFixed(2);
  }
  return path + 'Z';
}
export const swiftPath = outline(0, 0);
export const arrowPath = outline(1, 1);

export function launch(age) {
  const k = clamp(age / 0.74);
  const surge = k * k * k * (10 + k * (6 * k - 15));
  return 0.24 * k * (2 - k) + 0.76 * surge;
}

export function bankAt(p) {
  return smooth(0.025, 0.345, p);
}
export function depthAt(p, zoom) {
  const fall = smooth(0.04, 0.82, p + 0.032 * Math.sin(Math.PI * clamp(p / 0.44)) ** 2);
  const close = Math.sin(Math.PI * clamp(p / 0.235));
  return (1 + 0.066 * close * close) / (1 + (1 / zoom - 1) * fall * fall);
}
