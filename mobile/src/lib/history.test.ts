import { entryDetail, entryTitle, refusedText, undoneText } from "./history";
import { askHistory, askUndo, closeSession, emptyLink, HISTORY_TOO_OLD, type HistoryPage, openSession, reduce } from "./model";

const page: HistoryPage = {
  entries: [
    { n: 2, at: 1000, kind: "git", commits: ["abc"], files: 1 },
    { n: 1, at: 900, kind: "turn", turn: 3, agent: "claude", files: 2 },
  ],
  turns_open: 0,
  off: false,
};

describe("the history's words", () => {
  it("names each kind of entry", () => {
    expect(entryTitle(page.entries[1])).toBe("Turn 3 · 2 files");
    expect(entryTitle(page.entries[0])).toBe("1 commit");
    expect(entryTitle({ n: 3, at: 0, kind: "edit", files: 1 })).toBe("Edits to 1 file");
    expect(entryTitle({ n: 4, at: 0, kind: "undo", undoes: 2, files: 1 })).toBe("Undo of entry 2 · 1 file");
    expect(entryTitle({ n: 5, at: 0, kind: "git", before: { branch: "main" }, after: { branch: "fix" } })).toBe("Branch main → fix");
    expect(entryTitle({ n: 6, at: 0, kind: "git", before: { branch: "main" }, after: { branch: "main", head: "0123456789ab" } })).toBe("Branch moved to 01234567");
    expect(entryTitle({ n: 7, at: 0, kind: "sync", files: 3 })).toBe("Sync · 3 files");
    // A kind a newer computer adds still shows.
    expect(entryTitle({ n: 8, at: 0, kind: "later", files: 2 })).toBe("2 files");
  });

  it("says who and when", () => {
    expect(entryDetail(page.entries[1], 1200)).toBe("Claude Code · 5m ago");
    expect(entryDetail(page.entries[0], 1000)).toBe("between turns · now");
    expect(entryDetail({ n: 9, at: 1000, kind: "undo" }, 1000)).toBe("now");
  });

  it("says how an undo ended", () => {
    expect(undoneText({ files: 2, skipped: 0, pushed: false })).toEqual({ text: "2 files put back", failed: false });
    expect(undoneText({ files: 1, skipped: 1, head: "0123456789ab", pushed: true }).text).toBe(
      "1 file put back · branch back at 01234567 · 1 file left alone, changed again since · a remote still has the commits",
    );
    expect(undoneText({ refused: "turn_open", files: 0, skipped: 0, pushed: false }).failed).toBe(true);
    expect(refusedText({ branch_moved: 4 })).toContain("entry 4");
    expect(refusedText({ branch_moved: null })).toContain("not where");
    expect(refusedText({ failed: "git could not reset the index" })).toBe("git could not reset the index");
    expect(refusedText({ no_entry: 9 })).toContain("no longer");
  });
});

describe("the history in the link's state", () => {
  const opened = () => openSession(emptyLink(), "s1");

  it("takes the answer to its own ask only", () => {
    const s = askHistory(opened(), "/w/app", 4);
    expect(s.history).toEqual({ place: "/w/app", ask: 4, page: undefined, undo: undefined });
    expect(reduce(s, { type: "git", ref: 3, ok: page })).toBe(s);
    const got = reduce(s, { type: "git", ref: 4, ok: page });
    expect(got.history?.page).toEqual(page);
    // Asked again: the rows stay until the new answer comes.
    const again = askHistory(got, "/w/app", 5);
    expect(again.history?.page).toEqual(page);
    expect(askHistory(got, "/w/other", 6).history?.page).toBeUndefined();
    const failed = reduce(s, { type: "git", ref: 4, error: "that folder is not one of this computer's" });
    expect(failed.history?.error).toContain("not one of");
    expect(closeSession(got).history).toBeNull();
  });

  it("keeps how the undo ended beside the rows", () => {
    let s = reduce(askHistory(opened(), "/w/app", 1), { type: "git", ref: 1, ok: page });
    s = askUndo(s, 2, 7);
    expect(s.history?.undo).toEqual({ ask: 7, n: 2 });
    const done = reduce(s, { type: "git", ref: 7, ok: { files: 1, skipped: 0, pushed: false } });
    expect(done.history?.undo?.done?.files).toBe(1);
    expect(done.history?.page).toEqual(page);
    expect(reduce(s, { type: "git", ref: 7, error: "timed out" }).history?.undo?.error).toBe("timed out");
    // No history on screen: nothing to undo in.
    expect(askUndo(opened(), 2, 8).history).toBeNull();
  });

  it("says so when the computer is too old to answer", () => {
    const s = askHistory(opened(), "/w/app", 1);
    const old = reduce(s, { type: "error", message: "bad message: unknown variant `history`, expected one of …" });
    expect(old.history?.error).toBe(HISTORY_TOO_OLD);
  });
});
