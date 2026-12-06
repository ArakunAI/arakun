import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Access, CLOUD_PRIVACY_URL, CLOUD_TERMS_URL, type CloudMachine, type Usage } from "../../../mobile/src/lib/cloud";
import { CloudGroup } from "./CloudGroup";

let access: Access;
let machines: CloudMachine[];
let usage: Usage;
let sent: { url: string; method: string; body: unknown }[];
let answer: Response | null;

const cloud = (over: Partial<CloudMachine> = {}): CloudMachine => ({
  label: "abcdefghijklmnop",
  name: "Cloud",
  running: false,
  snapshot: true,
  last_active: null,
  task_ms: 0,
  stopped: null,
  ...over,
});

beforeEach(() => {
  sent = [];
  answer = null;
  access = { status: "none", requested_at: null, decided_at: null, retry_at: null, terms: "2026-12-03" };
  machines = [];
  usage = { month: "2026-11", used_ms: 0, allowance_ms: 20 * 3_600_000, left_ms: 20 * 3_600_000, task_cap_ms: 2 * 3_600_000, stopped: null, message: null };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method !== "GET") {
        sent.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
        if (answer) return answer;
        if (url === "/cloud/access") return Response.json({ ...access, status: "pending", requested_at: 2 }, { status: 201 });
        if (url === "/cloud/machines") return Response.json(cloud({ snapshot: false }), { status: 201 });
        return new Response(null, { status: 204 });
      }
      if (url === "/cloud/access") return Response.json(access);
      if (url === "/cloud/machines") return Response.json(machines);
      if (url === "/cloud/usage") return Response.json(usage);
      return new Response(null, { status: 404 });
    }),
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const mount = (flagged: boolean) =>
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <CloudGroup flagged={flagged} />
    </QueryClientProvider>,
  );

