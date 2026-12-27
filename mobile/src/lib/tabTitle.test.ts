import type { InboxSession } from "./model";
import { tabTitle } from "./tabTitle";

const now = Math.floor(Date.now() / 1000);
const inbox = [
  { id: "a/1", title: "Fix the relay reconnect", status: "needs_input", updated: now },
  { id: "b", title: "", status: "error", updated: now },
  { id: "c", title: "Ship it", status: "working", updated: now },
] as InboxSession[];

describe("the browser tab's title", () => {
  it("is the session's, after how many need you", () => {
    expect(tabTitle(inbox, "/s/a%2F1")).toBe("(2) Fix the relay reconnect");
    expect(tabTitle([inbox[2]], "/s/c")).toBe("Ship it");
  });

  it("does not count an archived session", () => {
    expect(tabTitle([...inbox, { id: "d", status: "error", settled: true }] as InboxSession[], "/")).toBe("(2) Arakun");
  });

  it("counts what the list puts under Needs you: a worker that asks, not one that failed", () => {
    const swarm = [
      { id: "cap", status: "working" },
      { id: "w1", status: "needs_input", opener: "cap" },
      { id: "w2", status: "error", opener: "cap" },
    ] as InboxSession[];
    expect(tabTitle(swarm, "/")).toBe("(1) Arakun");
  });

  it("is the app's with no session open, or one without a title", () => {
    expect(tabTitle(inbox, "/settings")).toBe("(2) Arakun");
    expect(tabTitle(inbox, "/s/b")).toBe("(2) Arakun");
    expect(tabTitle([], "/")).toBe("Arakun");
  });
});
