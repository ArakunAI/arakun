// An old page address in the bar becomes its path. Loaded by index.ts before
// expo-router, which reads the address once as it starts and writes it back.
import { pathOfOldAddress } from "./addresses";

const to = pathOfOldAddress(location.hash);
if (to && location.pathname === "/") history.replaceState(null, "", to + (to.includes("?") ? "" : location.search));
