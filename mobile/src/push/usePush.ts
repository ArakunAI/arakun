// Notices on iOS and Android, for as long as the app's screens are up: a tap
// opens its session, every link to a computer hands it this phone's
// subscription (or takes it back), and signing out forgets the keys.
import { useRouter } from "expo-router";
import { useEffect, useRef } from "react";

import { useAccount } from "../account/AccountProvider";
import type { Link } from "../lib/link";
import { startNotices } from "./notices";
import { forgetPush, linked } from "./register";

export function usePush(link: Link | null): void {
  const router = useRouter();
  const { session, signedIn, demo } = useAccount();
  const current = useRef(link);
  useEffect(() => {
    current.current = link;
  }, [link]);

  useEffect(
    () =>
      startNotices((id) => {
        // The notice may be another computer's: the link says so if it is.
        current.current?.watchNotice(id);
        router.push({ pathname: "/s/[session]", params: { session: id } });
      }),
    [router],
  );

  useEffect(() => {
    if (session && !signedIn) void forgetPush();
  }, [session, signedIn]);

  useEffect(() => {
    if (!link || demo || !session?.signedIn) return;
    const base = session.client.base;
    let told = false;
    const look = () => {
      const me = link.getState().me;
      if (!me || told) return;
      told = true;
      void linked(link, base, !!me.notifying);
    };
    // Each time the link comes back up, the computer reads `/me` again.
    const offEvents = link.subscribeEvents((e) => {
      if (e.type === "linked") told = false;
    });
    const off = link.subscribe(look);
    look();
    return () => {
      off();
      offEvents();
    };
  }, [link, demo, session]);
}
