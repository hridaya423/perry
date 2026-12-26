export type Face = "open" | "wide" | "focused" | "speaking" | "worried" | "happy" | "asleep";
export type Status = "none" | "listening" | "thinking" | "speaking" | "working" | "done" | "needs_you" | "asleep";
export const moodFace: Record<Status, Face> = {
  none: "open", listening: "wide", thinking: "open", speaking: "speaking",
  working: "focused", done: "happy", needs_you: "worried", asleep: "asleep",
};

type Point = [number, number];
export const tip: Point = [-0.3, -0.4];
export const pointerHeading = Math.atan2(-0.524, -0.401);
const wings: Record<Face, [spread: number, sweep: number, tilt: number]> = {
  open: [1, 0, 0], wide: [1.25, 0.36, -0.06], focused: [0.74, -0.3, 0.12],
  speaking: [1.08, 0.1, -0.16], worried: [1.3, 0.7, -0.22],
  happy: [1.1, 0.06, -0.3], asleep: [0.55, -0.05, 0.2],
};

function mix([x, y]: Point, [u, v]: Point, t: number): Point {
  return [x + (u - x) * t, y + (v - y) * t];
}

function rotate([x, y]: Point, angle: number): Point {
  return [x * Math.cos(angle) - y * Math.sin(angle), x * Math.sin(angle) + y * Math.cos(angle)];
}

const beak: Point = [158, 55];
const level: Point = [0.5, 6.5 / 157];
const rear: Point = [73, 54];
// PerryBodyShape repeats the rear corner to unfold two elbows and a tail.
const swift: Point[] = [
  mix(beak, [143, 42], 2/3), mix([123, 47], [143, 42], 2/3), [123, 47],
  [96, 18], [58, 1], [4, 3], [40, 16], [65, 36], rear,
  rear, rear, rear, rear, rear, rear,
  [63, 67], [40, 82], [1, 94], [46, 94], [86, 86], [118, 67],
  mix([118, 67], [139, 55], 2/3), mix(beak, [139, 55], 2/3), beak,
];
const corners: Point[] = [[0, 0], [-84, 25], [-354, 106], [-247, 133], [-363, 327], [-181, 207], [-154, 291], [-41, 77], [0, 0]];
const pointer = corners.slice(1).flatMap((end, i) =>
  [1/3, 2/3, 1].map(t => {
    const [x, y] = rotate(mix(corners[i], end, t), Math.atan2(327, 363));
    return [x * 0.0021, y * 0.0021] as Point;
  }),
);

export function nose(fold: number, lean: number): Point {
  const [x, y] = rotate([level[0] * (1 - fold), level[1] * (1 - fold)], lean);
  return [tip[0] * fold + x, tip[1] * fold + y];
}

export function shape(face: Face, fold: number, wingbeat: number) {
  const [spread, sweep, tilt] = wings[face];
  function local([x, y]: Point): Point {
    const reach = y - beak[1];
    return [(x + Math.abs(reach) * sweep - beak[0]) / 157, reach * spread * (0.4 + 0.6 * wingbeat) / 157];
  }
  const [nx, ny] = nose(fold, 0);
  function place(point: Point) {
    const [x, y] = rotate(point, pointerHeading * fold);
    return [x + nx, y + ny];
  }
  let path = `M${nx},${ny}C${swift.map((p, i) => place(mix(local(p), pointer[i], fold))).join(" ")}Z`;
  const slit = 1 - fold / 0.25;
  if (slit > 0) {
    const feather = (p: Point) => place(local(mix([92, 36], p, slit)));
    path += `M${feather([65, 16])}L${feather([112, 49])}Q${feather([92, 27])} ${feather([65, 16])}Z`;
  }
  const wake = [[34, 7, 0.62, 0.03], [74, 54, 0.72, 0.05], [34, 88, 0.52, 0.03]].map(([x, y, length, width]) => {
    const [u, v] = local([x, y]);
    return `M${u + level[0]} ${v + level[1] - width / 2}l${-length * (1 - fold)} ${width / 2}l${length * (1 - fold)} ${width / 2}Z`;
  });
  return { path, tilt, wake };
}
