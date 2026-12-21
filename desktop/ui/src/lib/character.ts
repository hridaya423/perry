export type Face = "open" | "wide" | "focused" | "speaking" | "worried" | "happy" | "asleep";
type Stroke = { start: [number, number]; control: [number, number]; end: [number, number]; width: number };

const vertical = (length: number, width: number): Stroke => ({ start: [0, -length / 2], control: [0, 0], end: [0, length / 2], width });
const horizontal = (length: number, width: number): Stroke => ({ start: [-length / 2, 0], control: [0, 0], end: [length / 2, 0], width });
const arc = (length: number, bend: number, width: number): Stroke => ({ start: [-length / 2, bend / 2], control: [0, -bend * 1.5], end: [length / 2, bend / 2], width });
const hidden: Stroke = { start: [0, 0], control: [0, 0], end: [0, 0], width: 0 };

export const faces: Record<Face, { eye: Stroke; mouth: Stroke }> = {
  open: { eye: vertical(0.085, 0.072), mouth: hidden },
  wide: { eye: vertical(0.12, 0.085), mouth: hidden },
  focused: { eye: vertical(0.035, 0.072), mouth: hidden },
  speaking: { eye: vertical(0.07, 0.072), mouth: horizontal(0.04, 0.065) },
  worried: { eye: vertical(0.035, 0.115), mouth: vertical(0.012, 0.055) },
  happy: { eye: arc(0.085, 0.04, 0.055), mouth: arc(0.1, -0.04, 0.045) },
  asleep: { eye: arc(0.1, -0.04, 0.065), mouth: hidden },
};

export const faceCenter: [number, number] = [0.096, 0.104];

function bodyPath(): string {
  const tip: [number, number] = [-0.3, -0.4];
  const center: [number, number] = [0.101, 0.124];
  const r = 0.3;
  const length = Math.hypot(center[0] - tip[0], center[1] - tip[1]);
  const angle = Math.atan2(center[1] - tip[1], center[0] - tip[0]) - Math.PI / 2;
  const k = 0.5523 * r;
  const [c, s] = [Math.cos(angle), Math.sin(angle)];
  const p = (x: number, y: number) => `${(x * c - y * s + tip[0]).toFixed(4)} ${(x * s + y * c + tip[1]).toFixed(4)}`;
  return [
    `M${p(0.022, 0.03)}`,
    `Q${p(0, -0.012)} ${p(-0.022, 0.03)}`,
    `C${p(-0.13, 0.17)} ${p(-r, length - 0.24)} ${p(-r, length)}`,
    `C${p(-r, length + k)} ${p(-k, length + r)} ${p(0, length + r)}`,
    `C${p(k, length + r)} ${p(r, length + k)} ${p(r, length)}`,
    `C${p(r, length - 0.2)} ${p(0.1, 0.14)} ${p(0.022, 0.03)}Z`,
  ].join("");
}

export const body = bodyPath();

export function strokePath(stroke: Stroke): string {
  return `M${stroke.start[0]} ${stroke.start[1]}Q${stroke.control[0]} ${stroke.control[1]} ${stroke.end[0]} ${stroke.end[1]}`;
}
