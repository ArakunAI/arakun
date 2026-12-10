// The page's way in: GitHub's sign-in on the account host, or a code mailed
// to the address. The host sets the session as an HttpOnly cookie, which this
// script never sees, so a sign-in ends by loading the page again, and the
// session store (store.web.ts) finds it then. GitHub's device flow, the
// native app's, would hand the page a token it has nowhere safe to keep.
import { useCallback, useRef, useState } from "react";

import { deviceName } from "../lib/pair";
import type { Clock } from "./client";
import type { AccountSession } from "./session";
import type { Step } from "./useSignIn";

export type { Step } from "./useSignIn";

/** What the session is on, as the list of signed-in devices names it. */
export function device(): { name: string; kind: string } {
  return { name: deviceName(), kind: "web" };
}

/** GitHub's sign-in comes back to `/?sign_in=failed` when it did not work; the address keeps only the page. */
function takeSignInFailed(): string {
  const q = new URLSearchParams(location.search);
  if (!q.has("sign_in")) return "";
  const failed = q.get("sign_in") === "failed";
  q.delete("sign_in");
  const rest = q.toString();
  history.replaceState(null, "", location.pathname + (rest ? `?${rest}` : "") + location.hash);
  return failed ? "Sign-in with GitHub did not work. Try again." : "";
}

/** What the account host's answer says went wrong, or `fallback`. */
async function failure(res: Response, fallback: string): Promise<string> {
  try {
    const body = (await res.json()) as { error?: unknown };
    if (typeof body.error === "string" && body.error) return body.error.charAt(0).toUpperCase() + body.error.slice(1) + ".";
  } catch {
    // Not JSON: a proxy's page, say.
  }
  return fallback;
}

/** Loads the page again, now with the session cookie. */
const reload = () => location.replace("/");

/**
 * The steps of signing in, with the native hook's shape. `done` is not called:
 * the page loads again instead. `clock` is unused here.
 */
export function useSignIn(session: AccountSession, _done: () => void, _clock?: (cancelled: () => boolean) => Clock) {
  const [step, setStep] = useState<Step>({ k: "idle" });
  const [error, setError] = useState(takeSignInFailed);
  const run = useRef(0);
  const unreachable = `Could not reach ${location.host}. Try again.`;

  const github = useCallback(async () => {
    setError("");
    setStep({ k: "asking" });
    location.assign("/auth/github/start");
  }, []);

  const cancel = useCallback(() => {
    run.current++;
    setError("");
    setStep({ k: "idle" });
  }, []);

  const mail = useCallback(
    async (address: string) => {
      const to = address.trim();
      if (!to) return;
      const mine = ++run.current;
      setError("");
      setStep({ k: "mailing", address: to });
      try {
        await session.client.sendEmailCode(to);
        if (run.current === mine) setStep({ k: "mailed", address: to, busy: false });
      } catch (e) {
        if (run.current !== mine) return;
        setError(e instanceof Error ? e.message : String(e));
        setStep({ k: "idle" });
      }
    },
    [session],
  );

  const verify = useCallback(
    async (code: string) => {
      if (step.k !== "mailed" || step.busy) return;
      const { address } = step;
      const mine = ++run.current;
      setError("");
      setStep({ k: "mailed", address, busy: true });
      let said = unreachable;
      try {
        const res = await fetch("/auth/email/web", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          credentials: "same-origin",
          body: JSON.stringify({ email: address, code: code.replace(/\s/g, "") }),
        });
        if (res.ok) return reload();
        said = await failure(res, "Could not sign in. Try again.");
      } catch {
        // Said as unreachable.
      }
      if (run.current !== mine) return;
      setError(said);
      setStep({ k: "mailed", address, busy: false });
    },
    [step, unreachable],
  );

  return { step, error, github, cancel, mail, verify };
}
