// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { evictDurableObject } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { applyOp, MemoryStore } from "../src/model";
import type { NumberedOp } from "../src/protocol";
import { api, apiJson, frame, newCanvas, ops } from "./helpers";

type Msg = Record<string, any>;

/**
 * A client as the app will be: loads the canvas, follows the socket, replays every numbered op
 * on its own copy, and sends its edits with the seq it had seen.
 */
class Client {
  store = new MemoryStore();
  seq = 0;
  peer = "";
  private inbox: Msg[] = [];
  private waiters: { pred: (m: Msg) => boolean; resolve: (m: Msg) => void }[] = [];
  private req = 0;

  private constructor(
    readonly id: string,
    readonly ws: WebSocket,
  ) {}

  static async connect(canvas: string, id: string, token = "owner-token") {
    const state = await apiJson(`/canvases/${canvas}`, { token });
    const res = await api(`/canvases/${canvas}/ws?client=${id}&since=${state.body.seq}`, {
      token,
      headers: { Upgrade: "websocket" },
    });
    expect(res.status).toBe(101);
    const ws = res.webSocket as WebSocket;
    const c = new Client(id, ws);
    // Messages wait until the copy is loaded.
    const early: Msg[] = [];
    let ready = false;
    ws.addEventListener("message", (e) => {
      const m = JSON.parse(e.data as string);
      if (ready) c.receive(m);
      else early.push(m);
    });
    ws.accept();
    c.seq = state.body.seq;
    state.body.pages.forEach((p: { id: string; name: string }, position: number) => {
      c.store.putPage({ ...p, position });
    });
    for (const f of state.body.frames) {
      const { canvas: _, ...full } = await frame(f.id, canvas);
      c.store.putFrame({ ...full, revClient: null });
    }
    ready = true;
    for (const m of early) c.receive(m);
    c.peer = (await c.next((m) => m.t === "hello")).peer;
    return c;
  }

  private receive(m: Msg) {
    if (m.t === "ops")
      for (const n of m.ops as NumberedOp[]) {
        if (n.seq !== this.seq + 1)
          throw new Error(`${this.id}: got seq ${n.seq} after ${this.seq}`);
        applyOp(this.store, n.op, { seq: n.seq, client: n.client, account: n.account, now: n.at });
        this.seq = n.seq;
      }
    const w = this.waiters.findIndex((w) => w.pred(m));
    if (w !== -1) this.waiters.splice(w, 1)[0]?.resolve(m);
    else this.inbox.push(m);
  }

  next(pred: (m: Msg) => boolean): Promise<Msg> {
    const i = this.inbox.findIndex(pred);
    if (i !== -1) return Promise.resolve(this.inbox.splice(i, 1)[0] as Msg);
    return new Promise((resolve) => this.waiters.push({ pred, resolve }));
  }

  /** Sends ops based on what this client has seen; resolves with the ack or the reject. */
  send(list: unknown[], base = this.seq): Promise<Msg> {
    const req = ++this.req;
    const answer = this.next((m) => (m.t === "ack" || m.t === "reject") && m.req === req);
    this.ws.send(JSON.stringify({ t: "ops", req, client: this.id, base, ops: list }));
    return answer;
  }

  async caughtUp(seq: number) {
    while (this.seq < seq) await this.next((m) => m.t === "ops");
  }
}

