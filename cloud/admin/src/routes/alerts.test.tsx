// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { renderRoute, stubDialog } from "../test-utils";
import type { Alerts } from "../types";

const URL_TEXT = "https://discord.com/api/webhooks/1/secret";
const BOT = { invite: "https://discord.com/oauth2/authorize?client_id=1&scope=bot" };
const ADA = { discord_id: "523456789012345678", name: "ada", email: "ops@example.com", linked_at: Math.floor(Date.now() / 1000) - 720 };
const calls: { method: string; url: string; body?: unknown }[] = [];
let state: Alerts;
/// What the next change answers instead of working.
let refusal: string | null;

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status });
}

beforeAll(stubDialog);
beforeEach(() => {
  calls.length = 0;
  refusal = null;
  state = { channel: null, webhook: null, failed: null, bot: null, operators: [], kinds: { access: true, beta: true, widgets: true, artifacts: true, cloud: true, reminder: true } };
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      if (url === "/api/me") return json({ email: "ops@example.com" });
      if (!url.startsWith("/api/alerts")) return json({ error: "not found" }, 404);
      if (method === "GET") return json(state);
      const body: unknown = init?.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ method, url, body });
      if (refusal) return json({ error: refusal }, 400);
      if (url === "/api/alerts/kinds") state = { ...state, kinds: { ...state.kinds, ...(body as object) } };
      if (url === "/api/alerts/webhook") state = { ...state, failed: null, channel: null, webhook: method === "PUT" ? { name: "Arakun alerts" } : null };
      if (url === "/api/alerts/channel") state = { ...state, failed: null, webhook: null, channel: { name: "operators" } };
      if (url === "/api/alerts/link") state = { ...state, operators: [ADA] };
      if (url.startsWith("/api/alerts/operators/")) {
        state = { ...state, operators: [] };
        return json(state);
      }
      return method === "DELETE" ? new Response(null, { status: 204 }) : json(state);
    }),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("Alerts", () => {
  it("connects a webhook and never shows its URL", async () => {
    renderRoute("/alerts");
    const field = (await screen.findByLabelText("Webhook URL")) as HTMLInputElement;
    expect(field.type).toBe("password");
    expect((screen.getByRole("button", { name: "Connect" }) as HTMLButtonElement).disabled).toBe(true);
    await userEvent.type(field, ` ${URL_TEXT} `);
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(await screen.findByText("Connected to the webhook Arakun alerts")).toBeTruthy();
    expect(calls).toEqual([{ method: "PUT", url: "/api/alerts/webhook", body: { url: URL_TEXT } }]);
    expect(screen.queryByLabelText("Webhook URL")).toBeNull();
  });

  it("keeps the field and says why when the webhook is refused", async () => {
    refusal = "Discord does not know this webhook. Copy its URL again.";
    renderRoute("/alerts");
    await userEvent.type(await screen.findByLabelText("Webhook URL"), URL_TEXT);
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect((await screen.findByRole("alert")).textContent).toBe(refusal);
    expect((screen.getByLabelText("Webhook URL") as HTMLInputElement).value).toBe(URL_TEXT);
  });

  it("says when and why the last post failed", async () => {
    state.webhook = { name: "Arakun alerts" };
    state.failed = { at: Math.floor(Date.now() / 1000) - 720, why: "Discord could not be reached." };
    renderRoute("/alerts");
    const status = await screen.findByText(/The last post to Arakun alerts failed/);
    expect(status.textContent).toBe("The last post to Arakun alerts failed 12 minutes ago. Discord could not be reached.");
    expect(screen.queryByText(/Connected to/)).toBeNull();
  });

  it("sends a test", async () => {
    state.webhook = { name: "Arakun alerts" };
    renderRoute("/alerts");
    await userEvent.click(await screen.findByRole("button", { name: "Send a test" }));
    expect(await screen.findByText("Sent a test to Discord")).toBeTruthy();
    expect(calls).toEqual([{ method: "POST", url: "/api/alerts/test", body: undefined }]);
  });

  it("replaces the webhook, or keeps it on Cancel", async () => {
    state.webhook = { name: "Old" };
    renderRoute("/alerts");
    await userEvent.click(await screen.findByRole("button", { name: "Replace" }));
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("Connected to the webhook Old")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Replace" }));
    await userEvent.type(screen.getByLabelText("Webhook URL"), URL_TEXT);
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(await screen.findByText("Connected to the webhook Arakun alerts")).toBeTruthy();
  });

  it("asks before it disconnects", async () => {
    state.webhook = { name: "Arakun alerts" };
    renderRoute("/alerts");
    await userEvent.click(await screen.findByRole("button", { name: "Disconnect" }));
    expect(calls).toEqual([]);
    const dialog = within(screen.getByRole("dialog", { name: "Disconnect Discord?" }));
    await userEvent.click(dialog.getByRole("button", { name: "Disconnect" }));
    expect(await screen.findByLabelText("Webhook URL")).toBeTruthy();
    expect(calls).toEqual([{ method: "DELETE", url: "/api/alerts/webhook", body: undefined }]);
  });

  it("saves a kind as it is changed, and leaves the box as it was when that fails", async () => {
    renderRoute("/alerts");
    const beta = (await screen.findByRole("checkbox", { name: "Beta sign-ups" })) as HTMLInputElement;
    await userEvent.click(beta);
    await waitFor(() => expect(beta.checked).toBe(false));
    expect(calls).toEqual([{ method: "PUT", url: "/api/alerts/kinds", body: { beta: false } }]);
    refusal = "try again";
    await waitFor(() => expect(beta.disabled).toBe(false));
    await userEvent.click(beta);
    expect((await screen.findByRole("alert")).textContent).toBe("try again");
    expect(beta.checked).toBe(false);
  });
});

