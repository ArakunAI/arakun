// The frame around the screens, by the width of the window. A phone has the
// list of sessions at the bottom, always there, and every other screen opens
// over it: Back takes that screen away and the list is where it was. A
// tablet has the rail and a desktop the sidebar, with the screen in the pane
// next to it. The pane stays where it is in the tree at both widths, so going
// from one session to the next, or turning a tablet, does not mount the
// frame again.

import { Outlet, useNavigate, useRouterState } from "@tanstack/react-router";
import { useContext, useEffect, useState } from "react";
import { useMe } from "../../../../mobile/src/lib/account";
import { LinkContext, useLink } from "../../../../mobile/src/lib/link";
import { connecting, connectingHint, needsYou } from "../../../../mobile/src/lib/sessions";
import { mode } from "../../../../mobile/src/lib/start";
import { useWidth } from "../../lib/useWidth";
import { SessionList } from "../../routes/list";
import { NoticeBanners } from "../NoticeBanners";
import { SetupCards } from "../SetupCards";
import { Empty, Loading } from "../states";
import { StatusBar } from "../StatusBar";
import { Rail } from "./Rail";
import { Sidebar } from "./Sidebar";
import "./Shell.css";

// Screens with no computer behind them yet: the whole window, at every width.
const ALONE = ["/signin", "/pair", "/moved", "/offline", "/fatal"];
// Where the page is on its way in: the list comes next.
const ON_THE_WAY = [...ALONE, "/", "/computers", "/inbox"];

/**
 * A desktop's pane with no session open: the first session that needs you,
 * else what the list would say, the sidebar being the list here.
 */
function Home() {
  const navigate = useNavigate();
  const first = useLink((s) => s.inbox.find(needsYou)?.id);
  const any = useLink((s) => s.inbox.length > 0);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const me = useMe(mode() === "account");
  const notices = me.data && me.data.screen !== "signin" ? me.data.me?.notices || [] : [];

  useEffect(() => {
    if (first) void navigate({ to: "/s/$session", params: { session: first }, replace: true });
  }, [first, navigate]);

  let body;
  if (any) body = <Empty title="Pick a session on the left." />;
  else if (connected) body = <Empty title="No sessions yet" hint="Start one with New session, or on the computer." />;
  else body = <Loading what={connecting({ pcOffline, host })} hint={connectingHint()} />;
  return (
    <div className="screen">
      <StatusBar />
      <div className="home">
        <NoticeBanners notices={notices} />
        <SetupCards />
        {body}
      </div>
    </div>
  );
}

export function Shell() {
  const width = useWidth();
  const path = useRouterState({ select: (s) => s.location.pathname });
  const link = useContext(LinkContext);
  // A desktop opens what needs you only on the way in. Once the page has been
  // anywhere else, Sessions and Back show the list: else they would land on
  // that session again, and its notices would never show.
  const [arrived, setArrived] = useState(false);
  useEffect(() => {
    if (!ON_THE_WAY.includes(path)) setArrived(true);
  }, [path]);
  // No computer yet (sign-in, pairing, the account's list before a pick):
  // nothing to lay out around the screen.
  if (!link || ALONE.includes(path)) return <Outlet />;

  if (width === "phone") {
    const onList = path === "/inbox";
    return (
      <div className="shell phone">
        <div className="pane base" inert={!onList}>
          <SessionList />
        </div>
        {onList ? null : (
          <div className="pane over">
            <Outlet />
          </div>
        )}
      </div>
    );
  }
  return (
    <div className={`shell ${width}`}>
      {width === "desktop" ? <Sidebar /> : <Rail />}
      <main className="pane">{width === "desktop" && path === "/inbox" && !arrived ? <Home /> : <Outlet />}</main>
    </div>
  );
}
