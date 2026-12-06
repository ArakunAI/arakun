// The page's screens and the way between them. Hash history: both servers
// serve exact paths only, with no fallback to index.html, so the route lives
// after the `#`. The root asks `whereTo` before each screen, which is where
// `start()` in the old app.js decided what to show.

import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import {
  createHashHistory,
  createRootRouteWithContext,
  createRoute,
  createRouter,
  redirect,
  type Router,
  useRouter,
  useRouterState,
} from "@tanstack/react-router";
import { useEffect } from "react";
import { dropMachine, leaveMachine, pickedMachine, signedOut, useMe } from "../../mobile/src/lib/account";
import { activeLink, subscribeActiveLink } from "../../mobile/src/lib/api";
import { sendAllWaiting } from "../../mobile/src/lib/drafts";
import type { LinkEvent } from "../../mobile/src/lib/link";
import type { ClientMessage } from "../../mobile/src/lib/model";
import { answerForWorker } from "../../mobile/src/lib/reply";
import { mode, setPairMessage, tappedNotice, whereTo } from "../../mobile/src/lib/start";
import { toast } from "../../mobile/src/lib/toast";
import { Toaster } from "./lib/toast";
import { useViewportFit } from "./lib/viewport";
import { Resubscribe } from "./components/Resubscribe";
import { Shell } from "./components/shell/Shell";
import { validateSessionSearch } from "./components/session/sheetNav";
import { Computers } from "./routes/computers";
import { Crashed } from "./routes/crashed";
import { Fatal } from "./routes/fatal";
import { SessionList } from "./routes/list";
import { Moved } from "./routes/moved";
import { NewSession } from "./routes/new";
import { Offline } from "./routes/offline";
import { Pair } from "./routes/pair";
import { SessionScreen } from "./routes/session";
import { Settings } from "./routes/settings";
import { SignIn } from "./routes/signin";
import { Usage } from "./routes/usage";

export interface RouterContext {
  queryClient: QueryClient;
}

// The address of a session before the router: `#s=<id>`.
const OLD_SESSION = /^\/?s=([^/]+)$/;

const rootRoute = createRootRouteWithContext<RouterContext>()({
  beforeLoad: async ({ location, context }) => {
    const old = OLD_SESSION.exec(location.pathname);
    if (old) throw redirect({ to: "/s/$session", params: { session: decodeURIComponent(old[1]) }, replace: true });
    const to = await whereTo(location.pathname, context.queryClient);
    if (to) throw redirect({ to: to as "/", replace: true });
  },
  component: Root,
});

// Written out one by one: a helper would lose each path's type.
const routeTree = rootRoute.addChildren([
  createRoute({ getParentRoute: () => rootRoute, path: "/signin", component: SignIn }),
  createRoute({ getParentRoute: () => rootRoute, path: "/computers", component: Computers }),
  // The one list of sessions. It kept the inbox's address, which
  // notifications and bookmarks open; Sessions, once a tab of its own, is the
  // same list now.
  createRoute({ getParentRoute: () => rootRoute, path: "/inbox", component: SessionList }),
  createRoute({
    getParentRoute: () => rootRoute,
    path: "/sessions",
    beforeLoad: () => {
      throw redirect({ to: "/inbox", replace: true });
    },
  }),
  createRoute({ getParentRoute: () => rootRoute, path: "/s/$session", component: SessionScreen, validateSearch: validateSessionSearch }),
  createRoute({ getParentRoute: () => rootRoute, path: "/new", component: NewSession }),
  createRoute({ getParentRoute: () => rootRoute, path: "/usage", component: Usage }),
  createRoute({ getParentRoute: () => rootRoute, path: "/settings", component: Settings }),
  createRoute({ getParentRoute: () => rootRoute, path: "/pair", component: Pair }),
  createRoute({ getParentRoute: () => rootRoute, path: "/moved", component: Moved }),
  createRoute({ getParentRoute: () => rootRoute, path: "/offline", component: Offline }),
  createRoute({ getParentRoute: () => rootRoute, path: "/fatal", component: Fatal }),
]);

export function createAppRouter(queryClient: QueryClient) {
  // A screen that throws shows Crashed in its place, not a white page.
  return createRouter({ routeTree, history: createHashHistory(), context: { queryClient }, defaultErrorComponent: Crashed });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}

type Go = (to: string, opts?: { replace?: boolean }) => void;

/** What the page does when the link says something the screen must act on. */
export function onLinkEvent(e: LinkEvent, qc: QueryClient, go: Go): void {
  switch (e.type) {
    case "toast":
      return toast(e.text);
    case "session-elsewhere":
      return go("/inbox");
    case "started":
      // The link has opened it. The form's step gives way to the session's:
      // back from it goes where the + was.
      return go(`/s/${encodeURIComponent(e.id)}`, { replace: true });
    case "unpaired":
      // The computer let go of this phone, or never knew it.
      dropMachine();
      setPairMessage(e.message);
      return go("/pair");
    case "closed": {
      if (e.kind === "signed_out") {
        signedOut(qc);
        return go("/signin");
      }
      const name = pickedMachine()?.name || "The computer";
      const said =
        e.kind === "untrusted" ? `${name} did not answer with the key your account has for it. Sign in again in Arakun on that computer.` : e.detail;
      leaveMachine(qc, said);
      return go("/computers");
    }
  }
}

/** Follows the events of whichever link is in use; gives back how to stop. */
export function followLink(qc: QueryClient, go: Go): () => void {
  let off = () => {};
  const attach = () => {
    off();
    const link = activeLink();
    if (!link) {
      off = () => {};
      return;
    }
    const send = (m: ClientMessage) => link.send(m);
    // What was written while the computer was away goes out once it is back.
    if (link.getState().connected) sendAllWaiting(send);
    off = link.subscribeEvents((e) => {
      if (e.type === "linked") sendAllWaiting(send);
      onLinkEvent(e, qc, go);
    });
  };
  const unsubscribe = subscribeActiveLink(attach);
  attach();
  return () => {
    unsubscribe();
    off();
  };
}

function Root() {
  const router = useRouter() as Router<any, any>;
  const qc = useQueryClient();
  const path = useRouterState({ select: (s) => s.location.pathname });
  // The page takes the height the keyboard leaves, on every screen.
  useViewportFit();

  useEffect(() => {
    const go: Go = (to, opts) => void router.navigate({ to, replace: opts?.replace });
    const stop = followLink(qc, go);
    // A tap on a notification while the page is open comes through the worker.
    const sw = "serviceWorker" in navigator ? navigator.serviceWorker : null;
    const onMessage = (ev: MessageEvent) => {
      if (ev.data && ev.data.open) tappedNotice(String(ev.data.open), router.state.location.pathname, qc, go);
      // A button on a notice: answered here, without changing the screen.
      if (ev.data && ev.data.reply) void answerForWorker(ev.data.reply, ev.ports[0]);
    };
    sw?.addEventListener("message", onMessage);
    // A page the worker opened to answer a button waits for this.
    sw?.controller?.postMessage({ ready: true });
    return () => {
      stop();
      sw?.removeEventListener("message", onMessage);
    };
  }, [router, qc]);

  // Signed out anywhere (a sign-out here, an answer saying the session is gone): only sign-in is left.
  const me = useMe(mode() === "account");
  const out = me.data?.screen === "signin";
  useEffect(() => {
    if (out && path !== "/signin") void router.navigate({ to: "/signin" });
  }, [out, path, router]);

  return (
    <>
      <Shell />
      <Resubscribe />
      <Toaster />
    </>
  );
}
