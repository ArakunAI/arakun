// The link every screen reads on the native app: to the computer picked,
// while signed in, and what ends it for good.
import { act, render } from "@testing-library/react-native";
import { useEffect } from "react";
import { Platform, Text } from "react-native";

import { activeLink } from "../lib/api";
import type { Link } from "../lib/link";
import type { HeldLink } from "../screens/demo";
import { testAccount, type Answers } from "../screens/test-account";
import { lastToast } from "../ui";
import { useAccount } from "./AccountProvider";
import { ACCOUNT_HOST } from "./host";
import { pick, pickedComputer } from "./picked";
import { closeAll, LINGER_MS } from "./pool";
import { useComputerLink } from "./useComputerLink";

const mockMade: { computer: { label: string }; base: string; link: HeldLink & { closed?: boolean } }[] = [];
jest.mock("./relay", () => ({
  relayLink: (computer: { label: string }, base: string) => {
    const link = (jest.requireActual("../screens/demo") as typeof import("../screens/demo")).heldLink() as HeldLink & { closed?: boolean };
    link.close = () => {
      link.closed = true;
    };
    mockMade.push({ computer, base, link });
    return link;
  },
}));

const studio = { label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA" };
/** What the hook gave at the last render. */
const probe: { link: Link | null; signedIn: boolean } = { link: null, signedIn: false };

function Probe() {
  const link = useComputerLink();
  const { signedIn } = useAccount();
  useEffect(() => {
    probe.link = link;
    probe.signedIn = signedIn;
  });
  return <Text>probe</Text>;
}

async function settle() {
  for (let i = 0; i < 10; i++) await act(async () => {});
}

async function show(answers: Answers = {}, kept: string | null = "kept") {
  const account = testAccount(answers, kept);
  const view = await render(
    <account.Provider>
      <Probe />
    </account.Provider>,
  );
  await settle();
  return { ...account, view };
}

beforeEach(() => {
  closeAll();
  mockMade.length = 0;
  probe.link = null;
  pick(null);
  Platform.OS = "ios";
});

describe("the computer's link", () => {
  it("is none until a computer is picked, then the one to it, which every request uses", async () => {
    await show();
    expect(probe.link).toBeNull();
    await act(async () => pick(studio));
    expect(mockMade.map((m) => [m.computer.label, m.base])).toEqual([[studio.label, ACCOUNT_HOST]]);
    expect(probe.link).toBe(mockMade[0].link);
    expect(activeLink()).toBe(mockMade[0].link);
  });

  it("closes a moment after another computer is picked, or when it is no longer needed", async () => {
    pick(studio);
    const { view } = await show();
    jest.useFakeTimers();
    try {
      await act(async () => pick({ ...studio, label: "bbbbbbbbbbbbbbbb" }));
      expect(probe.link).toBe(mockMade[1].link);
      // Kept a moment, in case it is wanted again at once.
      expect(mockMade[0].link.closed).toBeUndefined();
      await act(async () => jest.advanceTimersByTime(LINGER_MS));
      expect(mockMade[0].link.closed).toBe(true);
      await view.unmount();
      expect(activeLink()).toBeNull();
      await act(async () => jest.advanceTimersByTime(LINGER_MS));
      expect(mockMade[1].link.closed).toBe(true);
    } finally {
      jest.useRealTimers();
    }
  });

  it("is the same link again when its computer is picked again within that moment", async () => {
    pick(studio);
    await show();
    await act(async () => pick({ ...studio, label: "bbbbbbbbbbbbbbbb" }));
    await act(async () => pick(studio));
    expect(mockMade).toHaveLength(2);
    expect(probe.link).toBe(mockMade[0].link);
  });

  it("is none signed out, and the computer goes with the session", async () => {
    pick(studio);
    await show({}, null);
    expect(probe.link).toBeNull();
    expect(pickedComputer()).toBeNull();
  });

  it("signs this phone out when the relay turned the session down and the account agrees", async () => {
    pick(studio);
    const { store } = await show({ "/me": [401, ""] });
    await act(async () => mockMade[0].link.emit({ type: "closed", kind: "signed_out", detail: "" }));
    await settle();
    expect(store.value).toBeNull();
    expect(probe.signedIn).toBe(false);
  });

  it("keeps the session when the account still takes it", async () => {
    pick(studio);
    const { store } = await show({ "/me": [200, JSON.stringify({ login: "octo" })] });
    await act(async () => mockMade[0].link.emit({ type: "closed", kind: "signed_out", detail: "" }));
    await settle();
    expect(store.value).toBe("kept");
    expect(lastToast()).toBe("The relay did not take the sign-in. Tap Reconnect to try again.");
  });

  it("says why a computer would not have this phone, and goes back to the list", async () => {
    pick(studio);
    await show();
    await act(async () => mockMade[0].link.emit({ type: "closed", kind: "refused", detail: "That computer is signed in to another GitHub account." }));
    expect(lastToast()).toBe("That computer is signed in to another GitHub account.");
    expect(pickedComputer()).toBeNull();
    expect(probe.link).toBeNull();
  });

  it("shows what the link says as a toast", async () => {
    pick(studio);
    await show();
    await act(async () => mockMade[0].link.emit({ type: "toast", text: "The relay is busy (frames). Trying again in a moment." }));
    expect(lastToast()).toBe("The relay is busy (frames). Trying again in a moment.");
  });
});
