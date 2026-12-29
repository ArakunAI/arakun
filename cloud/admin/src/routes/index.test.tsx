// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { renderRoute, stubDialog } from "../test-utils";

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

/// How many pending rows each list answers with; null makes the list fail.
let pending: Record<string, number | null>;

beforeAll(stubDialog);
beforeEach(() => {
  pending = { cloud: 2, teams: 0, artifacts: 1, beta: 1, widgets: 1, artifactReports: 2 };
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input) => {
      const url = String(input);
      if (url === "/api/me") return json({ email: "ops@example.com" });
      const list = /^\/api\/(cloud|teams|artifacts)\/requests\?status=pending$/.exec(url);
      const key = list ? list[1]! : url === "/api/beta/signups?status=pending" ? "beta" : null;
      if (key) {
        const n = pending[key];
        return n === null || n === undefined ? json({ error: "the database is busy" }, 500) : json(Array.from({ length: n }, () => ({})));
      }
      if (url === "/api/widgets/reports") {
        // One decided report besides the open ones: it does not count.
        const open = Array.from({ length: pending.widgets ?? 0 }, (_, i) => ({ id: i + 1, closed_at: null }));
        return json({ reports: [...open, { id: 99, closed_at: 5 }], open: open.length });
      }
      if (url === "/api/artifacts/reports") return json({ reports: [], open: pending.artifactReports ?? 0 });
      if (url.startsWith("/api/log")) return json({ entries: [], next: null });
      return json({ error: "not found" }, 404);
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Overview", () => {
  it("counts what waits in each queue and links to its screen", async () => {
    renderRoute("/");
    const queues = within(await screen.findByRole("list", { name: "Queues" }));
    const cloud = queues.getByRole("link", { name: "Cloud access" });
    await waitFor(() => expect(within(cloud).getByText("2")).toBeTruthy());
    expect(within(cloud).getByText("pending requests")).toBeTruthy();
    expect(cloud.getAttribute("href")).toBe("/cloud");
    expect(cloud.hasAttribute("data-waiting")).toBe(true);
    const teams = queues.getByRole("link", { name: "Teams access" });
    expect(within(teams).getByText("0")).toBeTruthy();
    expect(teams.hasAttribute("data-waiting")).toBe(false);
    expect(within(queues.getByRole("link", { name: "Phone betas" })).getByText("pending sign-up")).toBeTruthy();
    expect(within(queues.getByRole("link", { name: "Widget reports" })).getByText("open report")).toBeTruthy();
    expect(within(queues.getByRole("link", { name: "Artifact reports" })).getByText("open reports")).toBeTruthy();
    expect(screen.getByText("7 waiting for a decision.")).toBeTruthy();
  });

  it("says so when nothing waits", async () => {
    pending = { cloud: 0, teams: 0, artifacts: 0, beta: 0, widgets: 0, artifactReports: 0 };
    renderRoute("/");
    expect(await screen.findByText("Nothing waits for a decision.")).toBeTruthy();
  });

  it("a list that failed shows no number and no total", async () => {
    pending.artifacts = null;
    renderRoute("/");
    const queues = within(await screen.findByRole("list", { name: "Queues" }));
    await waitFor(() => expect(within(queues.getByRole("link", { name: "Cloud access" })).getByText("2")).toBeTruthy());
    expect(within(queues.getByRole("link", { name: "Artifact sharing" })).getByText("not loaded")).toBeTruthy();
    expect(screen.queryByText(/waiting for a decision/)).toBeNull();
  });

  it("the sidebar shows the same counts, and none for an empty queue", async () => {
    renderRoute("/");
    const requests = within(await screen.findByRole("group", { name: "Requests" }));
    await waitFor(() => expect(within(requests.getByRole("link", { name: /Cloud access/ })).getByLabelText("2 pending")).toBeTruthy());
    expect(within(requests.getByRole("link", { name: /Teams access/ })).queryByLabelText(/pending/)).toBeNull();
  });

  it("shows the latest changes", async () => {
    renderRoute("/");
    expect(await screen.findByText("Nothing has been changed yet.")).toBeTruthy();
    expect(screen.getByRole("link", { name: "All activity" }).getAttribute("href")).toBe("/activity");
  });

  it("a list that was cut off counts as at least that many", async () => {
    pending = { cloud: 500, teams: 0, artifacts: 0, beta: 1 };
    renderRoute("/");
    const queues = within(await screen.findByRole("list", { name: "Queues" }));
    await waitFor(() => expect(within(queues.getByRole("link", { name: "Cloud access" })).getByText("500+")).toBeTruthy());
    expect(screen.getByText("At least 501 waiting for a decision.")).toBeTruthy();
    expect(within(screen.getByRole("group", { name: "Requests" })).getByLabelText("500+ pending")).toBeTruthy();
  });

  it("a count is dropped when its list can no longer be read", async () => {
    const { queryClient } = renderRoute("/");
    const queues = within(await screen.findByRole("list", { name: "Queues" }));
    await waitFor(() => expect(within(queues.getByRole("link", { name: "Cloud access" })).getByText("2")).toBeTruthy());
    pending.cloud = null;
    await queryClient.invalidateQueries({ queryKey: ["requests", "cloud"] });
    await waitFor(() => expect(within(queues.getByRole("link", { name: "Cloud access" })).getByText("not loaded")).toBeTruthy());
    expect(screen.queryByText(/waiting for a decision/)).toBeNull();
  });
});
