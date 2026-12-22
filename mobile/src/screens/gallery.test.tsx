import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { act, fireEvent, render, screen } from "@testing-library/react-native";

import Gallery from "./Gallery";

// The gallery holds every part of the kit, so a control in it without a role
// or a name is one in the kit.

/** A host element as toJSON() gives it. */
interface Node {
  type: string;
  props: Record<string, unknown>;
  children: (Node | string)[] | null;
}

function nodes(tree: Node | Node[] | null): Node[] {
  if (!tree) return [];
  if (Array.isArray(tree)) return tree.flatMap(nodes);
  const kids = (tree.children ?? []).filter((c): c is Node => typeof c !== "string");
  return [tree, ...kids.flatMap(nodes)];
}

function words(node: Node | string): string {
  if (typeof node === "string") return node;
  return (node.children ?? []).map(words).join("");
}

const mockLive = { allowed: jest.fn(() => true), tryOut: jest.fn(async () => {}), end: jest.fn(async () => {}) };
jest.mock("../../modules/push/live", () => ({
  get ArakunLive() {
    return mockLive;
  },
}));

describe("the gallery", () => {
  beforeEach(() => {
    jest.useFakeTimers();
    // The raccoons draw one frame, not a loop.
    jest.spyOn(global, "requestAnimationFrame").mockImplementation(() => 0);
  });
  afterEach(() => {
    jest.useRealTimers();
    jest.restoreAllMocks();
  });

  it("gives every control a role and a name", async () => {
    const { toJSON } = await render(<Gallery />);
    await act(async () => {
      jest.advanceTimersByTime(1000);
    });
    // Open the sheet too, so its rows are counted.
    await fireEvent.press(screen.getByRole("button", { name: "Open a sheet" }));
    // A control takes a touch from its start. What takes one only once it moves is a surface
    // to drag, as a sheet is: it always has a control beside it that does the same.
    const controls = nodes(toJSON() as Node | Node[]).filter((n) => n.props.onClick || (n.props.onResponderRelease && n.props.onStartShouldSetResponder));
    expect(controls.length).toBeGreaterThan(20);
    const bare = controls
      .filter((n) => !n.props.accessibilityRole && !n.props.role)
      .concat(controls.filter((n) => !n.props.accessibilityLabel && !n.props["aria-label"] && !words(n).trim()))
      .map((n) => JSON.stringify(n.props).slice(0, 120));
    expect(bare).toEqual([]);
  });

  it("starts a Live Activity that changes once the phone is locked", async () => {
    await render(<Gallery />);
    await fireEvent.press(screen.getByRole("button", { name: "Start a Live Activity" }));
    const [computer, first, then, seconds] = mockLive.tryOut.mock.calls[0] as unknown as [string, string, string, number];
    expect([computer, JSON.parse(first).status, JSON.parse(then).status, seconds]).toEqual(["studio", "working", "needs_input", 15]);
  });
});

describe("src/app", () => {
  it("holds only routes", () => {
    // A folder is part of an address (`s/[session].tsx` is /s/abc), so it holds routes too.
    const check = (dir: string) => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) {
          expect(entry.name).toMatch(/^[\w[\]()+-]+$/);
          check(path);
          continue;
        }
        expect(entry.name).toMatch(/^[\w[\]+-]+\.tsx$/);
        expect(entry.name).not.toMatch(/\.test\./);
        expect(readFileSync(path, "utf8")).toMatch(/export (default|\{ default \})/);
      }
    };
    check(join(__dirname, "..", "app"));
  });
});
