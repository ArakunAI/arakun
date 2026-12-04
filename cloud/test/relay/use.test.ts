// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { DATA, HELLO, pcFrame, phoneFrame, utf8 } from "../../src/relay/frames";
import { connectedComputer, device, openPhone, opened, stored } from "./helpers";

interface State {
  online: boolean;
  used_at: number | null;
  holding: number;
}

async function stateOf(label: string): Promise<State> {
  const stub = env.RELAY.get(env.RELAY.idFromName(label));
  return (await stub.fetch("https://relay/_state", { headers: { "x-arakun-label": label } })).json<State>();
}

/// Waits for a frame the test just sent to show in the state.
async function until(label: string, ok: (s: State) => boolean): Promise<State> {
  for (let i = 0; i < 50; i++) {
    const s = await stateOf(label);
    if (ok(s)) return s;
    await new Promise((r) => setTimeout(r, 20));
  }
  throw new Error("the state never settled");
}

describe("what the relay says of a machine's use", () => {
  it("is nothing before a frame passed, and a ping is none", async () => {
    const { me, owner } = await connectedComputer();
    const phone = await openPhone(me.label, (await device(owner)).session);
    expect(await phone.inbox.control()).toEqual({ type: "open", channel: 1 });
    phone.ws.send("ping");
    expect(await phone.inbox.next()).toEqual({ text: "pong" });
    expect(await stateOf(me.label)).toEqual({ online: true, used_at: null, holding: 1 });
  });

  it("is the time of the last frame it passed, from a device or to one", async () => {
    const { me, pc, owner } = await connectedComputer();
    const dev = await device(owner);
    const phone = await openPhone(me.label, dev.session);
    await phone.inbox.control();
    expect(await pc.inbox.control()).toEqual(opened(1, dev));

    const before = Date.now();
    phone.ws.send(phoneFrame(HELLO, utf8("{}")));
    await pc.inbox.next();
    const first = (await until(me.label, (s) => s.used_at !== null)).used_at!;
    expect(first).toBeGreaterThanOrEqual(before);

    await new Promise((r) => setTimeout(r, 5));
    pc.ws.send(pcFrame(DATA, 1, new Uint8Array([1, 2, 3])));
    await phone.inbox.next();
    expect((await until(me.label, (s) => s.used_at! > first)).used_at).toBeGreaterThan(first);
  });

  it("does not count a frame nobody was there to take", async () => {
    const { me, pc, owner } = await connectedComputer();
    const phone = await openPhone(me.label, (await device(owner)).session);
    await phone.inbox.control();
    pc.ws.close(1000, "going away");
    expect((await phone.inbox.control())["type"]).toBe("pc_offline");
    phone.ws.send(phoneFrame(DATA, new Uint8Array([1])));
    await new Promise((r) => setTimeout(r, 100));
    expect(await stateOf(me.label)).toEqual({ online: false, used_at: null, holding: 1 });
  });

  it("keeps the time in storage, for an object that left memory", async () => {
    const { me, pc, owner } = await connectedComputer();
    const phone = await openPhone(me.label, (await device(owner)).session);
    await phone.inbox.control();
    phone.ws.send(phoneFrame(DATA, new Uint8Array([1])));
    await pc.inbox.control();
    await pc.inbox.next();
    const { used_at } = await until(me.label, (s) => s.used_at !== null);
    expect(await stored<number>(me.label, "used_at")).toBe(used_at);
  });

  it("counts the devices that hold the machine awake, not the ones that ask for a wake", async () => {
    const { me, owner } = await connectedComputer();
    const old = await openPhone(me.label, (await device(owner)).session);
    await old.inbox.control();
    const asks = await openPhone(me.label, (await device(owner)).session, "wake=0");
    await asks.inbox.control();
    expect((await stateOf(me.label)).holding).toBe(1);
    old.ws.close(1000, "bye");
    await until(me.label, (s) => s.holding === 0);
    // Only `0` means it: anything else is a device from before.
    const other = await openPhone(me.label, (await device(owner)).session, "wake=1");
    await other.inbox.control();
    expect((await stateOf(me.label)).holding).toBe(1);
  });
});
