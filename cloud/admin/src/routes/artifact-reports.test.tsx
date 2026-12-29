// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { clearToasts } from "../components/Toasts";
import { renderRoute, stubDialog } from "../test-utils";
import type { ArtifactReport } from "../types";

const NOW = Math.floor(Date.now() / 1000);

function report(id: number, over: Partial<ArtifactReport> = {}): ArtifactReport {
  return {
    id,
    share_id: "s1",
    reason: "misleading",
    note: null,
    created_at: NOW - 600,
    closed_at: null,
    closed_by: null,
    url: "https://artifacts.example/s1",
    title: "Q3 report",
    account_id: 1002,
    login: "octocat",
    ...over,
  };
}

let reports: ArtifactReport[];
let failRemove: string | null;
const calls: string[] = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

beforeAll(stubDialog);
beforeEach(() => {
  calls.length = 0;
  failRemove = null;
  reports = [
    report(3, { reason: "other", note: "It asks for my bank card" }),
    report(2),
    report(1, { share_id: "s2", title: "Old page", url: "javascript:alert(1)", login: "", account_id: 1003, closed_at: NOW - 60, closed_by: "ops@example.com" }),
  ];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      calls.push(`${method} ${url}`);
      if (url === "/api/me") return json({ email: "ops@example.com" });
      if (url === "/api/artifacts/reports") return json({ reports, open: reports.filter((r) => r.closed_at === null).length });
      if (url === "/api/artifacts/shares/s1/reports/close" && method === "PUT") {
        reports = reports.map((r) => (r.share_id === "s1" ? { ...r, closed_at: NOW, closed_by: "ops@example.com" } : r));
        return new Response(null, { status: 204 });
      }
      if (url === "/api/artifacts/shares/s1" && method === "DELETE") {
        if (failRemove) return json({ error: failRemove }, 503);
        reports = reports.filter((r) => r.share_id !== "s1");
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

const card = async (name = "Q3 report") => within(await screen.findByRole("listitem", { name }));

describe("Artifact reports", () => {
  it("shows a reported artifact once, with each of its open reports", async () => {
    renderRoute("/artifact-reports");
    const first = await card();
    const link = first.getByRole("link", { name: "Q3 report" });
    expect(link.getAttribute("href")).toBe("https://artifacts.example/s1");
    expect(link.getAttribute("rel")).toBe("noreferrer noopener");
    expect(first.getByRole("link", { name: "octocat" }).getAttribute("href")).toBe("/users/1002");
    expect(first.getAllByRole("listitem")).toHaveLength(2);
    expect(first.getByText("It asks for my bank card")).toBeTruthy();
    expect(screen.queryByRole("listitem", { name: "Old page" })).toBeNull();
    // Nothing asks for the artifacts nobody reported.
    expect(calls).not.toContain("GET /api/artifacts/shares");
  });

  it("keeps the decided ones on their tab, and never links a page that is not https", async () => {
    renderRoute("/artifact-reports?status=decided");
    const old = await card("Old page");
    expect(old.getByText(/decided by ops@example.com/)).toBeTruthy();
    expect(old.queryByRole("link", { name: "Old page" })).toBeNull();
    expect(old.getByRole("link", { name: "Account 1003" })).toBeTruthy();
    expect(old.queryByRole("button", { name: "Mark decided" })).toBeNull();
  });

  it("Mark decided closes every report of the artifact", async () => {
    renderRoute("/artifact-reports");
    await userEvent.click((await card()).getByRole("button", { name: "Mark decided" }));
    expect(await screen.findByText("No report is open.")).toBeTruthy();
    expect(calls).toContain("PUT /api/artifacts/shares/s1/reports/close");
  });

  it("Remove asks first, then takes the artifact down", async () => {
    renderRoute("/artifact-reports");
    await userEvent.click((await card()).getByRole("button", { name: "Remove artifact" }));
    expect(calls.some((c) => c.startsWith("DELETE"))).toBe(false);
    await userEvent.click(within(screen.getByRole("dialog", { name: "Remove Q3 report?" })).getByRole("button", { name: "Remove artifact" }));
    expect(await screen.findByText("No report is open.")).toBeTruthy();
    expect(calls).toContain("DELETE /api/artifacts/shares/s1");
    expect(await screen.findByText("Removed the shared artifact")).toBeTruthy();
  });

  it("a Remove that failed says why on its card", async () => {
    failRemove = "sharing artifacts is not set up on this server";
    renderRoute("/artifact-reports");
    const first = await card();
    await userEvent.click(first.getByRole("button", { name: "Remove artifact" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Remove Q3 report?" })).getByRole("button", { name: "Remove artifact" }));
    expect((await first.findByRole("alert")).textContent).toBe("sharing artifacts is not set up on this server");
  });
});
