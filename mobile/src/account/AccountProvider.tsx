// The account's session for every screen: opened from the Keychain or the
// Keystore when the app starts, and told when a sign-in or sign-out changes it.
import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";

import { AccountClient } from "./client";
import { AccountSession } from "./session";
import { loadListPrefs } from "../lib/listPrefs";
import { loadPicked } from "./picked";
import { listPrefsStore, pickedComputerStore, secureSessionStore } from "./store";
import { findWay, retryWay, type Way } from "./way";

export interface Account {
  /** Null while the stored session is still being read. */
  session: AccountSession | null;
  signedIn: boolean;
  /** Looking around with sample sessions, in a development build only. */
  demo: boolean;
  setDemo(on: boolean): void;
  /** Call after a sign-in or sign-out, so screens read the session again. */
  changed(): void;
  /** Which server this is: the account host, or on the web the computer's own and the rest (way.web.ts). Null while asked. */
  way: Way | null;
  /** Asks again which server this is, after it did not answer. */
  retry(): void;
}

const AccountContext = createContext<Account | null>(null);

export function useAccount(): Account {
  const account = useContext(AccountContext);
  if (!account) throw new Error("useAccount outside AccountProvider");
  return account;
}

// The computer picked last is read with the session, so the first screen already knows both.
const openDefault = async () => {
  const [session] = await Promise.all([AccountSession.open(new AccountClient(), secureSessionStore), loadPicked(pickedComputerStore), loadListPrefs(listPrefsStore)]);
  return session;
};

/** Where there is no account to sign in to: the session is none, and nothing is kept. */
const noAccount = () => AccountSession.open(new AccountClient(), { load: async () => null, save: async () => true });

export function AccountProvider({ children, open = openDefault, way: ask = findWay }: { children: ReactNode; open?: () => Promise<AccountSession>; way?: () => Promise<Way> }) {
  const [session, setSession] = useState<AccountSession | null>(null);
  const [way, setWay] = useState<Way | null>(null);
  // Bumped by `retry`: the effect asks again which server this is.
  const [attempt, setAttempt] = useState(0);
  // Bumped by `changed`: a sign-in or sign-out happens inside `session`, so this is what re-renders.
  const [, setVersion] = useState(0);
  const [demo, setDemo] = useState(false);
  useEffect(() => {
    let live = true;
    void (async () => {
      const found = await ask();
      const s = await (found === "account" ? open() : noAccount());
      if (!live) return;
      setSession(s);
      setWay(found);
    })();
    return () => {
      live = false;
    };
  }, [open, ask, attempt]);
  const changed = useCallback(() => setVersion((v) => v + 1), []);
  const retry = useCallback(() => {
    retryWay();
    setAttempt((n) => n + 1);
  }, []);
  const signedIn = !!session?.signedIn;
  // A new value only when something changed, so a screen's effects that use it do not run again on every render.
  const value = useMemo<Account>(() => ({ session, signedIn, demo, setDemo, changed, way, retry }), [session, signedIn, demo, changed, way, retry]);
  return <AccountContext.Provider value={value}>{children}</AccountContext.Provider>;
}
