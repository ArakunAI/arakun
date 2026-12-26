// The keys of a browser with a mouse. On iOS and Android the return key adds a
// line, and no screen has a shortcut: keys.web.ts has those.
import type { RefObject } from "react";
import type { TextInputInstance } from "react-native";

/** What the search box shows as its shortcut; nothing where it has none. */
export const SEARCH_KEY: string = "";

/** Ctrl or ⌘+K puts the cursor in `box`. */
export function useSearchKey(_box: RefObject<TextInputInstance | null>): void {}

/** Moves the focus `by` buttons inside `list`, or to its first one from outside it. False when there is none that way. */
export function moveFocus(_list: unknown, _by: 1 | -1): boolean {
  return false;
}
