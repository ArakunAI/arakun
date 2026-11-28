import { QueryClient } from "@tanstack/react-query";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fakeLink, renderScreen } from "../test/screen";
import { Computers } from "./computers";

afterEach(() => {
  delete (globalThis as any).RELAY;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("computers", () => {
  it("says the account host is unreachable at once, without retrying", async () => {
    const boot = vi.fn(() => Promise.reject(new Error("down")));
    (globalThis as any).RELAY = { boot, unreachable: () => "Could not reach h.", sentence: () => "" };
    // The page's own client, with Query's default retries: meQuery turns them off.
    await renderScreen(<Computers />, "/computers", fakeLink(), undefined, new QueryClient());
    expect(await screen.findByText("Could not reach h.", undefined, { timeout: 500 })).toBeTruthy();
    expect(boot).toHaveBeenCalledTimes(1);
  });

  it("deletes the cloud environment, not only its place on the account, when its row is removed", async () => {
    const machines = [
      { label: "m1", name: "MacBook Pro", pub: "A", online: true },
      { label: "abcdefghijklmnop", name: "Cloud", pub: "C", kind: "server", last_seen_at: 1 },
    ];
    const forgetMachine = vi.fn(async () => ({ ok: true }));
    (globalThis as any).RELAY = {
      boot: async () => ({ screen: "ok", me: { login: "me", flags: ["cloud"], notices: [] }, machines }),
      machines: async () => ({ list: machines }),
      forgetMachine,
      removeQuestion: (name: string) => `Remove ${name}?`,
      sentence: () => "",
    };
    const sent: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const method = init?.method ?? "GET";
        if (method !== "GET") {
          sent.push(`${method} ${url}`);
          return new Response(null, { status: 204 });
        }
        if (url === "/cloud/machines") return Response.json([{ label: "abcdefghijklmnop", name: "Cloud", running: false, snapshot: true, last_active: null, task_ms: 0, stopped: null }]);
        if (url === "/cloud/usage") return Response.json({ month: "2026-11", used_ms: 0, allowance_ms: 1, left_ms: 1, task_cap_ms: 1, stopped: null, message: null });
        return new Response(null, { status: 404 });
      }),
    );
    const asked = vi.spyOn(window, "confirm").mockReturnValue(true);
    await renderScreen(<Computers />, "/computers", fakeLink());
    // The row in the list, then the one in the Cloud group: the first is the server's.
    await screen.findByText("Cloud environment");
    fireEvent.click(screen.getAllByLabelText("Remove Cloud")[0]!);
    await waitFor(() => expect(sent).toEqual(["DELETE /cloud/machines/abcdefghijklmnop"]));
    expect(asked).toHaveBeenCalledWith("Remove Cloud? Its files and sessions go with it.");
    expect(forgetMachine).not.toHaveBeenCalled();
  });

  describe("run limit", () => {
    const boot = () => {
      const machines = [{ label: "abcdefghijklmnop", name: "Cloud", pub: "C", kind: "server", last_seen_at: 1 }];
      (globalThis as any).RELAY = {
        boot: async () => ({ screen: "ok", me: { login: "me", flags: ["cloud"], notices: [] }, machines }),
        machines: async () => ({ list: machines }),
        sentence: () => "",
      };
    };
    const env = (over: Record<string, unknown> = {}) => ({
      label: "abcdefghijklmnop",
      name: "Cloud",
      running: true,
      snapshot: true,
      last_active: null,
      task_ms: 0,
      stopped: null,
      run_limit_minutes: 120,
      run_limit_default: true,
      ...over,
    });
    // The service: GET answers `state`; PUT keeps what it was sent and answers the new state.
    const serve = (state: Record<string, unknown>, put?: (minutes: unknown) => Response) => {
      const sent: { url: string; body: unknown }[] = [];
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string, init?: RequestInit) => {
          if (init?.method === "PUT") {
            const body = JSON.parse(String(init.body)) as { minutes: unknown };
            sent.push({ url, body });
            if (put) return put(body.minutes);
            state = { ...state, run_limit_minutes: body.minutes, run_limit_default: false };
            return Response.json(state);
          }
          if (url === "/cloud/machines") return Response.json([state]);
          if (url === "/cloud/usage") return Response.json({ month: "2026-11", used_ms: 0, allowance_ms: 72e6, left_ms: 72e6, task_cap_ms: 72e5, stopped: null, message: null });
          return new Response(null, { status: 404 });
        }),
      );
      return sent;
    };
    const chip = (name: string) => screen.getByRole("button", { name });

    it("marks the plan's default until the owner picks, then shows what the service answers", async () => {
      boot();
      const sent = serve(env());
      await renderScreen(<Computers />, "/computers", fakeLink());
      await screen.findByRole("group", { name: "Sleep after" });
      expect(chip("2 h (plan default)").getAttribute("aria-pressed")).toBe("true");
      for (const name of ["1 h", "4 h", "8 h", "No limit"]) expect(chip(name).getAttribute("aria-pressed")).toBe("false");
      expect(screen.queryByText("An agent that gets stuck can use all of this month's hours.")).toBeNull();

      fireEvent.click(chip("8 h"));
      await waitFor(() => expect(chip("8 h").getAttribute("aria-pressed")).toBe("true"));
      expect(sent).toEqual([{ url: "/cloud/machines/abcdefghijklmnop/run-limit", body: { minutes: 480 } }]);
      // Chosen now: no chip says it is the plan's.
      expect(screen.queryByText(/plan default/)).toBeNull();
      expect(chip("2 h").getAttribute("aria-pressed")).toBe("false");
    });

    it("warns while no limit is chosen", async () => {
      boot();
      const sent = serve(env({ run_limit_minutes: 240, run_limit_default: false }));
      await renderScreen(<Computers />, "/computers", fakeLink());
      await screen.findByRole("group", { name: "Sleep after" });
      expect(screen.queryByText("An agent that gets stuck can use all of this month's hours.")).toBeNull();
      fireEvent.click(chip("No limit"));
      expect(await screen.findByText("An agent that gets stuck can use all of this month's hours.")).toBeTruthy();
      expect(sent.map((s) => s.body)).toEqual([{ minutes: null }]);
      expect(chip("No limit").getAttribute("aria-pressed")).toBe("true");
    });

    it("gives a plan default the owner cannot choose its own chip", async () => {
      boot();
      serve(env({ run_limit_minutes: 45 }));
      await renderScreen(<Computers />, "/computers", fakeLink());
      await screen.findByRole("group", { name: "Sleep after" });
      expect(chip("45 min (plan default)").getAttribute("aria-pressed")).toBe("true");
    });

    it("says the service's reason when the change is refused, and keeps the old choice", async () => {
      boot();
      serve(env({ run_limit_minutes: 60, run_limit_default: false }), () => Response.json({ error: "expected a run limit" }, { status: 400 }));
      await renderScreen(<Computers />, "/computers", fakeLink());
      await screen.findByRole("group", { name: "Sleep after" });
      fireEvent.click(chip("4 h"));
      expect(await screen.findByText("expected a run limit")).toBeTruthy();
      expect(chip("1 h").getAttribute("aria-pressed")).toBe("true");
    });

    it("explains a stop at the task cap with the machine's run limit, not the plan's", async () => {
      boot();
      serve(env({ running: false, stopped: "task_cap", run_limit_minutes: 240, run_limit_default: false }));
      await renderScreen(<Computers />, "/computers", fakeLink());
      // The plan's cap in /cloud/usage is 2 hours; the machine's own is 4.
      expect(await screen.findByText("Stopped after 4 hours, the most one task may run. Wake it to go on.")).toBeTruthy();
    });

    it("leaves the choice out for a service from before the run limit", async () => {
      boot();
      serve(env({ run_limit_minutes: undefined, run_limit_default: undefined }));
      await renderScreen(<Computers />, "/computers", fakeLink());
      await screen.findByText("Awake");
      expect(screen.queryByRole("group", { name: "Sleep after" })).toBeNull();
    });
  });
});
