// Enter in a message box, where a keyboard with a mouse next to it types.

/** The part of a key press these read; a browser's event has all of it, a phone's only `key`. */
export interface KeyPress {
  key: string;
  shiftKey?: boolean;
  altKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  isComposing?: boolean;
  keyCode?: number;
}

// The key code while an input method composes. Safari ends a word with an
// Enter that has only this to tell it from one that sends.
const COMPOSING = 229;

/** What Enter does in a message box: sends, sends now with Ctrl or ⌘, or null when it is not for sending. */
export function enterMeans(e: KeyPress): "send" | "now" | null {
  if (e.key !== "Enter" || e.shiftKey || e.altKey || e.isComposing || e.keyCode === COMPOSING) return null;
  return e.ctrlKey || e.metaKey ? "now" : "send";
}
