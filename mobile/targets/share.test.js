const fs = require("fs");
const os = require("os");
const path = require("path");

const share = require("./share");

function folders() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "share-"));
  const source = path.join(root, "watch");
  const target = path.join(root, "widget");
  fs.mkdirSync(source);
  fs.mkdirSync(target);
  fs.writeFileSync(path.join(source, "Format.swift"), "struct A {}\n");
  fs.writeFileSync(path.join(source, "Kept.swift"), "struct B {}\n");
  return { source, target, shared: path.join(target, "Shared") };
}

describe("share", () => {
  it("copies the files into the target's Shared folder, saying where they come from", () => {
    const f = folders();
    share(f.target, ["Format.swift", "Kept.swift"], f.source);
    expect(fs.readdirSync(f.shared).sort()).toEqual(["Format.swift", "Kept.swift"]);
    expect(fs.readFileSync(path.join(f.shared, "Format.swift"), "utf8")).toBe("// Copied from targets/watch at prebuild (targets/share.js). Edit it there.\nstruct A {}\n");
  });

  it("removes a file that is no longer shared", () => {
    const f = folders();
    share(f.target, ["Format.swift", "Kept.swift"], f.source);
    share(f.target, ["Format.swift"], f.source);
    expect(fs.readdirSync(f.shared)).toEqual(["Format.swift"]);
  });

  it("follows a change in the watch app's file, and leaves a current copy untouched", () => {
    const f = folders();
    share(f.target, ["Format.swift"], f.source);
    const copy = path.join(f.shared, "Format.swift");
    const before = fs.statSync(copy).mtimeMs;
    share(f.target, ["Format.swift"], f.source);
    expect(fs.statSync(copy).mtimeMs).toBe(before);
    fs.writeFileSync(path.join(f.source, "Format.swift"), "struct C {}\n");
    share(f.target, ["Format.swift"], f.source);
    expect(fs.readFileSync(copy, "utf8")).toContain("struct C {}");
  });

  it("copies a file from elsewhere in the app by its path", () => {
    const f = folders();
    share(f.target, ["Format.swift", "modules/push/ios/Shared/JSON.swift"], f.source);
    share(f.target, ["Format.swift", "modules/push/ios/Shared/JSON.swift"], f.source);
    expect(fs.readdirSync(f.shared).sort()).toEqual(["Format.swift", "JSON.swift"]);
    expect(fs.readFileSync(path.join(f.shared, "JSON.swift"), "utf8")).toMatch(/^\/\/ Copied from modules\/push\/ios\/Shared at prebuild/);
  });

  it("shares only files the watch app has", () => {
    const f = folders();
    expect(() => share(f.target, ["Missing.swift"], f.source)).toThrow();
  });
});
