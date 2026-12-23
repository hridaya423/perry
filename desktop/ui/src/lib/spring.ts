export type SpringSpec = { response: number; damping: number };

export const motion = {
  open: { response: 0.36, damping: 0.78 },
  close: { response: 0.3, damping: 0.95 },
  resize: { response: 0.32, damping: 0.9 },
  glide: { response: 0.32, damping: 0.86 },
  snap: { response: 0.16, damping: 0.85 },
  smooth: { response: 0.4, damping: 1 },
  eyesIn: { response: 0.3, damping: 0.72 },
  eyesOut: { response: 0.26, damping: 0.95 },
} satisfies Record<string, SpringSpec>;

/** WebKit stops animation frames for a page it thinks is hidden, which can happen right after the window maps; past this deadline a spring lands on its target without them. */
const SETTLE_DEADLINE_MS = 1200;

export function stiffness({ response }: SpringSpec): number {
  return (2 * Math.PI / response) ** 2;
}

export function dampingCoefficient({ response, damping }: SpringSpec): number {
  return (4 * Math.PI * damping) / response;
}

export class Spring {
  value: number;
  target: number;
  velocity = 0;
  private k = stiffness(motion.resize);
  private c = dampingCoefficient(motion.resize);

  constructor(value: number) {
    this.value = value;
    this.target = value;
  }

  to(target: number, spec: SpringSpec): void {
    this.target = target;
    this.k = stiffness(spec);
    this.c = dampingCoefficient(spec);
  }

  set(value: number): void {
    this.value = value;
    this.target = value;
    this.velocity = 0;
  }

  step(dt: number): boolean {
    let remaining = Math.min(dt, 0.064);
    while (remaining > 0) {
      const h = Math.min(remaining, 1 / 480);
      const force = -this.k * (this.value - this.target) - this.c * this.velocity;
      this.velocity += force * h;
      this.value += this.velocity * h;
      remaining -= h;
    }
    const settled = Math.abs(this.value - this.target) < 0.01 && Math.abs(this.velocity) < 0.01;
    if (settled) this.set(this.target);
    return !settled;
  }
}

export class SpringGroup<K extends string> {
  readonly springs: Record<K, Spring>;
  private frame = 0;
  private last = 0;
  private fallback: ReturnType<typeof setTimeout> | undefined;

  constructor(initial: Record<K, number>, private readonly onFrame: (values: Record<K, number>) => void) {
    this.springs = Object.fromEntries(Object.entries(initial).map(([key, value]) => [key, new Spring(value as number)])) as Record<K, Spring>;
  }

  values(): Record<K, number> {
    return Object.fromEntries(Object.entries(this.springs).map(([key, spring]) => [key, (spring as Spring).value])) as Record<K, number>;
  }

  to(targets: Partial<Record<K, number>>, spec: SpringSpec | null): void {
    for (const [key, target] of Object.entries(targets) as [K, number][]) {
      if (spec === null) this.springs[key].set(target);
      else this.springs[key].to(target, spec);
    }
    clearTimeout(this.fallback);
    if (spec === null) {
      this.settle();
      return;
    }
    this.fallback = setTimeout(() => this.settle(), SETTLE_DEADLINE_MS);
    if (!this.frame) {
      this.last = performance.now();
      this.frame = requestAnimationFrame(this.tick);
    }
  }

  private settle(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    for (const spring of Object.values(this.springs) as Spring[]) spring.set(spring.target);
    this.onFrame(this.values());
  }

  private tick = (now: number) => {
    const dt = (now - this.last) / 1000;
    this.last = now;
    let moving = false;
    for (const spring of Object.values(this.springs) as Spring[]) moving = spring.step(dt) || moving;
    this.onFrame(this.values());
    this.frame = moving ? requestAnimationFrame(this.tick) : 0;
    if (!moving) clearTimeout(this.fallback);
  };
}
