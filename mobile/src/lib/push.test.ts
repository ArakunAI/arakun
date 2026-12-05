/**
 * @jest-environment ./src/lib/page-environment.js
 */
// The browser's push and notification globals.
import * as api from "./api";
import { notifyState, subscribePush } from "./push";
import { stubGlobal, unstubAllGlobals } from "./stub-global";

// "AQID" is the bytes 1, 2, 3 in base64url.
const KEY = "AQID";

function fakePush(existing: unknown = null) {
  const sub = { toJSON: () => ({ endpoint: "https://push.example/1" }) };
  const pushManager = { getSubscription: jest.fn(async () => existing), subscribe: jest.fn(async (_o: PushSubscriptionOptionsInit) => sub) };
  stubGlobal("navigator", { ...navigator, serviceWorker: { ready: Promise.resolve({ pushManager }) } });
  return pushManager;
}

beforeEach(() => {
  jest.spyOn(api, "api").mockResolvedValue(new Response("{}", { status: 200 }));
});
afterEach(() => {
  jest.restoreAllMocks();
  unstubAllGlobals();
});

describe("subscribePush", () => {
  it("subscribes with the computer's key, then posts the subscription to /push", async () => {
    const pm = fakePush();
    await subscribePush(KEY);
    const opts = pm.subscribe.mock.calls[0][0];
    expect(opts.userVisibleOnly).toBe(true);
    expect(Array.from(opts.applicationServerKey as Uint8Array)).toEqual([1, 2, 3]);
    const [path, init] = jest.mocked(api.api).mock.calls[0];
    expect(path).toBe("/push");
    expect(init?.method).toBe("POST");
    expect(JSON.parse(String(init?.body))).toEqual({ subscription: { endpoint: "https://push.example/1" } });
    expect(pm.subscribe.mock.invocationCallOrder[0]).toBeLessThan(jest.mocked(api.api).mock.invocationCallOrder[0]);
  });

  it("drops a subscription made with another computer's key first", async () => {
    const old = { options: { applicationServerKey: new Uint8Array([9]) }, unsubscribe: jest.fn(async () => true) };
    fakePush(old);
    await subscribePush(KEY);
    expect(old.unsubscribe).toHaveBeenCalled();
  });

  it("fails when the computer does not take it", async () => {
    fakePush();
    jest.mocked(api.api).mockResolvedValue(new Response("no", { status: 500 }));
    await expect(subscribePush(KEY)).rejects.toThrow();
  });

  it("fails without a key", async () => {
    fakePush();
    await expect(subscribePush("")).rejects.toThrow();
  });
});

describe("notifyState", () => {
  it("is unsupported where the browser has no push", () => {
    expect(notifyState()).toBe("unsupported");
  });

  it("follows the permission where it has", () => {
    stubGlobal("isSecureContext", true);
    stubGlobal("PushManager", class {});
    stubGlobal("Notification", { permission: "default" });
    expect(notifyState()).toBe("off");
    stubGlobal("Notification", { permission: "granted" });
    expect(notifyState()).toBe("on");
    stubGlobal("Notification", { permission: "denied" });
    expect(notifyState()).toBe("denied");
  });
});
