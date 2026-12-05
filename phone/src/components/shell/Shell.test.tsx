import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, createRootRoute, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LinkContext } from "../../../../mobile/src/lib/link";
import type { LinkState } from "../../../../mobile/src/lib/model";
import { detectWay, resetStart } from "../../../../mobile/src/lib/start";
import { SessionList } from "../../routes/list";
import { SessionScreen } from "../../routes/session";
import { validateSessionSearch } from "../session/sheetNav";
import { fakeLink, type FakeLink, widthIs } from "../../test/screen";
import { Shell } from "./Shell";

const now = Math.floor(Date.now() / 1000);
const row = (id: string, status: string, over = {}) => ({ id, title: `t-${id}`, agent: "claude", status, project: "p", env: "main", updated: now - 60, ...over });
const inbox = [row("a", "needs_input"), row("b", "working"), row("c", "idle"), row("d", "error")] as LinkState["inbox"];

/** The account host, signed in as `rik`, with two computers. */
async function account() {
  (globalThis as any).RELAY = {
    forgetOldPairing() {},
    detect: async () => "account",
    boot: async () => ({ screen: "ok", me: { login: "rik", notices: [] }, machines: [] }),
    machines: async () => ({ list: [{ label: "m1", name: "MacBook Pro", pub: "A", online: true }, { label: "m2", name: "Build box", pub: "B", kind: "server" }] }),
    scoped: (key: string) => key,
    removeQuestion: (name: string) => `Remove ${name}?`,
  };
  await detectWay();
}

const tick = () => act(() => new Promise((r) => setTimeout(r, 0)));

