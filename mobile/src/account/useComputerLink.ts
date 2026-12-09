// The link every screen reads: to the computer picked, through the relay,
// while signed in. Made-up sessions in demo mode, and on the web build until
// it takes the page's place (ARAKUN-1047). What ends a link for good is
// acted on here: a session the account no longer takes signs this phone
// out, a computer that will not have it is unpicked.
import { useEffect, useMemo, useSyncExternalStore } from "react";
import { Platform } from "react-native";

import { setActiveLink } from "../lib/api";
import type { Link } from "../lib/link";
import { demoLink } from "../screens/demo";
import { toast } from "../ui";
import { useAccount } from "./AccountProvider";
import { pick, usePicked } from "./picked";
import { closeAll, holdLink, peekLink, releaseLink, subscribePool } from "./pool";

export function useComputerLink(): Link | null {
  const { session, signedIn, demo, changed } = useAccount();
  const computer = usePicked();
  const made = demo || Platform.OS === "web";
  // Holds its sessions in memory and reaches nothing: no need to close it.
  const held = useMemo(() => (made ? demoLink() : null), [made]);
  // Read from the pool as it renders: a computer picked from the list of
  // all of them has its link up already, and the screens get it at once.
  const label = !made && signedIn && computer ? computer.label : null;
  const link = useSyncExternalStore(subscribePool, () => (label ? peekLink(label) : null));

  // Signed out, the computer goes with the session, and every link with it.
  useEffect(() => {
    if (session && !signedIn) {
      pick(null);
      closeAll();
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

  return made ? held : link;
}
