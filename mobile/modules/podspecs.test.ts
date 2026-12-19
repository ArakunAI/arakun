import fs from "fs";
import path from "path";

import config from "../app.config";

// CocoaPods leaves a pod out without a word when it needs a newer iOS than
// the app: the app then has no push keys and says notices aren't available.
const podspecs = fs
  .readdirSync(__dirname)
  .map((m) => path.join(__dirname, m, "ios"))
  .filter((dir) => fs.existsSync(dir))
  .flatMap((dir) =>
    fs
      .readdirSync(dir)
      .filter((f) => f.endsWith(".podspec"))
      .map((f) => path.join(dir, f)),
  );

/** `"17.0"` as `[17, 0]`, to compare part by part. */
const version = (v: string | undefined) => (v ?? "").split(".").map(Number);
const newer = (a: number[], b: number[]) => {
  const i = a.findIndex((n, j) => n !== (b[j] ?? 0));
  return i >= 0 && a[i] > (b[i] ?? 0);
};

describe("the local modules' pods", () => {
  it("are found", () => {
    expect(podspecs.map((p) => path.basename(p)).sort()).toEqual([
      "ArakunCrash.podspec",
      "ArakunPush.podspec",
      "ArakunWatch.podspec",
      "ArakunWidgets.podspec",
    ]);
  });

  it.each(podspecs)("%s needs no newer iOS than the app", (podspec) => {
    const needs = version(
      /:ios\s*=>\s*'([\d.]+)'/.exec(fs.readFileSync(podspec, "utf8"))?.[1],
    );
    const app = version(config.ios?.deploymentTarget);
    // Both read: an unread version is [0] or NaN.
    expect(needs[0]).toBeGreaterThan(0);
    expect(app[0]).toBeGreaterThan(0);
    expect(newer(needs, app)).toBe(false);
  });
});
