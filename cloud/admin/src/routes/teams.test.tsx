// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Teams access screen is the Cloud access one (index.test.tsx) on other
// paths; these check that it calls them.
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { renderRoute, stubDialog } from "../test-utils";
import type { AccessRequest } from "../types";

const NOW = Math.floor(Date.now() / 1000);

function request(account_id: number, login: string, over: Partial<AccessRequest> = {}): AccessRequest {
  return {
    account_id,
    login,
    github_id: 583231,
    status: "pending",
    reason: "For my team",
    requested_at: NOW - 3600,
    decided_at: null,
    decided_by: null,
    retry_at: null,
    has_flag: false,
    has_access: false,
    blocked: false,
    github: { login, created_at: null, age_days: 400, public_repos: 1, followers: 2, following: 3 },
    ...over,
  };
}

let requests: AccessRequest[];
const calls: string[] = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
  const url = String(input);
  const method = init?.method ?? "GET";
  calls.push(`${method} ${url}`);
  if (url === "/api/me") return json({ github_id: 1001, login: "octo-operator" });
  const list = /^\/api\/teams\/requests\?status=(\w+)$/.exec(url);
  if (list) return json(requests.filter((r) => r.status === list[1]));
  const act = /^\/api\/teams\/requests\/(\d+)\/(grant|decline)$/.exec(url);
  if (act && method === "PUT") {
    const r = requests.find((q) => q.account_id === Number(act[1]))!;
    r.status = act[2] === "grant" ? "granted" : "declined";
    return json(r);
  }
  return json({ error: "not found" }, 404);
});

beforeAll(stubDialog);

beforeEach(() => {
  calls.length = 0;
  vi.stubGlobal("fetch", fetchMock);
  requests = [request(2002, "teamer"), request(2003, "joined", { has_access: true })];
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Teams access", () => {
  it("lists the Teams requests, and marks an account that has Teams by a team", async () => {
    renderRoute("/teams");
    expect(await screen.findByRole("heading", { name: "Teams access" })).toBeTruthy();
    const teamer = within(await screen.findByRole("listitem", { name: "teamer" }));
    expect(teamer.getByText("For my team")).toBeTruthy();
    expect(teamer.queryByText("has Teams")).toBeNull();
    expect(within(screen.getByRole("listitem", { name: "joined" })).getByText("has Teams")).toBeTruthy();
    expect(calls).toContain("GET /api/teams/requests?status=pending");
    // The sidebar counts the other queues, so only a decision must stay on its own paths.
    expect(calls.some((c) => c.startsWith("PUT ") && c.includes("/api/cloud/"))).toBe(false);
  });

  it("grants and declines on the Teams paths", async () => {
    renderRoute("/teams");
    await userEvent.click(within(await screen.findByRole("listitem", { name: "teamer" })).getByRole("button", { name: "Grant" }));
    await waitFor(() => expect(screen.queryByRole("listitem", { name: "teamer" })).toBeNull());
    expect(calls).toContain("PUT /api/teams/requests/2002/grant");

    await userEvent.click(within(screen.getByRole("listitem", { name: "joined" })).getByRole("button", { name: "Decline" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Decline" }));
    await waitFor(() => expect(screen.queryByRole("listitem", { name: "joined" })).toBeNull());
    expect(calls).toContain("PUT /api/teams/requests/2003/decline");
  });

  it("offers Grant again for a granted request whose access was taken away", async () => {
    requests = [request(2004, "revoked", { status: "granted", decided_at: NOW, has_access: false }), request(2005, "kept", { status: "granted", decided_at: NOW, has_flag: true, has_access: true })];
    renderRoute("/teams?status=granted");
    expect(within(await screen.findByRole("listitem", { name: "revoked" })).getByRole("button", { name: "Grant" })).toBeTruthy();
    expect(within(screen.getByRole("listitem", { name: "kept" })).queryByRole("button", { name: "Grant" })).toBeNull();
  });

  it("keeps its tabs on /teams", async () => {
    renderRoute("/teams?status=declined");
    await screen.findByRole("heading", { name: "Teams access" });
    expect(screen.getByRole("link", { name: "Pending" }).getAttribute("href")).toBe("/teams");
    expect(calls).toContain("GET /api/teams/requests?status=declined");
  });
});
