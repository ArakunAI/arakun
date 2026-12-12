// Notices on iOS and Android, for as long as the app's screens are up: a tap
// opens its session, every link to a computer hands it this phone's
// subscription (or takes it back), and signing out forgets the keys.
import { useRootNavigationState, useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";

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

  // A tap that launched the app comes before the screens are up: it waits for them.
  const [tapped, setTapped] = useState<{ id: string } | null>(null);
  const opened = useRef<{ id: string } | null>(null);
  const ready = !!useRootNavigationState()?.key;

  // An object per tap, so a second tap on the same session opens it again.
  useEffect(() => startNotices((id) => setTapped({ id })), []);

  useEffect(() => {
    if (!tapped || !ready || opened.current === tapped) return;
    opened.current = tapped;
    // The notice may be another computer's: the link says so if it is.
    current.current?.watchNotice(tapped.id);
    router.push({ pathname: "/s/[session]", params: { session: tapped.id } });
  }, [tapped, ready, router]);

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
