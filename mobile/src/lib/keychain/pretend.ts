// A server and a phone's secure store in memory, for the tests.
import { bytesToHex } from "@noble/hashes/utils.js";
import { sha256 } from "@noble/hashes/sha2.js";

import { unb64 } from "./crypto";
import type { Answer, DeviceRow, Home, Local, Save, Sealed, Service } from "./keychain";

export const ACCOUNT = 42;

/** The account's server, as far as a device can tell. */
export class Line implements Service {
  kept: Sealed | null = null;
  devices: DeviceRow[] = [];
  /** Runs before the next save: another device that is faster. */
  first: (() => Promise<unknown>) | null = null;
  down = false;

  async read(): Promise<Answer> {
    if (this.down) throw new Error("down");
    return structuredClone({ account_id: ACCOUNT, keychain: this.kept, devices: this.devices });
  }

  async save(save: Save): Promise<boolean> {
    const first = this.first;
    this.first = null;
    await first?.();
    const { revision, generation } = this.kept ?? { revision: 0, generation: 0 };
    const renewed = save.generation === generation + 1;
    if (save.revision !== revision + 1 || !(renewed || save.generation === generation)) return false;
    if (renewed !== (save.recovery !== undefined)) throw new Error("a recovery part goes with a new generation");
    this.kept = { revision: save.revision, generation: save.generation, sealed: save.sealed, recovery: save.recovery ?? this.kept!.recovery };
    if (renewed) this.devices = this.devices.filter((d) => d.envelope === null || save.envelopes[d.id]);
    for (const d of this.devices) if (renewed || d.envelope === null) d.envelope = save.envelopes[d.id] ?? d.envelope;
    return true;
  }

  async delete(): Promise<void> {
    this.kept = null;
    this.devices = [];
  }

  async join(sig_pub: string, enc_pub: string, name: string): Promise<void> {
    const id = bytesToHex(sha256(new Uint8Array([...unb64(sig_pub), ...unb64(enc_pub)])).subarray(0, 16));
    if (!this.devices.some((d) => d.id === id)) this.devices.push({ id, sig_pub, enc_pub, name, envelope: null });
  }

  async withdraw(id: string): Promise<void> {
    this.devices = this.devices.filter((d) => d.id !== id || d.envelope !== null);
  }
}

/** A phone's secure store. It keeps text, as the real one does. */
export class Drawer implements Home {
  text: string | null = null;

  async load(): Promise<Local | null> {
    return this.text === null ? null : (JSON.parse(this.text) as Local);
  }

  async keep(local: Local | null): Promise<void> {
    this.text = local && JSON.stringify(local);
  }
}
