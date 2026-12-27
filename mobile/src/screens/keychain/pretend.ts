// The account's server in memory for the tests of screens with the keychain,
// with one cloud environment, and a second device that is the library alone.
import type { Request } from "../../account/client";
import type { CloudKeychain, CloudMachine } from "../../lib/cloud";
import { Keychain } from "../../lib/keychain/keychain";
import { ACCOUNT, Drawer, Line } from "../../lib/keychain/pretend";

export const LABEL = "abcdefghijklmnop";

interface Given {
  name: string;
  variable: string;
  hosts: string[];
  value: string;
}

export class Pretend {
  line = new Line();
  laptop = new Keychain(ACCOUNT, this.line, new Drawer());
  machine: CloudMachine = { label: LABEL, name: "lumen", running: true, snapshot: true, last_active: null, task_ms: 0, stopped: null };
  has: CloudKeychain = { state: "locked", secrets: [], at: null };
  /** The secrets given to the environment, newest last. */
  given: Given[][] = [];
  /** By variable, as the service keeps them while the environment has the secret. */
  placeholders: Record<string, string> = {};
  #made = 0;

  host = async (r: Request): Promise<[number, string]> => {
    const { line } = this;
    const path = new URL(r.url).pathname;
    const body = r.body ? JSON.parse(r.body) : undefined;
    const json = (v: unknown, status = 200): [number, string] => [status, JSON.stringify(v)];
    switch (`${r.method} ${path}`) {
      case "GET /me":
        return json({ github_id: ACCOUNT, login: "octo", flags: ["cloud"], notices: [] });
      case "GET /keychain":
        return line.down ? json({ error: "The server is busy." }, 503) : json(await line.read());
      case "PUT /keychain":
        return (await line.save(body)) ? json({}) : json({ error: "stale" }, 409);
      case "DELETE /keychain":
        return line.delete().then(() => [204, ""]);
      case "POST /keychain/devices":
        return line.join(body.sig_pub, body.enc_pub, body.name).then(() => json({}, 201));
      case "GET /cloud/machines":
        return json([{ ...this.machine, keychain: this.has.state }]);
      case `GET /cloud/machines/${LABEL}/keychain`:
        return json(this.has);
      case `PUT /cloud/machines/${LABEL}/keychain`: {
        const secrets = body.secrets as Given[];
        this.given.push(secrets);
        this.placeholders = Object.fromEntries(secrets.map((s) => [s.variable, this.placeholders[s.variable] ?? `stand-in ${++this.#made}`]));
        this.has = { state: "unlocked", secrets: secrets.map(({ value: _, ...s }) => s), at: Math.floor(Date.now() / 1000) };
        return json({ keychain: this.has, applied: true, placeholders: this.placeholders });
      }
      case `DELETE /cloud/machines/${LABEL}/keychain`:
        this.has = { state: "locked", secrets: [], at: null };
        return json(this.has);
    }
    if (r.method === "DELETE" && path.startsWith("/keychain/devices/")) return line.withdraw(path.split("/").pop()!).then(() => [204, ""]);
    return json({ error: "not found" }, 404);
  };
}