describe("the bot", () => {
  beforeEach(() => {
    state.bot = BOT;
  });

  it("takes a channel in place of the webhook", async () => {
    state.webhook = { name: "Old" };
    renderRoute("/alerts");
    await userEvent.click(await screen.findByRole("button", { name: "Use the bot" }));
    expect((screen.getByRole("link", { name: "Add the Arakun bot to your server" }) as HTMLAnchorElement).href).toBe(BOT.invite);
    await userEvent.type(screen.getByLabelText("Channel link"), "https://discord.com/channels/1/2");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(await screen.findByText("The Arakun bot posts in #operators")).toBeTruthy();
    expect(calls).toEqual([{ method: "PUT", url: "/api/alerts/channel", body: { channel: "https://discord.com/channels/1/2" } }]);
  });

  it("finishes a link once when Discord sends the operator back, and cleans the address", async () => {
    const { router } = renderRoute("/alerts?code=abc&state=xyz");
    expect(await screen.findByText("ada")).toBeTruthy();
    expect(calls).toEqual([{ method: "PUT", url: "/api/alerts/link", body: { code: "abc", state: "xyz" } }]);
    await waitFor(() => expect(router.state.location.search).toEqual({}));
    expect(screen.getByRole("button", { name: "Link a different Discord account" })).toBeTruthy();
  });

  it("says why a link did not work", async () => {
    refusal = "This link has expired. Link your account again.";
    renderRoute("/alerts?code=abc&state=xyz");
    expect((await screen.findByRole("alert")).textContent).toBe(refusal);
  });

  it("asks before it removes an account", async () => {
    state.operators = [ADA];
    renderRoute("/alerts");
    await userEvent.click(await screen.findByRole("button", { name: "Remove" }));
    expect(calls).toEqual([]);
    await userEvent.click(within(screen.getByRole("dialog", { name: "Remove ada?" })).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByText("ada")).toBeNull());
    expect(calls).toEqual([{ method: "DELETE", url: `/api/alerts/operators/${ADA.discord_id}`, body: undefined }]);
  });
});
