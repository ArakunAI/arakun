// Several devices and a server that may lie, all in memory.
import type { Draft } from "./contents";
import { Keychain, type State } from "./keychain";
import { ACCOUNT, Drawer, Line } from "./pretend";

const draft = (id: string, over: Partial<Draft> = {}): Draft => ({
  id, name: `Key ${id}`, variable: `KEY_${id.toUpperCase()}`, hosts: ["api.example.com"], value: `value-${id}`, cloud: "every", computers: true, was: null, ...over,
});

function device(line: Line) {
  const drawer = new Drawer();
  return { drawer, k: new Keychain(ACCOUNT, line, drawer) };
}

type Opened = Extract<State, { k: "open" }>;
const opened = async (k: Keychain): Promise<Opened> => {
  const s = await k.state();
  if (s.k !== "open") throw new Error(JSON.stringify(s));
  return s;
};
const waits = async (k: Keychain) => {
  const s = await k.state();
  if (s.k !== "waiting") throw new Error(JSON.stringify(s));
  return s;
};

/** A keychain with one secret on the first of two devices, both approved. */
async function two() {
  const line = new Line();
  const [a, b] = [device(line), device(line)];
  const code = await a.k.make("Studio");
  await a.k.change({ save: draft("a") });
  await b.k.askToJoin("Phone");
  await b.k.numbersMatch((await waits(b.k)).numbers);
  await a.k.approve((await opened(a.k)).waiting[0].id);
  return { line, a, b, code };
}

test("the first device makes it, and another joins after the numbers match on both", async () => {
  const line = new Line();
  const [a, b] = [device(line), device(line)];
  expect(await a.k.state()).toEqual({ k: "none", deleted: false });
  expect(await a.k.opened()).toBe(false);
  await a.k.make("Studio");
  expect(await a.k.opened()).toBe(true);
  await a.k.change({ save: draft("a") });
  await expect(b.k.make("Phone")).rejects.toMatchObject({ kind: "exists" });
  expect(await b.k.state()).toEqual({ k: "outside", why: "new" });

  await b.k.askToJoin("Phone");
  // Asking twice is one request.
  await b.k.askToJoin("Phone");
  const { waiting } = await opened(a.k);
  const shown = await waits(b.k);
  expect(waiting).toEqual([{ id: expect.any(String), name: "Phone", numbers: shown.numbers }]);
  expect(shown.matched).toBe(false);
  await a.k.approve(waiting[0].id);
  // Approved, and still not opened: nobody said here that the numbers match.
  expect((await waits(b.k)).numbers).toEqual(shown.numbers);
  await b.k.numbersMatch(shown.numbers);
  const there = await opened(b.k);
  expect(there.contents.secrets[0].value).toBe("value-a");
  expect(there.contents.devices.map((d) => d.name)).toEqual(["Studio", "Phone"]);
  await expect(a.k.approve(waiting[0].id)).rejects.toMatchObject({ kind: "notAsking" });
});

test("a server that puts a device of its own in the list gives other numbers", async () => {
  const line = new Line();
  const [a, b, evil] = [device(line), device(line), device(line)];
  await a.k.make("Studio");
  await b.k.askToJoin("Phone");
  await evil.k.askToJoin("Studio");
  const real = await opened(a.k);
  line.devices.find((d) => d.name === "Studio" && d.envelope === null)!.envelope = "A".repeat(275);
  expect((await waits(b.k)).numbers).not.toEqual(real.waiting.find((d) => d.name === "Phone")!.numbers);
});

test("two saves at once both count", async () => {
  const { line, a, b } = await two();
  await opened(b.k);
  line.first = () => b.k.change({ save: draft("b") });
  await a.k.change({ save: draft("c") });
  expect((await opened(a.k)).contents.secrets.map((s) => s.id)).toEqual(["a", "b", "c"]);
  const was = (await opened(a.k)).contents.secrets[0].changed;
  expect(await a.k.change({ save: draft("a", { was, value: null, name: "Mine" }) })).toBe(false);
});

test("a removed device is out, and the old code with it", async () => {
  const { line, a, b, code } = await two();
  const me = (await opened(b.k)).me;
  await expect(b.k.removeDevice(me)).rejects.toMatchObject({ kind: "itself" });
  const next = await a.k.removeDevice(me);
  expect(next).not.toBe(code);
  expect(await b.k.state()).toEqual({ k: "outside", why: "removed" });
  await expect(b.k.change({ delete: "a" })).rejects.toMatchObject({ kind: "notOpen" });
  const c = device(line);
  await expect(c.k.recover(code, "Tablet")).rejects.toMatchObject({ kind: "wrongCode" });
  expect(line.devices).toHaveLength(1);
  // As a person types it.
  await c.k.recover(next.toLowerCase().replace(/ /g, "-"), "Tablet");
  expect((await opened(c.k)).contents.secrets).toHaveLength(1);
  // It can ask again, as a new device.
  await b.k.askToJoin("Phone");
  expect((await waits(b.k)).matched).toBe(false);
});

test("a new key comes only from a device this one knows", async () => {
  const { line, a, b } = await two();
  await opened(b.k);
  const c = device(line);
  await c.k.recover(await a.k.newRecoveryCode(), "Tablet");
  // b missed that c joined, and c then makes the new key.
  await c.k.newRecoveryCode();
  expect(await b.k.state()).toEqual({ k: "outside", why: "unknown" });
  // a saw it.
  const d = device(line);
  await opened(c.k);
  await d.k.recover(await c.k.newRecoveryCode(), "Fourth");
  expect((await opened(d.k)).contents.devices).toHaveLength(4);
});

test("an older keychain is refused, and one made again asks to join", async () => {
  const { line, a, b } = await two();
  await opened(b.k);
  const old = structuredClone(line.kept);
  await a.k.change({ save: draft("b") });
  await opened(b.k);
  line.kept = old;
  await expect(b.k.state()).rejects.toMatchObject({ kind: "older" });
  await a.k.delete();
  expect(await b.k.state()).toEqual({ k: "none", deleted: true });
  await a.k.make("Studio");
  expect(await b.k.state()).toEqual({ k: "outside", why: "removed" });
});

test("nothing is changed when the server or the store does not answer", async () => {
  const { line, a } = await two();
  line.down = true;
  await expect(a.k.state()).rejects.toThrow("down");
  line.down = false;
  // The next call is not held up by the one that failed.
  await opened(a.k);
  const kept = a.drawer.text;
  a.drawer.load = async () => {
    throw new Error("locked");
  };
  await expect(a.k.askToJoin("Studio")).rejects.toThrow("locked");
  expect(a.drawer.text).toBe(kept);
});
