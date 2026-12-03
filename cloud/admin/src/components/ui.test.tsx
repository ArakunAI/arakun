// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { renderRoute, stubDialog } from "../test-utils";
import { Toasts, clearToasts, toast } from "./Toasts";
import { Badge, Copy, Empty, Table } from "./ui";

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

beforeAll(stubDialog);
afterEach(() => {
  cleanup();
  clearToasts();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("Toasts", () => {
  it("shows a toast, and Dismiss removes it", async () => {
    render(<Toasts />);
    act(() => toast("Granted cloud access"));
    expect(screen.getByText("Granted cloud access")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("Granted cloud access")).toBeNull();
  });

  it("a toast leaves by itself, and only the last four show", () => {
    vi.useFakeTimers();
    render(<Toasts />);
    act(() => {
      for (let i = 1; i <= 5; i++) toast(`change ${i}`);
    });
    expect(screen.queryByText("change 1")).toBeNull();
    expect(screen.getByText("change 5")).toBeTruthy();
    act(() => void vi.advanceTimersByTime(5000));
    expect(screen.queryByText("change 5")).toBeNull();
  });
});

describe("Copy", () => {
  it("copies the value and says so", async () => {
    const user = userEvent.setup();
    render(
      <>
        <Copy value="lbl-aaa" label="Copy the label lbl-aaa" />
        <Toasts />
      </>,
    );
    await user.click(screen.getByRole("button", { name: "Copy the label lbl-aaa" }));
    expect(await screen.findByText("Copied lbl-aaa")).toBeTruthy();
    expect(await navigator.clipboard.readText()).toBe("lbl-aaa");
  });

  it("says so when the browser refuses", async () => {
    userEvent.setup();
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValueOnce(new Error("denied"));
    render(
      <>
        <Copy value="1002" label="Copy the account ID" />
        <Toasts />
      </>,
    );
    await userEvent.click(screen.getByRole("button", { name: "Copy the account ID" }));
    expect(await screen.findByText("The browser did not let the panel copy.")).toBeTruthy();
  });
});

describe("Table, Badge and Empty", () => {
  it("a table names itself and its columns", () => {
    render(
      <Table label="Users" columns={["Account", "Plan"]}>
        <tr aria-label="octocat">
          <td>octocat</td>
          <td>
            <Badge tone="error">blocked</Badge>
          </td>
        </tr>
      </Table>,
    );
    const table = within(screen.getByRole("table", { name: "Users" }));
    expect(table.getAllByRole("columnheader").map((th) => th.textContent)).toEqual(["Account", "Plan"]);
    expect(within(table.getByRole("row", { name: "octocat" })).getByText("blocked").getAttribute("data-tone")).toBe("error");
  });

  it("an empty state shows its hint", () => {
    render(<Empty hint="Try a login or an account ID.">No account matches.</Empty>);
    expect(screen.getByText("No account matches.")).toBeTruthy();
    expect(screen.getByText("Try a login or an account ID.")).toBeTruthy();
  });
});

describe("The shell", () => {
  beforeEach(() => {
    vi.stubGlobal(
      "fetch",
      vi.fn<typeof fetch>(async (input, init) => {
        const url = String(input);
        if (url === "/api/me") return json({ email: "ops@example.com" });
        if (url === "/api/machines") return json([]);
        if (url === "/api/users/1002/block" && init?.method === "PUT") return new Response(null, { status: 204 });
        if (url === "/api/users/1002")
          return json({
            user: { account_id: 1002, github_id: 583231, login: "octocat", email: "octo@example.com", plan: "free", blocked_at: null, blocked_reason: null, created_at: 1, last_seen_at: 2, machines: 0, flags: [] },
            sessions: [],
            machines: [],
            cloud_request: null,
            teams_request: null,
            artifacts_request: null,
            notices: [],
          });
        if (url === "/api/plans") return json({ plans: ["free"] });
        if (url.startsWith("/api/log")) return json({ entries: [], next: null });
        return json({ error: "not found" }, 404);
      }),
    );
  });

  it("groups the screens in the sidebar and marks the open one", async () => {
    renderRoute("/machines");
    const nav = within(await screen.findByRole("navigation", { name: "Screens" }));
    const people = within(nav.getByRole("group", { name: "People" }));
    expect(people.getAllByRole("link").map((a) => a.textContent)).toEqual(["Users", "Machines"]);
    await waitFor(() => expect(people.getByRole("link", { name: "Machines" }).getAttribute("data-status")).toBe("active"));
    expect(within(nav.getByRole("group", { name: "Requests" })).getAllByRole("link")).toHaveLength(4);
    expect(screen.getByText("ops@example.com")).toBeTruthy();
  });

  it("a change that worked says so in a toast", async () => {
    renderRoute("/users/1002");
    await userEvent.click(await screen.findByRole("button", { name: "Block" }));
    await userEvent.click(within(screen.getByRole("dialog", { name: "Block account 1002?" })).getByRole("button", { name: "Block" }));
    expect(await screen.findByText("Blocked the account")).toBeTruthy();
  });
});
