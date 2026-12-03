// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { clearToasts } from "../components/Toasts";
import { renderRoute, stubDialog } from "../test-utils";
import type { ShareRow } from "../types";

const NOW = Math.floor(Date.now() / 1000);

let shares: ShareRow[];
let failRemove: string | null;
const calls: string[] = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

beforeAll(stubDialog);
beforeEach(() => {
  calls.length = 0;
  failRemove = null;
  shares = [
    { id: "s1", url: "https://artifacts.example/s1", title: "Q3 report", size: 12_400, created_at: NOW - 600, account_id: 1002, login: "octocat" },
    { id: "s2", url: "javascript:alert(1)", title: "", size: 812, created_at: NOW - 900, account_id: 1003, login: "" },
  ];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      calls.push(`${method} ${url}`);
      if (url === "/api/me") return json({ email: "ops@example.com" });
      if (url === "/api/artifacts/shares") return json(shares);
      const one = /^\/api\/artifacts\/shares\/(\w+)$/.exec(url);
      if (one && method === "DELETE") {
        if (failRemove) return json({ error: failRemove }, 503);
        shares = shares.filter((s) => s.id !== one[1]);
        return new Response(null, { status: 204 });
      }
      return json({ error: "not found" }, 404);
    }),
  );
});
afterEach(() => {
  cleanup();
  clearToasts();
  vi.unstubAllGlobals();
});

describe("Shared artifacts", () => {
  it("lists each share with its link, owner and size", async () => {
    renderRoute("/shares");
    const first = within(await screen.findByRole("row", { name: "Q3 report" }));
    const link = first.getByRole("link", { name: "Q3 report" });
    expect(link.getAttribute("href")).toBe("https://artifacts.example/s1");
    expect(link.getAttribute("rel")).toBe("noreferrer noopener");
    expect(first.getByRole("link", { name: "octocat" }).getAttribute("href")).toBe("/users/1002");
    expect(first.getByText("12 kB")).toBeTruthy();
    // No title, and a link that is not https: named, and never a link.
    const second = within(screen.getByRole("row", { name: "Untitled" }));
    expect(second.queryByRole("link", { name: "Untitled" })).toBeNull();
    expect(second.getByRole("link", { name: "Account 1003" })).toBeTruthy();
  });

  it("Remove asks first, then takes the share down", async () => {
    renderRoute("/shares");
    await userEvent.click(within(await screen.findByRole("row", { name: "Q3 report" })).getByRole("button", { name: "Remove" }));
    expect(calls.some((c) => c.startsWith("DELETE"))).toBe(false);
    await userEvent.click(within(screen.getByRole("dialog", { name: "Remove Q3 report?" })).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByRole("row", { name: "Q3 report" })).toBeNull());
    expect(calls).toContain("DELETE /api/artifacts/shares/s1");
    expect(await screen.findByText("Removed the shared artifact")).toBeTruthy();
  });

  it("a Remove that failed says why in its row", async () => {
    failRemove = "artifact sharing is not set up here";
    renderRoute("/shares");
    const row = within(await screen.findByRole("row", { name: "Q3 report" }));
    await userEvent.click(row.getByRole("button", { name: "Remove" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Remove Q3 report?" })).getByRole("button", { name: "Remove" }));
    expect((await row.findByRole("alert")).textContent).toBe("artifact sharing is not set up here");
  });

  it("says so when nothing is shared", async () => {
    shares = [];
    renderRoute("/shares");
    expect(await screen.findByText("Nobody has shared an artifact yet.")).toBeTruthy();
  });
});