// The shell around the page's routes: the list and the session are the real
// screens, the rest say their path.
async function renderShell(path: string, link: FakeLink) {
  const root = createRootRoute({ component: Shell });
  const plain = ["/computers", "/settings", "/usage", "/new"].map((p) =>
    createRoute({ getParentRoute: () => root, path: p, component: () => <div>{p}</div> }),
  );
  const router = createRouter({
    routeTree: root.addChildren([
      createRoute({ getParentRoute: () => root, path: "/inbox", component: SessionList }),
      createRoute({ getParentRoute: () => root, path: "/s/$session", component: SessionScreen, validateSearch: validateSessionSearch }),
      ...plain,
    ]),
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  await router.load();
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const out = render(
    <StrictMode>
      <QueryClientProvider client={qc}>
        <LinkContext.Provider value={link}>
          <RouterProvider router={router} />
        </LinkContext.Provider>
      </QueryClientProvider>
    </StrictMode>,
  );
  await tick();
  return { ...out, router };
}


const names = (els: HTMLElement[]) => els.map((e) => e.getAttribute("aria-label") || e.textContent);

beforeEach(() => {
  localStorage.clear();
  (globalThis as any).RELAY = { scoped: (key: string) => key };
});
afterEach(() => {
  resetStart();
  vi.unstubAllGlobals();
  delete (globalThis as any).RELAY;
});

describe("the shell on a phone", () => {
  it("has the one list: the computer as the title, the account button and the + at the bottom", async () => {
    widthIs(390);
    await account();
    await renderShell("/inbox", fakeLink({ inbox, host: "MacBook Pro", places: [{ path: "/w", project: "p" }] }));
    expect(screen.queryByRole("navigation", { name: "Tabs" })).toBeNull();
    // Two computers on the account: the title switches between them.
    expect(await screen.findByRole("button", { name: "MacBook Pro, switch computer" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Account" })).toBeTruthy();
    const plus = screen.getByRole("button", { name: "New session" }) as HTMLButtonElement;
    expect(plus.className).toBe("fab");
    expect(plus.disabled).toBe(false);
    // What needs you first, then the rest under their project.
    const heads = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(heads).toEqual(["Needs you · 2", "p"]);
    expect(screen.getByRole("searchbox", { name: "Search sessions" })).toBeTruthy();
  });

  it("switches computers from the title, with nothing else in its menu", async () => {
    widthIs(390);
    await account();
    await renderShell("/inbox", fakeLink({ inbox, host: "MacBook Pro" }));
    fireEvent.click(await screen.findByRole("button", { name: "MacBook Pro, switch computer" }));
    const menu = await screen.findByRole("menu");
    expect(names(within(menu).getAllByRole("menuitem"))).toEqual(["MacBook Pro", "Build box"].map((n) => expect.stringContaining(n)));
  });

  it("has a plain title on the computer's own server", async () => {
    widthIs(390);
    await renderShell("/inbox", fakeLink({ inbox, host: "MacBook Pro" }));
    expect(screen.getByRole("heading", { level: 1, name: "MacBook Pro" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /switch computer/ })).toBeNull();
  });

  it("turns the + off while no computer is connected", async () => {
    widthIs(390);
    await renderShell("/inbox", fakeLink({ inbox, connected: false, places: [{ path: "/w", project: "p" }] }));
    expect((screen.getByRole("button", { name: "New session" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("opens the account sheet with the account, the computers, Plan limits, Settings and Reconnect", async () => {
    widthIs(390);
    await account();
    const { router } = await renderShell("/inbox", fakeLink({ inbox, host: "MacBook Pro" }));
    const button = screen.getByRole("button", { name: "Account" });
    await within(button).findByText("R");
    fireEvent.click(button);
    const sheet = screen.getByRole("dialog", { name: "rik" });
    expect(sheet.getAttribute("aria-modal")).toBe("true");
    expect(await within(sheet).findByRole("button", { name: /Build box/ })).toBeTruthy();
    for (const row of ["Plan limits", "Settings", "Reconnect", "Sign out", "Manage computers"]) expect(within(sheet).getByRole("button", { name: new RegExp(row) })).toBeTruthy();
    // Escape closes it, and the focus goes back to the button.
    expect(sheet.contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(button);
    // Plan limits opens over the list.
    fireEvent.click(button);
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: /Plan limits/ }));
    await tick();
    expect(router.state.location.pathname).toBe("/usage");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("reconnects from the account sheet", async () => {
    widthIs(390);
    const link = fakeLink({ inbox, host: "MacBook Pro" });
    link.retryNow = vi.fn();
    await renderShell("/inbox", link);
    fireEvent.click(screen.getByRole("button", { name: "Account" }));
    const sheet = screen.getByRole("dialog", { name: "This phone" });
    expect(within(sheet).queryByRole("button", { name: /Sign out/ })).toBeNull();
    fireEvent.click(within(sheet).getByRole("button", { name: "Reconnect" }));
    expect(link.retryNow).toHaveBeenCalled();
  });

  it("opens a session over the list, and Back returns to the list as it was", async () => {
    widthIs(390);
    const link = fakeLink({ inbox, host: "MacBook Pro" });
    const { router, container } = await renderShell("/inbox", link);
    const list = container.querySelector(".pane.base")!;
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "t-b" } });
    fireEvent.click(screen.getByRole("button", { name: /t-b/ }));
    await tick();
    expect(router.state.location.pathname).toBe("/s/b");
    // The list stays under the session, out of reach, with what was typed.
    expect(container.querySelector(".pane.base")).toBe(list);
    expect(list.hasAttribute("inert")).toBe(true);
    expect(container.querySelector(".pane.over .screen")).toBeTruthy();
    await act(async () => router.history.back());
    await tick();
    expect(router.state.location.pathname).toBe("/inbox");
    expect(container.querySelector(".pane.over")).toBeNull();
    expect(container.querySelector(".pane.base")).toBe(list);
    expect(list.hasAttribute("inert")).toBe(false);
    expect((screen.getByRole("searchbox") as HTMLInputElement).value).toBe("t-b");
  });
});

describe("the shell on a tablet", () => {
  it("has a rail with Sessions, Plan limits and Settings, the +, then a tile per live session", async () => {
    widthIs(834);
    await renderShell("/inbox", fakeLink({ inbox }));
    const rail = screen.getByRole("navigation", { name: "Tabs" });
    const buttons = names(within(rail).getAllByRole("button"));
    expect(buttons.slice(0, 4)).toEqual(["Sessions", "Plan limits", "Settings", "New session"]);
    expect(buttons).toContain("t-a, needs you");
    expect(buttons).toContain("t-d, needs you");
    expect(buttons).toContain("t-b, working");
    // A session that ended is no tile.
    expect(buttons.some((b) => b?.startsWith("t-c"))).toBe(false);
    // The list fills the rest, with no account button or + of its own.
    expect(screen.getByRole("heading", { level: 1, name: "Sessions" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Account" })).toBeNull();
    expect(screen.getAllByRole("button", { name: "New session" })).toHaveLength(1);
  });

  it("opens a session from its tile next to the rail", async () => {
    widthIs(834);
    const link = fakeLink({ inbox });
    const { router } = await renderShell("/inbox", link);
    fireEvent.click(screen.getByRole("button", { name: "t-b, working" }));
    await tick();
    expect(router.state.location.pathname).toBe("/s/b");
    expect(screen.getByRole("navigation", { name: "Tabs" })).toBeTruthy();
    expect(link.sent.filter((m) => (m as { type: string }).type === "open")).toEqual([{ type: "open", session: "b" }]);
  });
});

describe("the shell on a desktop", () => {
  it("has a sidebar with Sessions, Plan limits, Settings, New session and the sessions by state", async () => {
    widthIs(1440);
    await account();
    await renderShell("/s/b", fakeLink({ inbox, host: "MacBook Pro" }));
    const side = screen.getByRole("complementary");
    const tabs = within(side).getByRole("navigation", { name: "Tabs" });
    expect(names(within(tabs).getAllByRole("button"))).toEqual(["Sessions", "Plan limits", "Settings"]);
    const list = within(side).getByRole("region", { name: "Sessions" });
    const heads = [...list.querySelectorAll("h2")].map((h) => h.textContent);
    expect(heads).toEqual(["Needs you", "Working", "Done"]);
    expect(within(list).getAllByRole("button")[0].textContent).toContain("New session");
    expect(within(list).getByRole("button", { name: /t-b/ }).getAttribute("aria-current")).toBe("page");
    // The open session is the page: the Sessions tab is lit but not current too.
    expect(document.querySelectorAll('[aria-current="page"]')).toHaveLength(1);
    expect(within(tabs).getByRole("button", { name: "Sessions" }).getAttribute("aria-current")).toBeNull();
    // The account at the bottom, and the computer picker opens the list of computers.
    // The account comes from the boot answer, which may still be on its way.
    expect(await within(side).findByText("rik")).toBeTruthy();
    expect(within(side).getByRole("button", { name: "Sign out" })).toBeTruthy();
    fireEvent.click(within(side).getByRole("button", { name: /MacBook Pro/ }));
    const menu = await screen.findByRole("menu");
    expect(await within(menu).findByText("Build box")).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Remove Build box" })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Sign out" })).toBeTruthy();
  });

  it("has no account and a plain computer label on the computer's own server", async () => {
    widthIs(1440);
    await renderShell("/s/b", fakeLink({ inbox, host: "MacBook Pro" }));
    const side = screen.getByRole("complementary");
    expect(within(side).queryByRole("button", { name: "Sign out" })).toBeNull();
    expect(within(side).getByText("MacBook Pro")).toBeTruthy();
    expect(within(side).queryByRole("button", { name: /MacBook Pro/ })).toBeNull();
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("shows the first session that needs you when none is open", async () => {
    widthIs(1440);
    const { router } = await renderShell("/inbox", fakeLink({ inbox }));
    await tick();
    expect(router.state.location.pathname).toBe("/s/a");
  });

  it("shows the list once the first session has opened, with no jump back to it", async () => {
    widthIs(1440);
    const { router } = await renderShell("/inbox", fakeLink({ inbox }));
    await tick();
    expect(router.state.location.pathname).toBe("/s/a");
    const tabs = within(screen.getByRole("complementary")).getByRole("navigation", { name: "Tabs" });
    fireEvent.click(within(tabs).getByRole("button", { name: "Sessions" }));
    await tick();
    await tick();
    expect(router.state.location.pathname).toBe("/inbox");
    expect(screen.getByRole("heading", { level: 1, name: "Sessions" })).toBeTruthy();
    expect(within(tabs).getByRole("button", { name: "Sessions" }).getAttribute("aria-current")).toBe("page");
    // Back to the list from another session shows the list too.
    fireEvent.click(within(screen.getByRole("complementary")).getByRole("button", { name: /t-b/ }));
    await tick();
    expect(router.state.location.pathname).toBe("/s/b");
    await act(async () => router.history.back());
    await tick();
    await tick();
    expect(router.state.location.pathname).toBe("/inbox");
    expect(screen.getByRole("heading", { level: 1, name: "Sessions" })).toBeTruthy();
  });

  it("shows the list, not a session, when the page lands on a session first", async () => {
    widthIs(1440);
    const { router } = await renderShell("/s/b", fakeLink({ inbox }));
    await act(() => router.navigate({ to: "/inbox" }));
    await tick();
    expect(router.state.location.pathname).toBe("/inbox");
    expect(screen.getByRole("heading", { level: 1, name: "Sessions" })).toBeTruthy();
  });

  it("puts the focus in the computer menu and takes it back to the picker on Escape", async () => {
    widthIs(1440);
    await account();
    await renderShell("/s/b", fakeLink({ inbox, host: "MacBook Pro" }));
    const side = screen.getByRole("complementary");
    const picker = within(side).getByRole("button", { name: /MacBook Pro/ });
    fireEvent.click(picker);
    const menu = await screen.findByRole("menu");
    await within(menu).findByText("Build box");
    await tick();
    const items = within(menu).getAllByRole("menuitem");
    expect(document.activeElement).toBe(items[0]);
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(items[1]);
    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(items[items.length - 1]);
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(picker);
  });

  it("says to pick one when nothing needs you", async () => {
    widthIs(1440);
    const { router } = await renderShell("/inbox", fakeLink({ inbox: [row("b", "working")] as never }));
    expect(screen.getByText("Pick a session on the left.")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/inbox");
  });

  it("goes from one session to another in the pane, closing the first, with the sidebar kept", async () => {
    widthIs(1440);
    const link = fakeLink({ inbox });
    await renderShell("/s/a", link);
    const side = screen.getByRole("complementary");
    fireEvent.click(within(side).getByRole("button", { name: /t-b/ }));
    await tick();
    expect(screen.getByRole("complementary")).toBe(side);
    const told = link.sent.map((m) => (m as { type: string; session?: string }).type + ((m as { session?: string }).session ?? ""));
    expect(told).toEqual(["opena", "openb"]);
    expect(link.getState().session?.id).toBe("b");
  });
});
