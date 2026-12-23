// One account call for a screen, with the session: read when the screen
// shows, again on `retry`, and dropped when the account has signed this
// device out.
import { useCallback, useEffect, useState } from "react";
import { Platform } from "react-native";

import { ask } from "../ui";
import { useAccount } from "./AccountProvider";
import { AccountError, type AccountClient, type SessionToken } from "./client";

export type Answer<T> = { k: "loading" } | { k: "done"; value: T } | { k: "blocked"; why: string } | { k: "failed"; why: string };

/** `ask` must keep its identity between renders: a function at the top of a module, or one from `useCallback`. */
export function useAccountCall<T>(ask: (client: AccountClient, token: SessionToken) => Promise<T>): { answer: Answer<T>; retry: () => void; refresh: () => void } {
  const { session, changed } = useAccount();
  const [answer, setAnswer] = useState<Answer<T>>({ k: "loading" });
  // Each retry is a new attempt; the effect asks again for it.
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!session?.signedIn) return;
    // An answer that comes after the screen has gone, or after a newer attempt, is dropped.
    let live = true;
    (async () => {
      try {
        const value = await session.call(ask);
        if (live) setAnswer({ k: "done", value });
      } catch (e) {
        if (!live) return;
        if (e instanceof AccountError && e.kind === "signedOut") return changed();
        if (e instanceof AccountError && e.kind === "blocked") return setAnswer({ k: "blocked", why: e.message });
        setAnswer({ k: "failed", why: e instanceof Error ? e.message : String(e) });
      }
    })();
    return () => {
      live = false;
    };
  }, [session, changed, ask, attempt]);
  const retry = useCallback(() => {
    setAnswer({ k: "loading" });
    setAttempt((n) => n + 1);
  }, []);
  // Asks again and keeps what is shown until the answer comes.
  const refresh = useCallback(() => setAttempt((n) => n + 1), []);
  return { answer, retry, refresh };
}

/** Sign out, from any screen: asks first, then forgets the session here and ends it on the server. */
export function useAskSignOut(): () => void {
  const { session, changed } = useAccount();
  return useCallback(
    () =>
      ask(`Sign out of this ${Platform.OS === "web" ? "browser" : "phone"}?`, "You can sign in again at any time.", [
        { text: "Cancel", style: "cancel" },
        {
          text: "Sign out",
          style: "destructive",
          onPress: () => {
            void session?.signOut();
            changed();
          },
        },
      ]),
    [session, changed],
  );
}
