import * as Notifications from "expo-notifications";

import { noticeWantStore } from "../account/store";
import { AccountClient } from "../account/client";
import { AccountSession } from "../account/session";
import type { Link } from "../lib/link";
import { channelOf, endpoint, followAccount, forgetPush, linked, turnOff, turnOn } from "./register";

const mockKeys = { p256dh: "BCVx", auth: "BTBZ" };
const mockForget = jest.fn();
jest.mock("../../modules/push", () => ({ ArakunPush: { keys: () => mockKeys, forget: () => mockForget() } }));

let mockWanted: string | null = null;
jest.mock("../account/store", () => ({
  noticeWantStore: {
    load: jest.fn(async () => mockWanted),
    save: jest.fn(async (v: string | null) => {
      mockWanted = v;
      return true;
    }),
  },
}));

function fakeLink(ok = true) {
  const posts: unknown[] = [];
  const link = {
    fetch: jest.fn(async (path: string, init: RequestInit) => {
      posts.push({ path, body: JSON.parse(String(init.body)) });
      return { ok } as Response;
    }),
  } as unknown as Link;
  return { link, posts };
}

const N = Notifications as jest.Mocked<typeof Notifications>;

beforeEach(() => {
  mockWanted = null;
  jest.clearAllMocks();
});

describe("where the account host takes notices", () => {
  it("names the APNs token in hex, from the sandbox for a development build", () => {
    expect(endpoint("https://app.arakun.ai", { type: "ios", data: "00AB10ff" }, false)).toBe("https://app.arakun.ai/push/v1/apns/00ab10ff");
    expect(endpoint("https://app.arakun.ai/", { type: "ios", data: "00ab" }, true)).toBe("https://app.arakun.ai/push/v1/apns-sandbox/00ab");
  });

  it("has a route of its own for a Live Activity's token", () => {
    expect(endpoint("https://app.arakun.ai", { type: "live", data: "00AB" }, false)).toBe("https://app.arakun.ai/push/v1/apns-live/00ab");
    expect(endpoint("https://app.arakun.ai", { type: "live", data: "00ab" }, true)).toBe("https://app.arakun.ai/push/v1/apns-live-sandbox/00ab");
  });

  it("names the FCM token as one path part", () => {
    expect(endpoint("https://app.arakun.ai", { type: "android", data: "a:b/c" }, true)).toBe("https://app.arakun.ai/push/v1/fcm/a%3Ab%2Fc");
  });

  it("is none over http, without a token, or for the page", () => {
    expect(endpoint("http://localhost:8787", { type: "ios", data: "00" }, true)).toBeNull();
    expect(endpoint("https://app.arakun.ai", { type: "ios", data: "" }, false)).toBeNull();
    expect(endpoint("https://app.arakun.ai", { type: "web", data: "x" }, false)).toBeNull();
  });
});

describe("turning notices on and off", () => {
  it("asks the system, then hands the computer this phone's subscription", async () => {
    const { link, posts } = fakeLink();
    expect(await turnOn(link, "https://app.arakun.ai")).toBe("on");
    expect(posts).toEqual([{ path: "/push", body: { subscription: { endpoint: "https://app.arakun.ai/push/v1/apns-sandbox/00ab", keys: mockKeys } } }]);
    expect(mockWanted).toBe("1");
  });

  it("sends nothing when the person says no", async () => {
    N.requestPermissionsAsync.mockResolvedValueOnce({ granted: false, canAskAgain: false } as never);
    const { link, posts } = fakeLink();
    expect(await turnOn(link, "https://app.arakun.ai")).toBe("denied");
    expect(posts).toEqual([]);
    expect(mockWanted).toBeNull();
  });

  it("says so when the build has no push token to give", async () => {
    N.getDevicePushTokenAsync.mockRejectedValueOnce(new Error("no Firebase"));
    const { link, posts } = fakeLink();
    expect(await turnOn(link, "https://app.arakun.ai")).toBe("unavailable");
    expect(posts).toEqual([]);
  });

  it("tells the computer to stop", async () => {
    mockWanted = "1";
    const { link, posts } = fakeLink();
    expect(await turnOff(link)).toBe(true);
    expect(posts).toEqual([{ path: "/push", body: { subscription: null } }]);
    expect(mockWanted).toBeNull();
  });
});

describe("the account host's own notices", () => {
  const account = async () => {
    const asked: { method: string; path: string; body?: unknown }[] = [];
    const client = new AccountClient("https://app.arakun.ai", async (r) => {
      asked.push({ method: r.method, path: new URL(r.url).pathname, ...(r.body ? { body: JSON.parse(r.body) } : {}) });
      return { status: 204, text: "" };
    });
    return { asked, session: await AccountSession.open(client, { load: async () => "kept", save: async () => true }) };
  };

  it("come here while the person wants notices and the system allows them", async () => {
    const { asked, session } = await account();
    mockWanted = "1";
    N.getPermissionsAsync.mockResolvedValueOnce({ granted: true, canAskAgain: true } as never);
    await followAccount(session);
    expect(asked).toEqual([{ method: "PUT", path: "/push/subscription", body: { endpoint: "https://app.arakun.ai/push/v1/apns-sandbox/00ab", keys: mockKeys, kinds: ["keychain"] } }]);
  });

  it("stop once they don't", async () => {
    const { asked, session } = await account();
    await followAccount(session);
    expect(asked).toEqual([{ method: "DELETE", path: "/push/subscription" }]);
  });

  it("have a channel of their own", () => {
    expect(["input", "error", "keychain", "done", "later"].map(channelOf)).toEqual(["input", "error", "keychain", "done", "done"]);
  });
});

describe("a link coming up", () => {
  it("hands the subscription to the computer while the person wants notices", async () => {
    mockWanted = "1";
    N.getPermissionsAsync.mockResolvedValueOnce({ granted: true, canAskAgain: true } as never);
    const { link, posts } = fakeLink();
    await linked(link, "https://app.arakun.ai", false);
    expect(posts).toHaveLength(1);
  });

  it("takes it back from a computer that still sends, once the person turned them off", async () => {
    const { link, posts } = fakeLink();
    await linked(link, "https://app.arakun.ai", true);
    expect(posts).toEqual([{ path: "/push", body: { subscription: null } }]);
    await linked(link, "https://app.arakun.ai", false);
    expect(posts).toHaveLength(1);
  });

  it("forgets the keys and the choice on sign-out", async () => {
    mockWanted = "1";
    await forgetPush();
    expect(mockWanted).toBeNull();
    expect(mockForget).toHaveBeenCalled();
    expect(noticeWantStore.save).toHaveBeenCalledWith(null);
  });
});
