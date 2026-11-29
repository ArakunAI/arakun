import { describe, expect, it } from "vitest";
import { accept, commandItems, complete, fileItems, readCommands, ROWS, wants } from "./complete";

describe("complete", () => {
  it("completes / as the first word only, and @ in any word", () => {
    expect(wants("/rev", 4)).toEqual({ kind: "command", start: 0, query: "rev" });
    expect(wants("go /rev", 7)).toBeNull();
    expect(wants("look at @src/Ma", 15)).toEqual({ kind: "file", start: 8, query: "src/ma" });
    expect(wants("look at", 7)).toBeNull();
    // The word ends at the caret.
    expect(wants("@a b", 2)).toEqual({ kind: "file", start: 0, query: "a" });
  });

  it("lists commands that start with what is typed, once each", () => {
    const commands = readCommands([{ name: "review", description: "Review a PR" }, { name: "Review" }, { name: "compact" }, { description: "no name" }]);
    expect(commandItems(commands, "re")).toEqual([{ label: "/review", detail: "Review a PR", insert: "/review " }]);
    expect(commandItems(commands, "").map((i) => i.label)).toEqual(["/review", "/compact"]);
  });

  it("ranks names that start with it before paths that contain it, shorter first", () => {
    const files = ["src/lib/model.ts", "docs/model.md", "src/remodel.ts", "README.md"];
    expect(fileItems(files, "model").map((i) => i.label)).toEqual(["docs/model.md", "src/lib/model.ts", "src/remodel.ts"]);
    expect(fileItems(files, "x")).toEqual([]);
    const many = Array.from({ length: 20 }, (_, i) => `f${i}`);
    expect(fileItems(many, "")).toHaveLength(ROWS);
  });

  it("puts the pick in place of the word, without a second space", () => {
    const c = complete("see @mod now", 8, [], ["src/model.ts"])!;
    expect(c.items[0].insert).toBe("@src/model.ts ");
    expect(accept("see @mod now", c, c.items[0])).toEqual({ text: "see @src/model.ts now", caret: 17 });
    const end = complete("/co", 3, [{ name: "compact" }], null)!;
    expect(accept("/co", end, end.items[0])).toEqual({ text: "/compact ", caret: 9 });
    // No files yet: nothing to show.
    expect(complete("@a", 2, [], null)).toBeNull();
  });

  it("says the files are cut, even when none of them match", () => {
    expect(complete("@zz", 3, [], ["a.rs"])).toBeNull();
    const c = complete("@zz", 3, [], ["a.rs"], true);
    expect(c).toMatchObject({ kind: "file", items: [], cut: true });
    expect(complete("@a", 2, [], ["a.rs"], true)?.items.map((i) => i.label)).toEqual(["a.rs"]);
  });
});