describe("WebSocket", () => {
  it("two clients editing the same frame end up identical", async () => {
    const c = await newCanvas("Live");
    await ops(c.id, [
      {
        op: "create_frame",
        id: "f",
        name: "Shared",
        w: 400,
        h: 300,
        html: "<h1>Title</h1><p>Body</p>",
      },
      { op: "create_frame", id: "g", name: "Other", x: 500, w: 400, h: 300, html: "<p>g</p>" },
    ]);
    const a = await Client.connect(c.id, "app");
    const b = await Client.connect(c.id, "cli");

    // Both edit frame f from the same seq, at the same time, plus unrelated edits.
    const [ra, rb] = await Promise.all([
      a.send([
        { op: "patch_html", frame: "f", edits: [{ find: "Title", replace: "Heading" }] },
        { op: "move", frame: "g", x: 600, y: 10 },
      ]),
      b.send([
        { op: "patch_html", frame: "f", edits: [{ find: "Body", replace: "Text" }] },
        { op: "create_frame", id: "h", name: "New", y: 400, w: 200, h: 100, html: "<i>h</i>" },
      ]),
    ]);
    // One of them lands first; the other was made on a frame that has since changed.
    const [won, lost, loser] = ra.t === "ack" ? [ra, rb, b] : [rb, ra, a];
    expect(won.t).toBe("ack");
    expect(lost.t).toBe("reject");
    expect(lost.error.code).toBe("conflict");
    expect(lost.error.frame).toBe("f");

    // The loser redoes its edits on the HTML the server sent back.
    await loser.caughtUp(lost.error.rev);
    expect(loser.store.frame("f")?.source).toBe(lost.error.html);
    const redo =
      loser === a
        ? [
            { op: "patch_html", frame: "f", edits: [{ find: "Title", replace: "Heading" }] },
            { op: "move", frame: "g", x: 600, y: 10 },
          ]
        : [
            { op: "patch_html", frame: "f", edits: [{ find: "Body", replace: "Text" }] },
            { op: "create_frame", id: "h", name: "New", y: 400, w: 200, h: 100, html: "<i>h</i>" },
          ];
    const again = await loser.send(redo);
    expect(again.t).toBe("ack");

    // More edits from both, interleaved, without waiting.
    const burst = await Promise.all([
      a.send([{ op: "set_name", frame: "h", name: "Renamed" }]),
      b.send([{ op: "resize", frame: "g", w: 420, h: 320 }]),
      a.send([{ op: "set_z", frame: "f", z: 10 }]),
      b.send([
        { op: "patch_html", frame: "h", edits: [{ find: "<i>h</i>", replace: "<b>h</b>" }] },
      ]),
    ]);
    expect(burst.every((m) => m.t === "ack")).toBe(true);

    const final = (await apiJson(`/canvases/${c.id}`)).body.seq;
    await a.caughtUp(final);
    await b.caughtUp(final);

    // Same state on both clients, and the same as the server's.
    const strip = (s: MemoryStore) =>
      [...s.frames.values()]
        .sort((x, y) => x.id.localeCompare(y.id))
        .map(({ revClient: _, ...f }) => f);
    expect(strip(a.store)).toEqual(strip(b.store));
    for (const f of strip(a.store)) {
      const { canvas: _, ...server } = await frame(f.id, c.id);
      const { revClient: __, ...rest } = server;
      expect(rest).toEqual(f);
    }
    expect(a.store.frame("f")?.source).toBe("<h1>Heading</h1><p>Text</p>");
    expect(a.store.frame("h")).toMatchObject({ name: "Renamed", source: "<b>h</b>" });
    a.ws.close();
    b.ws.close();
  });

  it("relays presence and departures, and sends HTTP edits to sockets", async () => {
    const c = await newCanvas();
    const a = await Client.connect(c.id, "a");
    const b = await Client.connect(c.id, "b");
    // a hears that b arrived.
    expect((await a.next((m) => m.t === "presence" && m.peer === b.peer)).client).toBe("b");
    b.ws.send(
      JSON.stringify({
        t: "presence",
        cursor: { x: 12, y: 34 },
        page: c.pages[0]?.id,
        selection: ["x"],
      }),
    );
    const p = await a.next((m) => m.t === "presence" && m.peer === b.peer && m.cursor);
    expect(p).toMatchObject({ cursor: { x: 12, y: 34 }, selection: ["x"], account: "1001" });

    await ops(c.id, [{ op: "create_page", id: "pp", name: "From HTTP" }], { client: "curl" });
    await a.caughtUp(1);
    expect(a.store.pages().map((x) => x.id)).toContain("pp");

    b.ws.close(1000, "done");
    expect((await a.next((m) => m.t === "leave")).peer).toBe(b.peer);
    a.ws.close();
  });

  it("keeps sockets through hibernation and catches up with since", async () => {
    const c = await newCanvas();
    const a = await Client.connect(c.id, "a");
    await evictDurableObject(env.CANVAS.getByName(c.id));
    const r = await a.send([
      { op: "create_frame", id: "z", name: "Z", w: 1, h: 1, html: "<p>z</p>" },
    ]);
    expect(r).toMatchObject({ t: "ack", seq: 1 });
    await a.caughtUp(1);
    expect(a.store.frame("z")?.source).toBe("<p>z</p>");

    // A late joiner that saw seq 0 is sent what it missed.
    const res = await api(`/canvases/${c.id}/ws?since=0`, { headers: { Upgrade: "websocket" } });
    const ws = res.webSocket as WebSocket;
    const got: Msg[] = [];
    const done = new Promise<void>((resolve) =>
      ws.addEventListener("message", (e) => {
        got.push(JSON.parse(e.data as string));
        if (got.length === 2) resolve();
      }),
    );
    ws.accept();
    await done;
    expect(got[0]?.t).toBe("hello");
    expect(got[1]).toMatchObject({
      t: "ops",
      ops: [{ seq: 1, client: "a", op: { op: "create_frame", id: "z" } }],
    });
    ws.close();
    a.ws.close();
  });

  it("refuses edits from viewers and answers garbage", async () => {
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    const c = await newCanvas();
    await env.DB.prepare(
      "INSERT INTO permissions (canvas_id, account_id, role, created_at) VALUES (?, '777', 'viewer', 0)",
    )
      .bind(c.id)
      .run();
    const v = await Client.connect(c.id, "viewer", "viewer-token");
    const r = await v.send([{ op: "create_page", name: "no" }]);
    expect(r).toMatchObject({ t: "reject", error: { code: "forbidden" } });
    v.ws.send("not json");
    expect((await v.next((m) => m.t === "error")).message).toBe("not JSON");
    for (const raw of ["null", "[]", "7"]) {
      v.ws.send(raw);
      expect((await v.next((m) => m.t === "error")).message).toBe("a message is a JSON object");
    }
    // The socket still works after them.
    v.ws.send(JSON.stringify({ t: "nope" }));
    expect((await v.next((m) => m.t === "error")).message).toBe("unknown message");
    v.ws.close();
  });
});
