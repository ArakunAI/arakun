// The account's keychain on this phone, as core/src/keychain/mod.rs has it on
// a computer. The account's server keeps it sealed; the devices have the keys.
// The server is not trusted with more than keeping it: a device remembers
// which keychain it opened, how far it had come and who was approved, and
// refuses an older one, another one, and a new key from a device it did not
// know.
import { utf8ToBytes } from "@noble/hashes/utils.js";

import { applied, type Approved, type Change, type Contents, FULL, MAX_BYTES, parseContents, Refused } from "./contents";
import {
  b64, checked, compareNumbers, type Device, type DeviceKeys, deviceFrom, type Envelope, newCode, newDevice, newId, newKey, type Of, open, openEnvelope, openWithCode, parseCode, type Public, readEnvelope, seal,
  sealEnvelope, sealToCode, unb64, Unopened,
} from "./crypto";

/** The keychain as the server answers it. */
export interface Answer {
  account_id: number;
  keychain: Sealed | null;
  devices: DeviceRow[];
}

export interface Sealed {
  revision: number;
  generation: number;
  sealed: string;
  recovery: string;
}

/** A device as the server lists it. One without an envelope waits. */
export interface DeviceRow extends Public {
  name: string;
  envelope: string | null;
}

/** One save, as the server takes it. */
export interface Save {
  /** One more than the revision it was made on. */
  revision: number;
  generation: number;
  sealed: string;
  /** Only with a new generation. */
  recovery?: string;
  envelopes: Record<string, string>;
}

/** The account's server. */
export interface Service {
  read(): Promise<Answer>;
  /** False when another save came first. */
  save(save: Save): Promise<boolean>;
  delete(): Promise<void>;
  join(sig_pub: string, enc_pub: string, name: string): Promise<void>;
  withdraw(id: string): Promise<void>;
}

/** Where the phone keeps its own part: the Keychain or the Keystore. Throws when that does not answer. */
export interface Home {
  load(): Promise<Local | null>;
  keep(local: Local | null): Promise<void>;
}

/** What the phone keeps. */
export interface Local {
  device: DeviceKeys;
  pin?: Pin;
  /** The approved devices whose numbers the person said match, while this one waits. Only an envelope from one of them is opened. */
  matched?: string[];
}

/** The keychain this phone last opened. */
interface Pin {
  keychain: string;
  generation: number;
  revision: number;
  key: string;
  devices: string[];
}

export type State =
  /** The account has none. `deleted` when this phone had opened one. */
  | { k: "none"; deleted: boolean }
  /**
   * There is one, and this phone cannot open it: it has not asked to join, it
   * was removed, the keychain was made again, or its new key comes from a
   * device this one does not know.
   */
  | { k: "outside"; why: "new" | "removed" | "replaced" | "unknown" }
  /** It asked. The numbers are to compare with those on an approved device. */
  | { k: "waiting"; numbers: string[]; matched: boolean }
  | { k: "open"; contents: Contents; me: string; waiting: Asking[] };

/** A device that asks to join, as an approved one shows it. */
export interface Asking {
  id: string;
  name: string;
  numbers: string[];
}

const SAID = {
  notOpen: "This phone cannot open the keychain yet.",
  exists: "Your account already has a keychain. Another device made one just now.",
  older: "The server sent an older keychain than this phone has seen. Try again in a minute. If it stays, write to us.",
  wrongCode: "That code does not open the keychain. Check each group, and use the newest code.",
  busy: "Another device changed the keychain at the same time. Try again.",
  notAsking: "That device no longer asks to join.",
  itself: "Remove this phone from another approved device.",
  notGiven: "It is in your keychain, but the cloud environment did not take it. Look at Keychain on the environment's page.",
  notThere: "The cloud environment would not get it: a secret chosen for that environment has the same variable. Change one of the two.",
  account: "The server answered for another account. Sign out and in again.",
};

/** Why something did not work, in words to show. */
export class Problem extends Error {
  constructor(readonly kind: keyof typeof SAID) {
    super(SAID[kind]);
  }
}

