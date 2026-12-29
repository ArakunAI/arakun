// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SANDBOX as WORKER_SANDBOX } from "../../worker/sandbox";
import { SANDBOX } from "../api";
import { renderRoute } from "../test-utils";

const ID = "abcdefghijklmnopqrstuvwx";
const calls: string[] = [];
let answer: () => Response;

beforeEach(() => {
  calls.length = 0;
  window.scrollTo = () => {};
  // jsdom has no modal <dialog> methods.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input) => {
      calls.push(String(input));
      return answer();
    }),
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("a shared artifact", () => {
  it("shows its title and frames the page in a sandbox without an origin", async () => {
    answer = () => Response.json({ id: ID, title: "Quarterly numbers", size: 10, created_at: 1700000000 });
    renderRoute(`/${ID}`);
    expect(await screen.findByRole("heading", { name: "Quarterly numbers" })).toBeTruthy();
    expect(calls).toEqual([`/api/shares/${ID}`]);
    const frame = screen.getByTitle("Quarterly numbers") as HTMLIFrameElement;
    expect(frame.getAttribute("src")).toBe(`/raw/${ID}`);
    expect(frame.getAttribute("sandbox")).toBe(SANDBOX);
    expect(SANDBOX).not.toContain("allow-same-origin");
    expect(screen.getByText("Made and shared by someone using Arakun")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Open full page" }).getAttribute("href")).toBe(`/raw/${ID}`);
    expect(document.title).toBe("Quarterly numbers · Arakun");
  });

  it("frames with the list the Worker sends", () => {
    expect(SANDBOX).toBe(WORKER_SANDBOX);
  });

  it("says so when the link shows nothing", async () => {
    answer = () => Response.json({ error: "no such shared artifact" }, { status: 404 });
    renderRoute(`/${ID}`);
    expect(await screen.findByRole("heading", { name: "Nothing is shared at this link" })).toBeTruthy();
    expect(document.querySelector("iframe")).toBeNull();
  });

  it("does not ask the server about a path that is no ID", async () => {
    renderRoute("/favicon.ico");
    expect(await screen.findByRole("heading", { name: "Nothing is shared at this link" })).toBeTruthy();
    expect(calls).toEqual([]);
  });

  it("offers another try when the server fails", async () => {
    answer = () => new Response("oops", { status: 500 });
    renderRoute(`/${ID}`);
    expect(await screen.findByRole("heading", { name: "The page did not load" })).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toBe("The server answered 500.");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });
});

describe("reporting", () => {
  const share = () => Response.json({ id: ID, title: "Quarterly numbers", size: 10, created_at: 1700000000 });
  const openReport = async () => {
    answer = share;
    renderRoute(`/${ID}`);
    fireEvent.click(await screen.findByRole("button", { name: "Report" }));
    return within(screen.getByRole("dialog", { name: "Report this artifact" }));
  };

  it("sends the reason and the note, and says so", async () => {
    const dialog = await openReport();
    const submit = dialog.getByRole("button", { name: "Send report" }) as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    fireEvent.click(dialog.getByRole("radio", { name: "It is harmful or illegal" }));
    fireEvent.change(dialog.getByRole("textbox"), { target: { value: "Look at the end" } });
    answer = () => Response.json({ ok: true }, { status: 202 });
    fireEvent.click(submit);
    expect(await screen.findByRole("dialog", { name: "Report sent" })).toBeTruthy();
    expect(calls.at(-1)).toBe("/api/report");
    expect(vi.mocked(fetch).mock.lastCall![1]!.body).toBe(JSON.stringify({ id: ID, reason: "harmful", note: "Look at the end" }));
  });

  it("keeps what was filled in when it was not taken", async () => {
    const dialog = await openReport();
    const reason = dialog.getByRole("radio", { name: "Something else" }) as HTMLInputElement;
    fireEvent.click(reason);
    answer = () => Response.json({ error: "too many requests" }, { status: 429 });
    fireEvent.click(dialog.getByRole("button", { name: "Send report" }));
    expect((await dialog.findByRole("alert")).textContent).toBe("Too many reports from your network. Try again in a minute.");
    expect(reason.checked).toBe(true);
    expect((dialog.getByRole("button", { name: "Send report" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("is not offered on a link that shows nothing", async () => {
    answer = () => Response.json({ error: "no such shared artifact" }, { status: 404 });
    renderRoute(`/${ID}`);
    await screen.findByRole("heading", { name: "Nothing is shared at this link" });
    expect(screen.queryByRole("button", { name: "Report" })).toBeNull();
  });
});

describe("the front page", () => {
  it("says what the host is for", async () => {
    renderRoute("/");
    expect(await screen.findByRole("heading", { name: "Shared artifacts" })).toBeTruthy();
    expect(calls).toEqual([]);
  });
});
