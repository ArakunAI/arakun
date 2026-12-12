// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Artifact sharing screen is the Cloud access one (index.test.tsx) on
// other paths; these check that it calls them.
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
    reason: "To show a report",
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
  const list = /^\/api\/artifacts\/requests\?status=(\w+)$/.exec(url);
  if (list) return json(requests.filter((r) => r.status === list[1]));
  const act = /^\/api\/artifacts\/requests\/(\d+)\/(grant|decline)$/.exec(url);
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
  requests = [request(2002, "maker"), request(2003, "sharer", { status: "granted", decided_at: NOW, has_flag: true, has_access: true })];
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Artifact sharing", () => {
  it("lists the requests to share artifacts, from its own paths", async () => {
    renderRoute("/artifacts");
    expect(await screen.findByRole("heading", { name: "Artifact sharing" })).toBeTruthy();
    expect(within(await screen.findByRole("listitem", { name: "maker" })).getByText("To show a report")).toBeTruthy();
    expect(screen.getByRole("link", { name: /^Artifact sharing/ }).getAttribute("href")).toBe("/artifacts");
    expect(calls).toContain("GET /api/artifacts/requests?status=pending");
    // The sidebar counts the other queues, so only a decision must stay on its own paths.
    expect(calls.some((c) => c.startsWith("PUT ") && (c.includes("/api/cloud/") || c.includes("/api/teams/")))).toBe(false);
  });

  it("grants and declines on the artifacts paths", async () => {
    requests.push(request(2004, "other"));
    renderRoute("/artifacts");
    await userEvent.click(within(await screen.findByRole("listitem", { name: "maker" })).getByRole("button", { name: "Grant" }));
    await waitFor(() => expect(screen.queryByRole("listitem", { name: "maker" })).toBeNull());
    expect(calls).toContain("PUT /api/artifacts/requests/2002/grant");

    await userEvent.click(within(screen.getByRole("listitem", { name: "other" })).getByRole("button", { name: "Decline" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Decline" }));
    await waitFor(() => expect(screen.queryByRole("listitem", { name: "other" })).toBeNull());
    expect(calls).toContain("PUT /api/artifacts/requests/2004/decline");
  });

  it("marks an account that can share, and keeps its tabs on /artifacts", async () => {
    renderRoute("/artifacts?status=granted");
    expect(within(await screen.findByRole("listitem", { name: "sharer" })).getByText("can share artifacts")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Pending" }).getAttribute("href")).toBe("/artifacts");
    expect(calls).toContain("GET /api/artifacts/requests?status=granted");
  });
});
