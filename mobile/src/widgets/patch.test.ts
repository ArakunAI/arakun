import cases from "../../test/watch/patch.json";
import type { WatchSnapshot } from "../watch/format";
import { patch } from "./patch";

describe("patch", () => {
  it.each(cases.map((c) => [c.name, c] as const))("%s", (_name, c) => {
    expect(patch(c.snapshot as WatchSnapshot, c.notice, c.at)).toEqual(c.want);
  });

  it("keeps at most 30 rows", () => {
    const sessions = Array.from({ length: 30 }, (_, i) => ({ id: `w${i}`, title: "t", status: "working" as const, updated: i }));
    const out = patch({ v: 1, at: 1, computer: "studio", online: true, sessions }, { kind: "input", session: "new", title: "New", body: "?" }, 100);
    expect(out?.sessions).toHaveLength(30);
    expect(out?.sessions[0].id).toBe("new");
  });
});
