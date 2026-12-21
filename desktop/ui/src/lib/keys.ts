type Pressed = Pick<KeyboardEvent, "key" | "shiftKey" | "repeat" | "isComposing" | "keyCode">;

/** Enter that means "do it": not a new line, not an input method confirming its text (key code 229 in WebView2), not a held key. */
export const isSubmit = (event: Pressed): boolean =>
  event.key === "Enter" && !event.shiftKey && !event.repeat && !event.isComposing && event.keyCode !== 229;

/** Enter on a focused button or link presses that control, so a card's default action must leave it alone. */
export const onControl = (target: EventTarget | null): boolean =>
  !!(target as Element | null)?.closest?.("button, a[href], summary, select, [role=button]");
