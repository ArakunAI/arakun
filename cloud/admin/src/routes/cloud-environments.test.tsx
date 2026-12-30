// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { clearToasts } from "../components/Toasts";
import { renderRoute, stubDialog } from "../test-utils";
import type { CloudMachineRow, CloudStop } from "../types";

const NOW = Math.floor(Date.now() / 1000);

function machine(label: string, over: Partial<CloudMachineRow> = {}): CloudMachineRow {
  return { label, account_id: 1002, login: "octocat", name: "Build box", created_at: NOW - 86400, month_ms: 200 * 60_000, running: true, size: "standard", running_size: "standard", snapshot: true, stopped: null, ...over };
}

let machines: CloudMachineRow[];
let stop: CloudStop;
let failSleep: string | null;
const calls: string[] = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

beforeAll(stubDialog);
beforeEach(() => {
  calls.length = 0;
  failSleep = null;
  stop = { stopped: false, reason: null };
  machines = [machine("aaaaaaaaaaaaaaaa"), machine("bbbbbbbbbbbbbbbb", { account_id: 1003, login: "", name: "Idle", running: false, stopped: "held", month_ms: 0 })];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      calls.push(`${method} ${url}${init?.body ? ` ${String(init.body)}` : ""}`);
      if (url === "/api/me") return json({ email: "ops@example.com" });
      if (url === "/api/cloud/machines") return json(machines);
      if (url === "/api/cloud/stop" && method === "GET") return json(stop);
      if (url === "/api/cloud/stop" && method === "PUT") {
        const { reason } = JSON.parse(String(init!.body)) as { reason?: string };
        stop = { stopped: true, reason: reason ?? null };
        machines = machines.map((m) => ({ ...m, running: false, stopped: "stopped_all" }));
        return json({ machines: 1 });
      }
      if (url === "/api/cloud/stop" && method === "DELETE") {
        stop = { stopped: false, reason: null };
        return new Response(null, { status: 204 });
      }
      const sleep = /^\/api\/cloud\/machines\/(\w+)\/sleep$/.exec(url);
      if (sleep && method === "POST") {
        if (failSleep) return json({ error: failSleep }, 503);
        machines = machines.map((m) => (m.label === sleep[1] ? { ...m, running: false } : m));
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

const row = (label: string) => within(screen.getByRole("row", { name: label }));

describe("Cloud environments", () => {
  it("lists each one with its owner, its state and the hours used this month", async () => {
    renderRoute("/cloud-environments");
    await screen.findByRole("row", { name: "aaaaaaaaaaaaaaaa" });
    expect(screen.getByText("1 of 2 running.")).toBeTruthy();
    const first = row("aaaaaaaaaaaaaaaa");
    expect(first.getByRole("link", { name: "octocat" }).getAttribute("href")).toBe("/users/1002");
    expect(first.getByText("running")).toBeTruthy();
    expect(first.getByText("3 h 20 min")).toBeTruthy();
    const idle = row("bbbbbbbbbbbbbbbb");
    expect(idle.getByRole("link", { name: "Account 1003" })).toBeTruthy();
    expect(idle.getByText("asleep")).toBeTruthy();
    expect(idle.getByText("stopped for this account")).toBeTruthy();
    // Only a running one can be put to sleep.
    expect(idle.queryByRole("button", { name: "Sleep" })).toBeNull();
  });

  it("shows each one's size, and the one chosen for its next wake", async () => {
    machines = [
      machine("aaaaaaaaaaaaaaaa", { size: "xlarge" }),
      machine("bbbbbbbbbbbbbbbb", { size: "large", running: false, running_size: null }),
      machine("cccccccccccccccc", { size: null, running: false, running_size: null }),
    ];
    renderRoute("/cloud-environments");
    await screen.findByRole("row", { name: "aaaaaaaaaaaaaaaa" });
    expect(row("aaaaaaaaaaaaaaaa").getByText("Standard, then Extra large")).toBeTruthy();
    expect(row("bbbbbbbbbbbbbbbb").getByText("Large")).toBeTruthy();
    expect(row("cccccccccccccccc").getByText("unknown")).toBeTruthy();
  });

  it("Sleep asks first, then stops the one machine", async () => {
    renderRoute("/cloud-environments");
    await screen.findByRole("row", { name: "aaaaaaaaaaaaaaaa" });
    await userEvent.click(row("aaaaaaaaaaaaaaaa").getByRole("button", { name: "Sleep" }));
    expect(calls.some((c) => c.startsWith("POST"))).toBe(false);
    await userEvent.click(within(screen.getByRole("dialog", { name: "Put Build box to sleep?" })).getByRole("button", { name: "Sleep" }));
    await waitFor(() => expect(row("aaaaaaaaaaaaaaaa").getByText("asleep")).toBeTruthy());
    expect(calls).toContain("POST /api/cloud/machines/aaaaaaaaaaaaaaaa/sleep");
    expect(await screen.findByText("Put the cloud environment to sleep")).toBeTruthy();
  });

  it("a Sleep that failed says why in its row", async () => {
    failSleep = "cloud machines are not set up here";
    renderRoute("/cloud-environments");
    await screen.findByRole("row", { name: "aaaaaaaaaaaaaaaa" });
    await userEvent.click(row("aaaaaaaaaaaaaaaa").getByRole("button", { name: "Sleep" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Put Build box to sleep?" })).getByRole("button", { name: "Sleep" }));
    expect((await row("aaaaaaaaaaaaaaaa").findByRole("alert")).textContent).toBe("cloud machines are not set up here");
    expect(row("aaaaaaaaaaaaaaaa").getByText("running")).toBeTruthy();
  });

  it("stops everyone with a reason, shows it, and lets them run again", async () => {
    renderRoute("/cloud-environments");
    await userEvent.type(await screen.findByRole("textbox", { name: "Reason for stopping everyone" }), " a provider outage ");
    await userEvent.click(screen.getByRole("button", { name: "Stop everyone" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Stop every cloud environment?" })).getByRole("button", { name: "Stop everyone" }));
    expect(await screen.findByText("Every cloud environment is stopped: a provider outage")).toBeTruthy();
    expect(calls).toContain('PUT /api/cloud/stop {"reason":"a provider outage"}');
    expect(row("aaaaaaaaaaaaaaaa").getByText("stopped for everyone")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Let them run again" }));
    expect(await screen.findByRole("button", { name: "Stop everyone" })).toBeTruthy();
    expect(calls).toContain("DELETE /api/cloud/stop");
  });

  it("stopped without a reason says only that", async () => {
    stop = { stopped: true, reason: null };
    renderRoute("/cloud-environments");
    expect(await screen.findByText("Every cloud environment is stopped.")).toBeTruthy();
  });

  it("says so when there is none", async () => {
    machines = [];
    renderRoute("/cloud-environments");
    expect(await screen.findByText("No cloud environment has been made yet.")).toBeTruthy();
  });
});
