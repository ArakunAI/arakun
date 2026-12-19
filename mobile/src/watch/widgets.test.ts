import { Platform } from "react-native";

import type { WatchSnapshot } from "./format";

const mockWatch = { post: jest.fn(), complication: jest.fn() };
jest.mock("../../modules/watch", () => ({
  get ArakunWatch() {
    return mockWatch;
  },
}));

const list = (asks: string, at = 1): WatchSnapshot => ({
  v: 1,
  at,
  computer: "studio",
  online: true,
  sessions: [{ id: "s1", title: "Fix", status: "needs_input", asks }],
});

/** A fresh copy of the module, so what it last showed starts empty. */
function load(os: "ios" | "android") {
  jest.resetModules();
  Object.defineProperty(Platform, "OS", { value: os, configurable: true });
  mockWatch.post.mockReset();
  mockWatch.complication.mockReset();
  return jest.requireActual<typeof import("./widgets")>("./widgets");
}

describe("the watch's widgets on Android", () => {
  it("get the list as the snapshot when what they show changed, and only then", () => {
    const w = load("android");
    w.wakeWatchWidgets(list("Run: x"));
    w.wakeWatchWidgets(list("Run: x", 2));
    w.wakeWatchWidgets(list("Run: y"));
    expect(mockWatch.post.mock.calls.map(([kind, json]) => [kind, JSON.parse(json).sessions[0].asks])).toEqual([
      ["snapshot", "Run: x"],
      ["snapshot", "Run: y"],
    ]);
    expect(mockWatch.complication).not.toHaveBeenCalled();
  });

  it("are not posted the snapshot the bridge just posted", () => {
    const w = load("android");
    w.postedSnapshot(list("Run: x"));
    w.wakeWatchWidgets(list("Run: x", 2));
    expect(mockWatch.post).not.toHaveBeenCalled();
  });
});

describe("the watch's widgets on iOS", () => {
  it("are woken with the complication transfer, also after the bridge posted", () => {
    const w = load("ios");
    w.postedSnapshot(list("Run: x"));
    w.wakeWatchWidgets(list("Run: x", 2));
    w.wakeWatchWidgets(list("Run: y"));
    expect(mockWatch.complication).toHaveBeenCalledTimes(2);
    expect(mockWatch.post).not.toHaveBeenCalled();
  });
});
