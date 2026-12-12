import { execFileSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { join } from "node:path";

import { render, screen } from "@testing-library/react-native";

import { Icon } from "./Icon";
import { ICONS } from "./icon-data";

const ROOT = join(__dirname, "..", "..", "..");

describe("the icons", () => {
  it("are the ones in assets/icons, as tools/mobile-icons.py writes them", () => {
    const files = readdirSync(join(ROOT, "assets", "icons")).filter((f) => f.endsWith(".svg"));
    expect(Object.keys(ICONS).sort()).toEqual(files.map((f) => f.replace(/\.svg$/, "")).sort());
    // Throws, with the script's message, when icon-data.ts is stale.
    execFileSync("python3", [join(ROOT, "tools", "mobile-icons.py"), "--check"], { stdio: "pipe" });
  });

  it("are hidden from screen readers unless they stand alone with a name", async () => {
    await render(
      <>
        <Icon name="search01" />
        <Icon name="alert-circle" label="Failed" />
      </>,
    );
    expect(screen.getAllByRole("image")).toHaveLength(1);
    expect(screen.getByRole("image", { name: "Failed" })).toBeTruthy();
  });

  it("draws a masked icon with an id of its own", async () => {
    const { toJSON } = await render(
      <>
        <Icon name="cs-done" />
        <Icon name="cs-done" />
      </>,
    );
    // react-native-svg turns mask="url(#id)" into mask="id".
    const ids = JSON.stringify(toJSON()).match(/"mask":"[^"]+"/g) ?? [];
    expect(ids).toHaveLength(2);
    expect(new Set(ids).size).toBe(2);
  });
});
