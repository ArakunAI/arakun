import type { KeyboardEvent } from "react";

/**
 * The arrow keys, Home and End move the focus between the `menuitem`s in
 * `box`, round from the last to the first. Says whether the key moved it.
 */
export function moveInMenu(e: KeyboardEvent, box: HTMLElement | null): boolean {
  const all = [...(box?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
  const at = all.indexOf(document.activeElement as HTMLElement);
  let next = -1;
  if (e.key === "ArrowDown") next = (at + 1) % all.length;
  else if (e.key === "ArrowUp") next = (at - 1 + all.length) % all.length;
  else if (e.key === "Home") next = 0;
  else if (e.key === "End") next = all.length - 1;
  if (next < 0 || !all.length) return false;
  e.preventDefault();
  all[next].focus();
  return true;
}