describe("CloudGroup", () => {
  it("asks for access without the flag, with the reason typed", async () => {
    mount(false);
    const field = await screen.findByLabelText("What you would use it for");
    fireEvent.change(field, { target: { value: "  long refactors  " } });
    fireEvent.click(screen.getByText("Ask for access"));
    await screen.findByText(/You asked for access/);
    expect(sent).toEqual([{ url: "/cloud/access", method: "POST", body: { reason: "long refactors", terms: "2026-12-03" } }]);
    expect(screen.queryByText("Ask for access")).toBeNull();
    expect(fetch).not.toHaveBeenCalledWith("/cloud/machines", expect.anything());
  });

  it("links to the terms and the privacy text it agrees to", async () => {
    mount(false);
    const terms = await screen.findByRole("link", { name: "Read the terms" });
    expect(terms.getAttribute("href")).toBe(CLOUD_TERMS_URL);
    expect(screen.getByRole("link", { name: "Read what is kept" }).getAttribute("href")).toBe(CLOUD_PRIVACY_URL);
    expect(screen.getByText(/Asking means you agree/)).toBeTruthy();
  });

  it("sends no terms to a service that names none", async () => {
    access = { status: "none", requested_at: null, decided_at: null, retry_at: null };
    mount(false);
    fireEvent.click(await screen.findByText("Ask for access"));
    await screen.findByText(/You asked for access/);
    expect(sent).toEqual([{ url: "/cloud/access", method: "POST", body: {} }]);
  });

  it("asks again with the terms in force after they changed", async () => {
    access = { ...access, terms: "2026-01-01" };
    mount(false);
    const ask = await screen.findByText("Ask for access");
    // The terms change after the page read them.
    access = { ...access, terms: "2026-12-03" };
    answer = Response.json({ error: "The terms for cloud environments changed. Read them again, then ask.", ...access }, { status: 409 });
    fireEvent.click(ask);
    await screen.findByText(/terms for cloud environments changed/);
    answer = null;
    // The page reads the access again, so the next try sends the new version.
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.filter(([url, init]) => url === "/cloud/access" && !init?.method).length).toBe(2));
    fireEvent.click(screen.getByText("Ask for access"));
    await screen.findByText(/You asked for access/);
    expect(sent.map((s) => (s.body as { terms?: string }).terms)).toEqual(["2026-01-01", "2026-12-03"]);
  });

  it("says when a declined account may ask again", async () => {
    access = { status: "declined", requested_at: 1, decided_at: 2, retry_at: Date.now() / 1000 + 86_400 - 5 };
    mount(false);
    await screen.findByText("Not this time. You can ask again in 1 day.");
    expect(screen.queryByText("Ask for access")).toBeNull();
  });

  it("says a GitHub account is needed instead of asking", async () => {
    access = { ...access, github: false };
    mount(false);
    await screen.findByText(/need a GitHub account linked/);
    expect(screen.queryByText("Ask for access")).toBeNull();
  });

  it("says a GitHub account is needed when making one is refused for it", async () => {
    answer = Response.json({ error: "github required" }, { status: 403 });
    mount(true);
    fireEvent.click(await screen.findByText("Make one"));
    await screen.findByText(/need a GitHub account linked/);
  });

  it("makes a cloud environment and shows the hours left", async () => {
    mount(true);
    await screen.findByText("20 hours of 20 hours left this month");
    fireEvent.click(screen.getByText("Make one"));
    await screen.findByText(/Starting/);
    expect(sent).toEqual([{ url: "/cloud/machines", method: "POST", body: {} }]);
  });

  it("lists every environment by name, and makes another while the plan has room", async () => {
    machines = [cloud({ name: "Builder" }), cloud({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2", running: true })];
    usage = { ...usage, max_machines: 3 };
    mount(true);
    await screen.findByText("Cloud 2");
    expect(screen.getByText("Builder")).toBeTruthy();
    expect(screen.getByText("2 of 3 made. They share this month's hours.")).toBeTruthy();
    fireEvent.click(screen.getByText("Make another"));
    await waitFor(() => expect(sent).toEqual([{ url: "/cloud/machines", method: "POST", body: {} }]));
    // Each environment has its own buttons, named for it.
    expect(screen.getByLabelText("Remove Cloud 2")).toBeTruthy();
    expect(screen.getByLabelText("Remove Builder")).toBeTruthy();
  });

  it("offers no new environment once the account has the plan's count", async () => {
    machines = [cloud(), cloud({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2" }), cloud({ label: "cccccccccccccccc", name: "Cloud 3" })];
    usage = { ...usage, max_machines: 3 };
    mount(true);
    await screen.findByText("Cloud 3");
    expect(screen.queryByText("Make another")).toBeNull();
    expect(screen.queryByText("Make one")).toBeNull();
  });

  it("shows the service's reason when it refuses another", async () => {
    machines = [cloud()];
    usage = { ...usage, max_machines: 2 };
    answer = Response.json({ error: "This account has 2 cloud environments, the most it may have. Remove one to make another.", max_machines: 2 }, { status: 403 });
    mount(true);
    fireEvent.click(await screen.findByText("Make another"));
    await screen.findByText(/the most it may have/);
  });

  it("asks for the list again after a refusal, so one made elsewhere shows", async () => {
    machines = [cloud()];
    usage = { ...usage, max_machines: 2 };
    answer = Response.json({ error: "This account has 2 cloud environments, the most it may have. Remove one to make another.", max_machines: 2 }, { status: 403 });
    mount(true);
    fireEvent.click(await screen.findByText("Make another"));
    machines = [cloud(), cloud({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2" })];
    await screen.findByText("Cloud 2");
    expect(screen.queryByText("Make another")).toBeNull();
    // The reason stays after the row that offered it goes.
    expect(screen.getByText(/the most it may have/)).toBeTruthy();
  });

  it("wakes an environment stopped at the task cap, and says why it stopped", async () => {
    machines = [cloud({ stopped: "task_cap" })];
    mount(true);
    await screen.findByText("Stopped after 2 hours, the most one task may run. Wake it to go on.");
    fireEvent.click(screen.getByText("Wake"));
    await waitFor(() => expect(sent).toEqual([{ url: "/cloud/machines/abcdefghijklmnop/wake", method: "POST", body: undefined }]));
  });

  it("offers no wake while the month's hours are used, and shows the service's reason", async () => {
    const message = "This account used its 20 hours of cloud time for this month.";
    machines = [cloud({ stopped: "allowance_used" })];
    usage = { ...usage, used_ms: usage.allowance_ms, left_ms: 0, stopped: "allowance_used", message };
    mount(true);
    expect((await screen.findAllByText(message)).length).toBeGreaterThan(0);
    expect(screen.queryByText("Wake")).toBeNull();
    expect(screen.getByText("0 minutes of 20 hours left this month")).toBeTruthy();
  });

  it("shows the service's reason when a stop fails", async () => {
    machines = [cloud({ running: true })];
    answer = Response.json({ error: "no such cloud machine" }, { status: 404 });
    mount(true);
    fireEvent.click(await screen.findByText("Stop"));
    await screen.findByText("no such cloud machine");
  });

  it("shows nothing where cloud environments are not set up", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Response.json({ error: "cloud machines are not set up here" }, { status: 503 })));
    const { container } = mount(true);
    await new Promise((r) => setTimeout(r, 20));
    expect(container.textContent).toBe("");
  });
});
