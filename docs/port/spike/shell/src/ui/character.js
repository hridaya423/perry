export function characterSVG(size, face = 'open') {
  const tx = -0.30, ty = -0.40, cx = 0.101, cy = 0.124, r = 0.30;
  const d = Math.hypot(cx - tx, cy - ty);
  const phi = Math.atan2(ty - cy, tx - cx);
  const beta = Math.acos(r / d);
  const p1 = [cx + r * Math.cos(phi + beta), cy + r * Math.sin(phi + beta)];
  const p2 = [cx + r * Math.cos(phi - beta), cy + r * Math.sin(phi - beta)];
  const path = `M${tx} ${ty} L${p1[0]} ${p1[1]} A${r} ${r} 0 1 1 ${p2[0]} ${p2[1]} Z`;
  const fx = 0.096, fy = 0.104, gx = -0.5 * 0.035, gy = -0.4 * 0.03;
  const [len, w] = face === 'focused' ? [0.035, 0.072] : [0.085, 0.072];
  const eye = (sx) => {
    const ex = fx + sx * 0.085 + gx, ey = fy - 0.03 + gy, l = len * 1.15;
    return `<line x1="${ex}" y1="${ey - l / 2}" x2="${ex}" y2="${ey + l / 2}" stroke="#0C0D0E" stroke-width="${w * 1.15}" stroke-linecap="round"/>`;
  };
  return `<svg width="${size}" height="${size}" viewBox="-0.5 -0.5 1 1" overflow="visible">
    <path d="${path}" fill="none" stroke="#000" stroke-opacity="0.3" stroke-width="0.14" stroke-linejoin="round" transform="translate(0 0.03)"/>
    <path d="${path}" fill="none" stroke="#fff" stroke-width="0.14" stroke-linejoin="round"/>
    <path d="${path}" fill="#9CCBB6" stroke="#0C0D0E" stroke-width="0.055" stroke-linejoin="round"/>
    ${eye(-1)}${eye(1)}
  </svg>`;
}

export class Spring {
  constructor(v) { this.x = v; this.t = v; this.vel = 0; this.k = 300; this.c = 27; }
  to(t, response, damping) {
    this.t = t;
    this.k = (2 * Math.PI / response) ** 2;
    this.c = 4 * Math.PI * damping / response;
  }
  set(v) { this.x = v; this.t = v; this.vel = 0; }
  step(dt) {
    let rem = Math.min(dt, 0.1);
    while (rem > 0) {
      const h = Math.min(rem, 1 / 240);
      this.vel += (-this.k * (this.x - this.t) - this.c * this.vel) * h;
      this.x += this.vel * h;
      rem -= h;
    }
    return Math.abs(this.x - this.t) > 0.01 || Math.abs(this.vel) > 0.01;
  }
}
