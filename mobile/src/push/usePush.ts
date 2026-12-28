// Notices on iOS and Android, for as long as the app's screens are up: a tap
// opens its session, environment or automation, every link to a computer hands it this phone's
// subscription (or takes it back), the account host gets it too, and signing out forgets the keys.
import { useRootNavigationState, useRouter } from "expo-router";
import { useEffect, useRef, useState } from "react";

import { useAccount } from "../account/AccountProvider";
import type { Link } from "../lib/link";
import { automationRoute } from "../lib/automations";
import { type NoticeData, startNotices } from "./notices";
import { followAccount, forgetPush, linked } from "./register";

export function usePush(link: Link | null): void {
  const router = useRouter();
  const { session, signedIn, demo } = useAccount();
  const current = useRef(link);
  useEffect(() => {
    current.current = link;
  }, [link]);

  // A tap that launched the app comes before the screens are up: it waits for them.
  const [tapped, setTapped] = useState<NoticeData | null>(null);
  const opened = useRef<NoticeData | null>(null);
  const ready = !!useRootNavigationState()?.key;

  // An object per tap, so a second tap on the same session opens it again.
  useEffect(() => startNotices((to) => setTapped({ ...to })), []);

  useEffect(() => {
    if (!tapped || !ready || opened.current === tapped) return;
    opened.current = tapped;
    if (tapped.environment) return router.push({ pathname: "/computers/[label]", params: { label: tapped.environment } });
    if (tapped.automation) return router.push(automationRoute(tapped.automation, tapped.computer));
    // The notice may be another computer's: the link says so if it is.
    current.current?.watchNotice(tapped.session);
    router.push({ pathname: "/s/[session]", params: { session: tapped.session } });
  }, [tapped, ready, router]);

  useEffect(() => {
    if (session && !signedIn) void forgetPush();
    if (session && signedIn) void followAccount(session);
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
