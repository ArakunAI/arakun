// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { clearToasts } from "../components/Toasts";
import { renderRoute, stubDialog } from "../test-utils";
import type { WidgetReport } from "../types";

const NOW = Math.floor(Date.now() / 1000);

function report(id: number, over: Partial<WidgetReport> = {}): WidgetReport {
  return { id, widget_id: "mrvn/deploy-board", version: "0.4.1", reason: "misleading", created_at: NOW - 600, closed_at: null, closed_by: null, version_pulled: null, widget_pulled: null, ...over };
}

let reports: WidgetReport[];
const calls: string[] = [];

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

beforeAll(stubDialog);
beforeEach(() => {
  calls.length = 0;
  reports = [report(1), report(2, { widget_id: "ada/clock", version: "1.0.0", reason: "broken", closed_at: NOW - 60, closed_by: "ops@example.com" })];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      calls.push(`${method} ${url}${init?.body ? ` ${String(init.body)}` : ""}`);
      if (url === "/api/me") return json({ email: "ops@example.com" });
      if (url === "/api/widgets/reports") return json({ reports, open: reports.filter((r) => r.closed_at === null).length });
      const close = /^\/api\/widgets\/reports\/(\d+)\/close$/.exec(url);
      if (close && method === "PUT") {
        reports = reports.map((r) => (r.id === Number(close[1]) ? { ...r, closed_at: NOW, closed_by: "ops@example.com" } : r));
        return new Response(null, { status: 204 });
      }
      const pull = /^\/api\/widgets\/mrvn\/deploy-board(\/0\.4\.1)?\/pull$/.exec(url);
      if (pull && method === "PUT") {
        const { reason } = JSON.parse(String(init!.body)) as { reason: string };
        reports = reports.map((r) => (r.id === 1 ? { ...r, ...(pull[1] ? { version_pulled: reason } : { widget_pulled: reason }) } : r));
        return new Response(null, { status: 204 });
      }
      if (pull && method === "DELETE") {
        reports = reports.map((r) => (r.id === 1 ? { ...r, ...(pull[1] ? { version_pulled: null } : { widget_pulled: null }) } : r));
        return new Response(null, { status: 204 });
      }
      return json({ error: "no such widget" }, 404);
    }),
  );
});
afterEach(() => {
  cleanup();
  clearToasts();
  vi.unstubAllGlobals();
});

const open = () => within(screen.getByRole("listitem", { name: "mrvn/deploy-board 0.4.1" }));

describe("Widget reports", () => {
  it("shows the open reports, and the decided ones on their tab", async () => {
    renderRoute("/widgets");
    await screen.findByRole("listitem", { name: "mrvn/deploy-board 0.4.1" });
    expect(open().getByText("misleading")).toBeTruthy();
    expect(screen.queryByRole("listitem", { name: "ada/clock 1.0.0" })).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Decided" }));
    const decided = within(await screen.findByRole("listitem", { name: "ada/clock 1.0.0" }));
    expect(decided.getByText(/decided by ops@example.com/)).toBeTruthy();
    expect(decided.queryByRole("button", { name: "Mark decided" })).toBeNull();
  });

  it("pulls a version only with a reason, and lists it again", async () => {
    renderRoute("/widgets");
    await screen.findByRole("listitem", { name: "mrvn/deploy-board 0.4.1" });
    expect((open().getByRole("button", { name: "Pull version" }) as HTMLButtonElement).disabled).toBe(true);
    await userEvent.type(open().getByRole("textbox", { name: "Reason for pulling" }), "misleads about what it reads");
    await userEvent.click(open().getByRole("button", { name: "Pull version" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Pull mrvn/deploy-board 0.4.1?" })).getByRole("button", { name: "Pull version" }));
    expect(await open().findByText("This version is pulled: misleads about what it reads")).toBeTruthy();
    expect(calls).toContain('PUT /api/widgets/mrvn/deploy-board/0.4.1/pull {"reason":"misleads about what it reads"}');
    await userEvent.click(open().getByRole("button", { name: "List version again" }));
    await waitFor(() => expect(open().queryByText(/This version is pulled/)).toBeNull());
    expect(calls).toContain("DELETE /api/widgets/mrvn/deploy-board/0.4.1/pull");
  });

  it("pulls the whole widget on its own path", async () => {
    renderRoute("/widgets");
    await screen.findByRole("listitem", { name: "mrvn/deploy-board 0.4.1" });
    await userEvent.type(open().getByRole("textbox", { name: "Reason for pulling" }), "the author asked");
    await userEvent.click(open().getByRole("button", { name: "Pull widget" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Pull every version of mrvn/deploy-board?" })).getByRole("button", { name: "Pull widget" }));
    expect(await open().findByText("The widget is pulled: the author asked")).toBeTruthy();
    expect(calls).toContain('PUT /api/widgets/mrvn/deploy-board/pull {"reason":"the author asked"}');
  });

  it("Mark decided moves the report to the other tab", async () => {
    renderRoute("/widgets");
    await userEvent.click(within(await screen.findByRole("listitem", { name: "mrvn/deploy-board 0.4.1" })).getByRole("button", { name: "Mark decided" }));
    expect(await screen.findByText("No report is open.")).toBeTruthy();
    expect(calls).toContain("PUT /api/widgets/reports/1/close");
  });
});
