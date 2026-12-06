import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Share, shareLine, sizeText } from "../../../mobile/src/lib/artifacts";
import { Toaster } from "../lib/toast";
import { SharedArtifacts } from "./SharedArtifacts";

const NOW = Math.floor(Date.now() / 1000);
let shares: Share[];
let listStatus: number;
let sent: { url: string; method: string }[];
let removeAnswer: Response | null;

const share = (id: string, title: string, over: Partial<Share> = {}): Share => ({
  id,
  url: `https://artifacts.arakun.dev/${id}`,
  title,
  size: 1536,
  created_at: NOW - 7200,
  ...over,
});

beforeEach(() => {
  sent = [];
  listStatus = 200;
  removeAnswer = null;
  shares = [share("abcdefghijklmnopqrstuvwx", "Quarterly numbers"), share("bcdefghijklmnopqrstuvwxy", "Shop architecture")];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && url === "/artifacts/shares") {
        return listStatus === 200 ? Response.json({ shares, limit: 100 }) : Response.json({ error: "x" }, { status: listStatus });
      }
      sent.push({ url, method });
      return removeAnswer ?? new Response(null, { status: 204 });
    }),
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const mount = () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(
    <QueryClientProvider client={client}>
      <SharedArtifacts />
      <Toaster />
    </QueryClientProvider>,
  );
  return { ...view, client };
};

describe("SharedArtifacts", () => {
  it("lists what the account shared, each with its link", async () => {
    mount();
    expect(await screen.findByText("Quarterly numbers")).toBeTruthy();
    expect(screen.getByText("Shared artifacts")).toBeTruthy();
    expect(screen.getAllByText("Shared 2h ago · 2 KB")).toHaveLength(2);
    const open = screen.getAllByRole("link", { name: "Open" })[0];
    expect(open.getAttribute("href")).toBe("https://artifacts.arakun.dev/abcdefghijklmnopqrstuvwx");
    expect(open.getAttribute("target")).toBe("_blank");
  });

  it("shows nothing while the account shared nothing, or the host has no sharing", async () => {
    // Each case waits for the answer to land in the cache, not only for the
    // request, so the check runs on what the answer rendered.
    const settled = async (client: QueryClient) => {
      await waitFor(() => expect(client.getQueryState(["artifact-shares"])?.status).toBe("success"));
    };
    shares = [];
    const first = mount();
    await settled(first.client);
    expect(first.client.getQueryData(["artifact-shares"])).toEqual([]);
    expect(first.container.querySelector(".group")).toBeNull();
    first.unmount();
    for (const status of [401, 404, 503]) {
      listStatus = status;
      const again = mount();
      await settled(again.client);
      expect(again.client.getQueryData(["artifact-shares"])).toBeNull();
      expect(again.container.querySelector(".group")).toBeNull();
      again.unmount();
    }
  });

  it("stops sharing after a confirm, and the row goes", async () => {
    const ask = vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValue(true);
    mount();
    const stop = await screen.findByRole("button", { name: "Stop sharing Quarterly numbers" });
    fireEvent.click(stop);
    expect(ask.mock.calls[0][0]).toContain("Its link stops working");
    expect(sent).toEqual([]);
    fireEvent.click(stop);
    await waitFor(() => expect(screen.queryByText("Quarterly numbers")).toBeNull());
    expect(sent).toEqual([{ url: "/artifacts/shares/abcdefghijklmnopqrstuvwx", method: "DELETE" }]);
    expect(screen.getByText("Shop architecture")).toBeTruthy();
  });

  it("says why when the server refuses, and keeps the row", async () => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
    removeAnswer = Response.json({ error: "internal error" }, { status: 500 });
    mount();
    fireEvent.click(await screen.findByRole("button", { name: "Stop sharing Quarterly numbers" }));
    expect(await screen.findByText("internal error")).toBeTruthy();
    expect(screen.getByText("Quarterly numbers")).toBeTruthy();
  });

  it("copies the link where there is no share sheet", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", { ...navigator, share: undefined, clipboard: { writeText } });
    mount();
    fireEvent.click(await screen.findByRole("button", { name: "Send the link to Quarterly numbers" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("https://artifacts.arakun.dev/abcdefghijklmnopqrstuvwx"));
    expect(await screen.findByText("Link copied")).toBeTruthy();
  });

  it("uses the share sheet where there is one, and a closed sheet copies nothing", async () => {
    const writeText = vi.fn(async () => {});
    const sheet = vi.fn(async () => {
      throw new DOMException("closed", "AbortError");
    });
    vi.stubGlobal("navigator", { ...navigator, share: sheet, clipboard: { writeText } });
    mount();
    const send = await screen.findByRole("button", { name: "Send the link to Quarterly numbers" });
    expect(send.textContent).toBe("Send link");
    fireEvent.click(send);
    await waitFor(() => expect(sheet).toHaveBeenCalledWith({ title: "Quarterly numbers", url: "https://artifacts.arakun.dev/abcdefghijklmnopqrstuvwx" }));
    expect(writeText).not.toHaveBeenCalled();
  });
});

describe("the row's words", () => {
  it("sizes and ages", () => {
    expect(sizeText(900)).toBe("900 B");
    expect(sizeText(1536)).toBe("2 KB");
    expect(sizeText(1.5 * 1024 * 1024)).toBe("1.5 MB");
    expect(shareLine(share("a", "x", { created_at: 1000, size: 10 }), 1010)).toBe("Shared just now · 10 B");
    expect(shareLine(share("a", "x", { created_at: 1000, size: 10 }), 1000 + 3 * 86400)).toBe("Shared 3d ago · 10 B");
  });
});
