// An old page address in the bar becomes its path before the router reads it.
import { pathOfOldAddress } from "./addresses";

export function followOldAddress(): void {
  const to = pathOfOldAddress(location.hash);
  if (to && location.pathname === "/") history.replaceState(null, "", to + (to.includes("?") ? "" : location.search));
}
