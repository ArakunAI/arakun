// The native app's socket to the relay: where it goes, and that the session
// goes in its header to the account host only. The address and the header
// are the iOS app's (RelayLink.socketRequest).
import { AppState } from "react-native";

import { SessionToken } from "./client";
import { appVisibility, dialWith, socketAddress } from "./relay";

const label = "abcdefgh234567ab";
const page = "0123456789abcdef01234567";
const token = new SessionToken("s3cret-session");

describe("the socket's address", () => {
  it("is the computer's on the account host, with this app's name to the relay and no session", () => {
    expect(socketAddress("https://app.arakun.ai", label, page)).toBe(`wss://app.arakun.ai/machines/${label}/ws?page=${page}`);
    // A relay run by hand.
    expect(socketAddress("http://localhost:8787", label, page)).toBe(`ws://localhost:8787/machines/${label}/ws?page=${page}`);
  });

  it("is none where the session may not go, or for a label that could reach another route", () => {
    expect(socketAddress("http://app.arakun.ai", label, page)).toBeNull();
    expect(socketAddress("https://user@app.arakun.ai", label, page)).toBeNull();
    for (const bad of ["../me/aaaaaaaaaa", "ABCDEFGH234567AB", "short"]) expect(socketAddress("https://app.arakun.ai", bad, page)).toBeNull();
    expect(socketAddress("https://app.arakun.ai", label, "x&y=1")).toBeNull();
  });
});

describe("dialing the relay", () => {
  it("sends the session in the Authorization header", () => {
    const Socket = jest.fn();
    dialWith("https://app.arakun.ai", () => token, Socket as never)(label, page);
    expect(Socket).toHaveBeenCalledWith(`wss://app.arakun.ai/machines/${label}/ws?page=${page}`, undefined, { headers: { Authorization: "Bearer s3cret-session" } });
  });

  it("with no session, dials nothing and closes as a refused session would", async () => {
    jest.useFakeTimers();
    const Socket = jest.fn();
    const ws = dialWith("https://app.arakun.ai", () => null, Socket as never)(label, page);
    const onclose = jest.fn();
    ws.onclose = onclose;
    jest.runAllTimers();
    expect(Socket).not.toHaveBeenCalled();
    expect(onclose).toHaveBeenCalledWith(expect.objectContaining({ code: 4401 }));
    jest.useRealTimers();
  });
});

describe("whether the app is on screen", () => {
  it("follows the app's state, and says only when it changes", () => {
    let heard: ((s: string) => void) | undefined;
    const remove = jest.fn();
    jest.spyOn(AppState, "addEventListener").mockImplementation((_, fn) => {
      heard = fn as (s: string) => void;
      return { remove } as never;
    });
    Object.defineProperty(AppState, "currentState", { value: "active", configurable: true });
    expect(appVisibility.visible()).toBe(true);
    const changed = jest.fn();
    const stop = appVisibility.watch(changed, () => {});
    heard!("inactive");
    heard!("background");
    heard!("active");
    expect(changed.mock.calls).toEqual([[false], [true]]);
    stop();
    expect(remove).toHaveBeenCalled();
  });
});
