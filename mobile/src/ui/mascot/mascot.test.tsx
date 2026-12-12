import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

import { act, render, screen } from "@testing-library/react-native";
import { AccessibilityInfo } from "react-native";

import { FULL, SMALL } from "./art";
import { Mascot } from "./Mascot";
import { MascotSim } from "./sim";

const ROOT = join(__dirname, "..", "..", "..", "..");

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    if (name === "node_modules" || name.startsWith(".")) return [];
    const path = join(dir, name);
    return statSync(path).isDirectory() ? files(path) : [path];
  });
}

describe("the raccoon's drawing", () => {
  it("is assets/brand/mascot.json, read from there and not copied", () => {
    const json = JSON.parse(readFileSync(join(ROOT, "assets", "brand", "mascot.json"), "utf8"));
    expect(FULL.body.startsWith(json.head[0].d)).toBe(true);
    expect(SMALL.body.startsWith(json.head_small.d)).toBe(true);
    expect(FULL.ink).toContain(json.band[0].d);
    expect(files(join(ROOT, "mobile")).filter((f) => f.endsWith("mascot.json"))).toEqual([]);
  });
});

describe("Mascot", () => {
  // One frame, not a loop that never lets a test settle.
  beforeEach(() => jest.spyOn(global, "requestAnimationFrame").mockImplementation(() => 0));
  afterEach(() => jest.restoreAllMocks());

  it("is an image named Arakun with its mood, or hidden where it decorates", async () => {
    await render(
      <>
        <Mascot mood="working" />
        <Mascot mood="waiting" size={40} />
        <Mascot decorative />
      </>,
    );
    expect(screen.getByRole("image", { name: "Arakun, Working" })).toBeTruthy();
    expect(screen.getByRole("image", { name: "Arakun, Waiting on you" })).toBeTruthy();
    expect(screen.getAllByRole("image")).toHaveLength(2);
  });

  it("moves on its own", async () => {
    await render(<Mascot mood="thinking" />);
    expect(requestAnimationFrame).toHaveBeenCalled();
  });

  it("holds still with Reduce Motion", async () => {
    jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(true);
    // The first one asks the system; the answer holds for those drawn after it.
    const first = await render(<Mascot mood="working" />);
    await first.unmount();

    jest.useFakeTimers();
    try {
      jest.mocked(requestAnimationFrame).mockClear();
      const { toJSON } = await render(<Mascot mood="working" />);
      const before = JSON.stringify(toJSON());
      await act(async () => {
        jest.advanceTimersByTime(5000);
      });
      expect(requestAnimationFrame).not.toHaveBeenCalled();
      expect(JSON.stringify(toJSON())).toBe(before);
    } finally {
      jest.useRealTimers();
    }
  });
});

describe("the motion", () => {
  it("rests in the same pose for a mood at any time when held still", () => {
    const sim = new MascotSim("waiting", 0);
    const a = sim.step("waiting", 1, true);
    const b = sim.step("waiting", 37.3, true);
    expect(b).toEqual(a);
    expect(a.prop).toBe("ask");
    expect(a.propAlpha).toBe(1);
  });

  it("plays done when a busy mood turns idle, then rests", () => {
    const sim = new MascotSim("working", 0);
    sim.step("working", 0.1, false);
    let f = sim.step("idle", 0.2, false);
    for (let t = 0.2; t < 1.5; t += 1 / 60) f = sim.step("idle", t, false);
    expect([f.prop, f.eyes]).toEqual(["check", "happy"]);
    for (let t = 1.5; t < 4; t += 1 / 60) f = sim.step("idle", t, false);
    expect(f.prop).toBeNull();
  });
});
