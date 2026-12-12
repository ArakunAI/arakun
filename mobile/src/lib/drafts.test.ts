/**
 * @jest-environment ./src/lib/page-environment.js
 */
// localStorage, as the page keeps drafts there.
import { claimWaiting, DRAFT_KEY, keepDraft, keepWaiting, kept, loadDraft, loadWaiting, PLACE_KEY, waitingSessions } from "./drafts";

beforeEach(() => {
  localStorage.clear();
  // As relay.js scopes a key to a computer.
  (globalThis as any).RELAY = {
    scoped: (key: string, label: string | null) => (!label ? key : key.endsWith(":") ? `${key.slice(0, -1)}@${label}:` : `${key}@${label}`),
  };
});
afterEach(() => {
  delete (globalThis as any).RELAY;
});

describe("drafts", () => {
  it("uses the keys the old page used", () => {
    expect(DRAFT_KEY).toBe("arakun.draft:");
    expect(PLACE_KEY).toBe("arakun.place");
    expect(kept(PLACE_KEY)).toBe("arakun.place");
  });

  it("keeps a draft per session and forgets an empty one", () => {
    keepDraft("a", "one");
    keepDraft("b", "two");
    expect(localStorage.getItem("arakun.draft:a")).toBe("one");
    expect(loadDraft("a")).toBe("one");
    expect(loadDraft("b")).toBe("two");
    keepDraft("a", "");
    expect(localStorage.getItem("arakun.draft:a")).toBeNull();
    expect(loadDraft("a")).toBe("");
  });

  it("keeps waiting messages per session until they are claimed, and skips what does not read", () => {
    expect(keepWaiting("a", { text: "later", sent: "x1" })).toBe(true);
    keepWaiting("a", { text: "and this", sent: "x2" });
    keepWaiting("b", { text: "elsewhere", sent: "y1" });
    expect(loadWaiting("a")).toEqual([
      { text: "later", sent: "x1" },
      { text: "and this", sent: "x2" },
    ]);
    expect(waitingSessions().sort()).toEqual(["a", "b"]);
    // Claimed once: whoever sends it takes it, and a second claim gets nothing.
    expect(claimWaiting("a")).toHaveLength(2);
    expect(claimWaiting("a")).toEqual([]);
    expect(localStorage.getItem("arakun.waiting:a")).toBeNull();
    expect(waitingSessions()).toEqual(["b"]);
    localStorage.setItem("arakun.waiting:c", JSON.stringify([{ text: "ok" }, null, { text: 3 }, { text: "" }]));
    expect(loadWaiting("c")).toEqual([{ text: "ok" }]);
    localStorage.setItem("arakun.waiting:d", "{not json");
    expect(loadWaiting("d")).toEqual([]);
  });

  it("finds only the waiting messages of the computer in use", () => {
    localStorage.setItem("arakun.waiting@other:z", JSON.stringify([{ text: "theirs" }]));
    keepWaiting("a", { text: "mine" });
    expect(waitingSessions()).toEqual(["a"]);
  });
});
