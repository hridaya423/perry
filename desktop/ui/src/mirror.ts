import type { AppState, NotchCard, ShellEvent, SliceId, Snapshot, StateUpdate } from "./contract.ts";

export class Mirror {
  private applied = new Map<SliceId, number>();

  constructor(public state: AppState, snapshot: Snapshot) {
    for (const value of snapshot.slices) this.write(value);
    for (const id of Object.keys(state) as SliceId[]) this.applied.set(id, snapshot.revision);
  }

  apply(update: StateUpdate): boolean {
    if (update.revision <= (this.applied.get(update.slice) ?? 0)) return false;
    this.applied.set(update.slice, update.revision);
    this.write(update);
    return true;
  }

  private write(value: { slice: SliceId; value: unknown }) {
    (this.state as Record<SliceId, unknown>)[value.slice] = value.value;
  }
}

export function cardAnswers(card: NotchCard): ShellEvent["type"][] {
  switch (card.kind) {
    case "intent_card":
    case "dialog":
    case "task_question":
    case "routine_offer":
    case "background_approval":
      return ["notch_answer"];
    case "activity_strip":
    case "guide_controls":
    case "routine_review":
    case "voice":
      return [];
    default: {
      const unhandled: never = card;
      return unhandled;
    }
  }
}
