// The link every screen reads: to the computer picked, through the relay,
// while signed in; on the web served by the computer itself, to that
// computer, once paired. Made-up sessions in demo mode. What ends a link for
// good is acted on here: a session the account no longer takes signs this
// phone out, a computer that will not have it is unpicked, and the computer's
// own server that let go of this browser sends it to pairing.
import { useEffect, useMemo, useSyncExternalStore } from "react";

import { setActiveLink } from "../lib/api";
import { createLink, type Link } from "../lib/link";
import { setPairMessage } from "../lib/start";
import { liveSignedOut } from "../live/start";
import { demoLink } from "../screens/demo";
import { toast } from "../ui";
import { watchSignedOut } from "../watch/start";
import { widgetsSignedOut } from "../widgets/start";
import { useAccount } from "./AccountProvider";
import { setPaired, usePaired } from "./paired";
import { pick, usePicked } from "./picked";
import { closeAll, holdLink, peekLink, releaseLink, subscribePool } from "./pool";

export function useComputerLink(): Link | null {
  const { session, signedIn, demo, changed, way } = useAccount();
  const computer = usePicked();
  const paired = usePaired();
  const local = way === "local" && !demo;
  const own = useMemo(() => (local && paired ? createLink({ mode: "local" }) : null), [local, paired]);
  useEffect(() => {
    if (!own) return;
    setActiveLink(own);
    const off = own.subscribeEvents((e) => {
      if (e.type === "toast") toast(e.text);
      if (e.type !== "unpaired") return;
      setPairMessage(e.message);
      setPaired(false);
    });
    return () => {
      off();
      own.close();
      setActiveLink(null);
    };
  }, [own]);
  const made = demo;
  // Holds its sessions in memory and reaches nothing: no need to close it.
  const held = useMemo(() => (made ? demoLink() : null), [made]);
  // Read from the pool as it renders: a computer picked from the list of
  // all of them has its link up already, and the screens get it at once.
  const label = !made && signedIn && computer ? computer.label : null;
  const link = useSyncExternalStore(subscribePool, () => (label ? peekLink(label) : null));

  // Signed out, the computer goes with the session, and every link with it;
  // the watch, the widgets and the Live Activity forget what they showed.
  useEffect(() => {
    if (session && !signedIn) {
      pick(null);
      closeAll();
      watchSignedOut();
      widgetsSignedOut();
      liveSignedOut();
    }
  }, [session, signedIn]);

  useEffect(() => {
    if (made || !session || !signedIn || !computer) return;
    const l = holdLink(computer, session);
    setActiveLink(l);
    const off = l.subscribeEvents((e) => {
      if (e.type === "toast") toast(e.text);
      if (e.type !== "closed") return;
      if (e.kind === "signed_out") {
        // The relay's word alone never ends a session: the account says.
        void session.stillStands().then((r) => {
          if (r === "over") changed();
          else toast("The relay did not take the sign-in. Tap Reconnect to try again.");
        });
        return;
      }
      // Refused or not the computer expected: say why, and back to the list.
      toast(e.detail);
      pick(null);
    });
    return () => {
      off();
      releaseLink(computer.label);
      setActiveLink(null);
    };
  }, [made, session, signedIn, computer, changed]);

  if (local) return own;
  return made ? held : link;
}
