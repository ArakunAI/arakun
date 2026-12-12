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

const version = (v: string) => v.split(".").map(Number);
const newer = (a: string, b: string) => {
  const [x, y] = [version(a), version(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  }
  return false;
};

describe("the local modules' pods", () => {
  it("are found", () => {
    expect(podspecs.map((p) => path.basename(p)).sort()).toEqual([
      "ArakunCrash.podspec",
      "ArakunPush.podspec",
    ]);
  });

  it.each(podspecs)("%s needs no newer iOS than the app", (podspec) => {
    const needs = /:ios\s*=>\s*'([\d.]+)'/.exec(
      fs.readFileSync(podspec, "utf8"),
    )?.[1];
    const app = config.ios?.deploymentTarget;
    expect(needs).toBeDefined();
    expect(app).toBeDefined();
    expect(newer(needs!, app!)).toBe(false);
  });
});
