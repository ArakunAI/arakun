import { Navigate } from "@tanstack/react-router";
import { useContext, useSyncExternalStore } from "react";
import { Failed } from "../components/states";
import { clock } from "../../../mobile/src/lib/format";
import { LinkContext } from "../../../mobile/src/lib/link";

const noLink = () => () => {};

/** The computer is not there, with nothing else to show: why, and Try again. Gone once the link is up. */
export function Offline() {
  const link = useContext(LinkContext);
  const s = useSyncExternalStore(link ? link.subscribe : noLink, () => link?.getState() ?? null);
  if (!link || !s || s.connected) return <Navigate to="/inbox" replace />;
  const host = s.host || "the computer";
  return (
    <div className="screen">
      <div className="statusbar" />
      {s.pcOffline ? (
        <Failed title={`Arakun on ${host} is away`} why={`Since ${clock(s.pcOffline)}. What you write waits here and goes out when it is back.`} />
      ) : (
        <Failed title={`Couldn't reach ${host}`} why="What you write waits here and goes out when it is back." onRetry={() => link.retryNow()} />
      )}
    </div>
  );
}
