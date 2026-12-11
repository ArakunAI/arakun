import { hasArrived, useWide, WideHome } from "../screens/Sidebar";
import { SessionList } from "../screens/SessionList";

/** The list of sessions; on a wide window, the way in opens what needs you first. */
export default function Sessions() {
  const wide = useWide();
  return wide && !hasArrived() ? <WideHome /> : <SessionList />;
}
