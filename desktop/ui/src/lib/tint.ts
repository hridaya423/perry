export const tints = ["var(--tint-blue)", "var(--tint-peach)", "var(--tint-lilac)", "var(--tint-pink)", "var(--tint-teal)"];

export function helperTint(id: string): string {
  let hash = 0;
  for (const scalar of id) hash = (hash * 31 + scalar.codePointAt(0)!) & 0xffff;
  return tints[hash % tints.length];
}

export function tierColor(tier: string | null): string {
  switch (tier) {
    case "green":
      return "var(--success)";
    case "yellow":
      return "var(--caution)";
    case "red":
      return "var(--danger)";
    case "orange":
      return "var(--accent)";
    default:
      return "var(--text-secondary)";
  }
}

export function riskLabel(tier: string): string {
  return { green: "Reads only", yellow: "Small change", orange: "Bigger change", red: "High stakes" }[tier] ?? tier;
}
