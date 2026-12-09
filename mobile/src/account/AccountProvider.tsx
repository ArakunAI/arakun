// The account's session for every screen: opened from the Keychain or the
// Keystore when the app starts, and told when a sign-in or sign-out changes it.
import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";

import { AccountClient } from "./client";
import { AccountSession } from "./session";
import { loadPicked } from "./picked";
import { pickedComputerStore, secureSessionStore } from "./store";

export interface Account {
  /** Null while the stored session is still being read. */
  session: AccountSession | null;
  signedIn: boolean;
  /** Looking around with sample sessions, in a development build only. */
  demo: boolean;
  setDemo(on: boolean): void;
  /** Call after a sign-in or sign-out, so screens read the session again. */
  changed(): void;
}

const AccountContext = createContext<Account | null>(null);

export function useAccount(): Account {
  const account = useContext(AccountContext);
  if (!account) throw new Error("useAccount outside AccountProvider");
  return account;
}

// The computer picked last is read with the session, so the first screen already knows both.
const openDefault = async () => {
  const [session] = await Promise.all([AccountSession.open(new AccountClient(), secureSessionStore), loadPicked(pickedComputerStore)]);
  return session;
};

export function AccountProvider({ children, open = openDefault }: { children: ReactNode; open?: () => Promise<AccountSession> }) {
  const [session, setSession] = useState<AccountSession | null>(null);
  // Bumped by `changed`: a sign-in or sign-out happens inside `session`, so this is what re-renders.
  const [, setVersion] = useState(0);
  const [demo, setDemo] = useState(false);
  useEffect(() => {
    let live = true;
    void open().then((s) => live && setSession(s));
    return () => {
      live = false;
    };
  }, [open]);
  const changed = useCallback(() => setVersion((v) => v + 1), []);
  const signedIn = !!session?.signedIn;
  // A new value only when something changed, so a screen's effects that use it do not run again on every render.
  const value = useMemo<Account>(() => ({ session, signedIn, demo, setDemo, changed }), [session, signedIn, demo, changed]);
  return <AccountContext.Provider value={value}>{children}</AccountContext.Provider>;
}