/** How often a change is made again when other devices save in between. */
const TRIES = 5;

/** An opened keychain, with what is needed to save it again. */
interface Opened {
  contents: Contents;
  device: Device;
  pin: Pin;
  key: Uint8Array;
}

const unixNow = () => Math.floor(Date.now() / 1000);
const ids = (c: Contents) => c.devices.map((d) => d.id);
const approvedNow = (id: string, name: string): Approved => ({ id, name, since: unixNow() });

/** The devices the server says are approved, without this one: once it is in the list, its numbers stay those the person compares. */
const listed = (answer: Answer, me: string) =>
  answer.devices
    .filter((d) => d.envelope !== null && d.id !== me)
    .map((d) => d.id)
    .sort();

const same = (a: readonly string[] | undefined, b: readonly string[]) => !!a && a.length === b.length && a.every((x, i) => x === b[i]);

export class Keychain {
  /** One call reads and writes this phone's part at a time. */
  #last: Promise<unknown> = Promise.resolve();

  constructor(
    readonly account: number,
    private readonly service: Service,
    private readonly home: Home,
  ) {}

  #one<T>(work: () => Promise<T>): Promise<T> {
    const next = this.#last.then(work, work);
    this.#last = next.catch(() => {});
    return next;
  }

  /** Whether this phone has opened the keychain before. Asks nobody. */
  async opened(): Promise<boolean> {
    return !!(await this.home.load())?.pin;
  }

  /** Where this phone stands. */
  state(): Promise<State> {
    return this.#one(async () => {
      const answer = await this.#fetch();
      const look = await this.#look(answer);
      if (!("device" in look)) return look;
      const approved = ids(look.contents);
      const asks = answer.devices.filter((d) => d.envelope === null);
      const waiting = await Promise.all(asks.map(async ({ id, name }) => ({ id, name, numbers: await compareNumbers(id, approved) })));
      return { k: "open", contents: look.contents, me: look.device.public.id, waiting };
    });
  }

  /** Makes the account's keychain, with this phone as the first device. The code is shown once. */
  make(name: string): Promise<string> {
    return this.#one(async () => {
      if ((await this.#fetch()).keychain) throw new Problem("exists");
      const device = await this.#joinAs(newDevice(), name);
      const pin: Pin = { keychain: newId(), generation: 0, revision: 0, key: "", devices: [] };
      const contents: Contents = { secrets: [], devices: [approvedNow(device.public.id, name)], environments: [], code_made: 0 };
      const code = await this.#renew({ contents, device, pin, key: newKey() }, await this.#fetch());
      if (!code) throw new Problem("exists");
      return code;
    });
  }

  /** Asks the approved devices to let this phone in. */
  askToJoin(name: string): Promise<void> {
    return this.#one(async () => {
      const local = await this.home.load();
      // One that was in before starts afresh: its old keys are listed as approved or as removed.
      await this.#joinAs(local && !local.pin ? deviceFrom(local.device) : newDevice(), name);
    });
  }

  async #joinAs(device: Device, name: string): Promise<Device> {
    // Kept first: a device the server knows and nobody has the keys of would wait for ever.
    await this.home.keep({ device: device.keys });
    await this.service.join(device.public.sig_pub, device.public.enc_pub, name);
    return device;
  }

  /** The person says that `numbers`, which this phone showed, are on the approved device too. */
  numbersMatch(numbers: readonly string[]): Promise<void> {
    return this.#one(async () => {
      const answer = await this.#fetch();
      const local = await this.home.load();
      if (!local) throw new Problem("notOpen");
      const me = deviceFrom(local.device).public.id;
      const approved = listed(answer, me);
      // The list changed since they were shown.
      if (!same(await compareNumbers(me, approved), numbers)) throw new Problem("busy");
      await this.home.keep({ ...local, matched: approved });
    });
  }

  /** Lets this phone in with the recovery code, as a person typed it. */
  recover(typed: string, name: string): Promise<void> {
    return this.#one(async () => {
      const code = parseCode(typed);
      if (!code) throw new Problem("wrongCode");
      const withCode = (kept: Sealed | null) => {
        if (!kept) throw new Problem("notOpen");
        try {
          return { kept, ...openWithCode(this.account, kept.generation, kept.recovery, code) };
        } catch {
          throw new Problem("wrongCode");
        }
      };
      // Before the server hears of a new device.
      withCode((await this.#fetch()).keychain);
      const device = await this.#joinAs(newDevice(), name);
      for (let i = 0; i < TRIES; i++) {
        const { kept, keychain, key } = withCode((await this.#fetch()).keychain);
        const opened = this.#unseal(kept, keychain, key, device);
        const contents = { ...opened.contents, devices: [...opened.contents.devices, approvedNow(device.public.id, name)] };
        if (await this.#send({ ...opened, contents }, [device.public])) return;
      }
      throw new Problem("busy");
    });
  }

  /** Makes `change` on the newest keychain. True when it wrote over a change another device made to the same secret. */
  change(change: Change): Promise<boolean> {
    return this.#again(async (opened) => {
      const { contents, clash } = applied(opened.contents, change, unixNow());
      return (await this.#send({ ...opened, contents }, [])) ? { done: clash } : null;
    });
  }

  /** Lets in the device `id`, whose numbers the person compared. The id stands for its keys, so the server cannot put others in their place. */
  approve(id: string): Promise<void> {
    return this.#again(async (opened, answer) => {
      const row = answer.devices.find((d) => d.id === id && d.envelope === null);
      if (!row) throw new Problem("notAsking");
      const devices = [...opened.contents.devices.filter((d) => d.id !== id), approvedNow(id, row.name)];
      return (await this.#send({ ...opened, contents: { ...opened.contents, devices } }, [checked(row)])) ? { done: undefined } : null;
    });
  }

  decline(id: string): Promise<void> {
    return this.service.withdraw(id);
  }

  /** Removes an approved device by sealing everything again under a new key it does not get. The old recovery code goes with the old key. */
  removeDevice(id: string): Promise<string> {
    return this.#renewed(id);
  }

  /** Makes a new recovery code; the old one stops working. */
  newRecoveryCode(): Promise<string> {
    return this.#renewed(null);
  }

  #renewed(without: string | null): Promise<string> {
    return this.#again(async (opened, answer) => {
      if (without === opened.device.public.id) throw new Problem("itself");
      const devices = opened.contents.devices.filter((d) => d.id !== without);
      const code = await this.#renew({ ...opened, contents: { ...opened.contents, devices }, key: newKey() }, answer);
      return code ? { done: code } : null;
    });
  }

  /** Deletes the keychain for every device. */
  delete(): Promise<void> {
    return this.#one(async () => {
      await this.service.delete();
      await this.home.keep(null);
    });
  }

  /** Runs `work` on the newest keychain until its save is not behind another's. */
  #again<T>(work: (opened: Opened, answer: Answer) => Promise<{ done: T } | null>): Promise<T> {
    return this.#one(async () => {
      for (let i = 0; i < TRIES; i++) {
        const answer = await this.#fetch();
        const look = await this.#look(answer);
        if (!("device" in look)) throw new Problem("notOpen");
        const out = await work(look, answer);
        if (out) return out.done;
      }
      throw new Problem("busy");
    });
  }

  async #fetch(): Promise<Answer> {
    const answer = await this.service.read();
    if (answer.account_id !== this.account) throw new Problem("account");
    return answer;
  }

  /** Opens the answer if this phone can, and remembers how far it came. */
  async #look(answer: Answer): Promise<Opened | Exclude<State, { k: "open" }>> {
    const local = await this.home.load();
    const pin = local?.pin;
    const kept = answer.keychain;
    if (!kept) return { k: "none", deleted: !!pin };
    if (!local) return { k: "outside", why: "new" };
    const device = deviceFrom(local.device);
    const me = device.public.id;
    const row = answer.devices.find((d) => d.id === me);
    const e = row?.envelope ? readEnvelope(row.envelope) : null;
    let key: Uint8Array;
    if (pin) {
      if (!e) return { k: "outside", why: "removed" };
      if (e.keychain !== pin.keychain) return { k: "outside", why: "replaced" };
      if (kept.generation < pin.generation || kept.revision < pin.revision) throw new Problem("older");
      if (kept.generation === pin.generation) key = unb64(pin.key);
      else if (pin.devices.includes(e.from)) key = this.#openEnvelope(e, kept, answer, device);
      else return { k: "outside", why: "unknown" };
    } else {
      if (!row) return { k: "outside", why: "new" };
      // This phone's own envelope is one it sealed just before it stopped, when it made or recovered the keychain.
      if (!e || !(e.from === me || local.matched?.includes(e.from))) {
        const approved = listed(answer, me);
        // One from a device that was not compared asks again.
        return { k: "waiting", numbers: await compareNumbers(me, approved), matched: !e && same(local.matched, approved) };
      }
      key = this.#openEnvelope(e, kept, answer, device);
    }
    const opened = this.#unseal(kept, e.keychain, key, device);
    if (JSON.stringify(pin) !== JSON.stringify(opened.pin)) await this.#remember(opened);
    return opened;
  }

  #openEnvelope(e: Envelope, kept: Sealed, answer: Answer, me: Device): Uint8Array {
    const from = answer.devices.find((d) => d.id === e.from);
    if (!from) throw new Unopened();
    return openEnvelope(e, this.account, kept.generation, me, checked(from));
  }

  #unseal(kept: Sealed, keychain: string, key: Uint8Array, device: Device): Opened {
    const of: Of = { account: this.account, keychain, generation: kept.generation };
    const contents = parseContents(open(of, kept.revision, key, kept.sealed));
    if (!contents) throw new Unopened();
    return { contents, device, key, pin: { keychain, generation: kept.generation, revision: kept.revision, key: b64(key), devices: ids(contents) } };
  }

  #remember(opened: Opened): Promise<void> {
    return this.home.keep({ device: opened.device.keys, pin: opened.pin });
  }

  /** Saves as a new generation under `opened.key`, for the devices listed in it. Null when another save came first. */
  async #renew(opened: Opened, answer: Answer): Promise<string | null> {
    // Only a device whose keys the server gives right can get the key. One it left out has to join again.
    const stay = answer.devices.flatMap((d): Public[] => {
      if (!opened.contents.devices.some((a) => a.id === d.id)) return [];
      try {
        return [checked(d)];
      } catch {
        return [];
      }
    });
    const devices = opened.contents.devices.filter((a) => stay.some((s) => s.id === a.id));
    const code = newCode();
    const contents = { ...opened.contents, devices, code_made: unixNow() };
    const pin = { ...opened.pin, generation: opened.pin.generation + 1 };
    return (await this.#send({ ...opened, contents, pin }, stay, code)) ? code : null;
  }

  /** Saves, with an envelope for each device let in. False when another save came first. */
  async #send(opened: Opened, envelopes: readonly Public[], code?: string): Promise<boolean> {
    const pin: Pin = { ...opened.pin, revision: opened.pin.revision + 1, key: b64(opened.key), devices: ids(opened.contents) };
    const of: Of = { account: this.account, keychain: pin.keychain, generation: pin.generation };
    const plain = JSON.stringify(opened.contents);
    if (utf8ToBytes(plain).length > MAX_BYTES) throw new Refused(FULL);
    const saved = await this.service.save({
      revision: pin.revision,
      generation: pin.generation,
      sealed: seal(of, pin.revision, opened.key, plain),
      ...(code ? { recovery: sealToCode(of, opened.key, code) } : {}),
      envelopes: Object.fromEntries(envelopes.map((to) => [to.id, sealEnvelope(of, opened.key, to, opened.device)])),
    });
    if (saved) await this.#remember({ ...opened, pin });
    return saved;
  }
}
