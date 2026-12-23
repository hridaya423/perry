export function greeting(name: string, now = new Date()): string {
  const hour = now.getHours();
  const daypart = hour >= 5 && hour < 12 ? "Morning" : hour >= 12 && hour < 17 ? "Afternoon" : "Evening";
  const first = name.trim().split(/\s+/)[0] ?? "";
  return first ? `${daypart}, ${first}.` : `${daypart}.`;
}
