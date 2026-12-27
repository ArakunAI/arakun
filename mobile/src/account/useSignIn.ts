// The sign-in screen's steps: GitHub's device flow,
// or a code mailed to the address. The session is kept by AccountSession;
// this only says where the person is and what went wrong.
import Constants from "expo-constants";
import { useCallback, useRef, useState } from "react";
import { Platform } from "react-native";

import { onTestDevice } from "../../modules/testlab";
import { AccountError, type Clock, type DeviceCode } from "./client";
import type { AccountSession } from "./session";

export type Step =
  | { k: "idle" }
  | { k: "asking" }
  | { k: "code"; code: DeviceCode }
  | { k: "finishing" }
  | { k: "mailing"; address: string }
  | { k: "mailed"; address: string; busy: boolean };

/** What the session is on, for the list of signed-in devices. */
export function device(): { name: string; kind: string } {
  return { name: Constants.deviceName ?? "", kind: Platform.OS === "android" ? "android" : "ios" };
}

const realClock = (cancelled: () => boolean): Clock => ({
  sleep: (s) => new Promise((done) => setTimeout(done, s * 1000)),
  now: () => Date.now() / 1000,
  cancelled,
});

/**
 * The steps of signing in. `done` runs once the session is kept. `clock` is
 * the real one in the app; tests pass their own.
 */
export function useSignIn(session: AccountSession, done: () => void, clock: (cancelled: () => boolean) => Clock = realClock) {
  const [step, setStep] = useState<Step>({ k: "idle" });
  const [error, setError] = useState("");
  // Each start gets a number; an answer to an older one (cancelled, say) is dropped.
  const run = useRef(0);

  const fail = useCallback((e: unknown, back: Step) => {
    if (e instanceof AccountError && e.kind === "cancelled") return;
    setError(e instanceof Error ? e.message : String(e));
    setStep(back);
  }, []);

  const github = useCallback(async () => {
    const mine = ++run.current;
    const live = () => run.current === mine;
    setError("");
    setStep({ k: "asking" });
    try {
      const client = session.client;
      const id = await client.clientId();
      const code = await client.startDeviceFlow(id);
      if (!live()) return;
      setStep({ k: "code", code });
      const token = await client.waitForToken(id, code, clock(() => !live()));
      if (!live()) return;
      setStep({ k: "finishing" });
      const { name, kind } = device();
      await session.signInWithGitHub(token, name, kind);
      if (live()) done();
    } catch (e) {
      if (live()) fail(e, { k: "idle" });
    }
  }, [session, done, clock, fail]);

  const cancel = useCallback(() => {
    run.current++;
    setError("");
    setStep({ k: "idle" });
  }, []);

  const mail = useCallback(
    async (address: string) => {
      const to = address.trim();
      if (!to) return;
      // Google Play's robot presses the button after each release, and the
      // codes reach whoever owns the address it typed.
      if (onTestDevice()) {
        setError("This is a Google test device, so no code was sent.");
        return;
      }
      const mine = ++run.current;
      setError("");
      setStep({ k: "mailing", address: to });
      try {
        await session.client.sendEmailCode(to);
        if (run.current === mine) setStep({ k: "mailed", address: to, busy: false });
      } catch (e) {
        if (run.current === mine) fail(e, { k: "idle" });
      }
    },
    [session, fail],
  );

  const verify = useCallback(
    async (code: string) => {
      if (step.k !== "mailed" || step.busy) return;
      const { address } = step;
      const mine = ++run.current;
      setError("");
      setStep({ k: "mailed", address, busy: true });
      try {
        const { name, kind } = device();
        await session.signInWithEmail(address, code, name, kind);
        if (run.current === mine) done();
      } catch (e) {
        if (run.current === mine) fail(e, { k: "mailed", address, busy: false });
      }
    },
    [step, session, done, fail],
  );

  return { step, error, github, cancel, mail, verify };
}
