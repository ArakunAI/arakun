// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Which folders a copy of a cloud machine's files leaves out
// (src/cloud_copy_rebuilt.ts), run on a disk of its own.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { REBUILT } from "../../src/cloud_copy_rebuilt";

let disk: string;
beforeEach(() => {
  disk = mkdtempSync(join(tmpdir(), "arakun-rebuilt-"));
});
afterEach(() => rmSync(disk, { recursive: true, force: true }));

function file(path: string): void {
  mkdirSync(dirname(join(disk, path)), { recursive: true });
  writeFileSync(join(disk, path), "");
}
const patterns = () => execFileSync("sh", ["-c", REBUILT, "sh", disk], { encoding: "utf8" }).split("\n").filter(Boolean).sort();

describe("the folders a copy leaves out", () => {
  it("are those a tool makes again, in a repository or not", () => {
    execFileSync("git", ["init", "-q", join(disk, "repo")]);
    for (const f of ["repo/node_modules/a/i.js", "repo/pkg/node_modules/b/node_modules/c/i.js", "repo/target/debug/app", "plain/.venv/bin/python", "repo/target/notes.txt", "repo/src/a.ts"]) file(f);
    expect(patterns()).toEqual(["/plain/.venv/", "/repo/node_modules/", "/repo/pkg/node_modules/", "/repo/target/debug/"]);
  });

  it("are not those with files in git, which would show as deleted", () => {
    execFileSync("git", ["init", "-q", join(disk, "repo")]);
    for (const f of ["repo/dist/node_modules/icon.png", "repo/node_modules/a/i.js"]) file(f);
    execFileSync("git", ["-C", join(disk, "repo"), "add", "-f", "dist"]);
    expect(patterns()).toEqual(["/repo/node_modules/"]);
  });

  it("are named so that no other folder matches", () => {
    for (const f of ["a [b]*/node_modules/i.js", "keep\nthis/node_modules/i.js", "keep/x"]) file(f);
    expect(patterns()).toEqual(["/a \\[b\\]\\*/node_modules/"]);
  });
});
