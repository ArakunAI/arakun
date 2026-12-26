import { useSide } from "../screens/pane";
import { SessionList } from "../screens/SessionList";
import { WideHome } from "../screens/WideHome";

/** The list of sessions; next to the sidebar, which is that list, what needs you or a new session. */
export default function Sessions() {
  return useSide() ? <WideHome /> : <SessionList />;
}
