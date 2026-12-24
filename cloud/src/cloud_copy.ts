// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The copy of a cloud machine's files in R2, for a start that has no snapshot
// to come from: a new image, a snapshot past its 30 days, or one that broke
// (docs/adr/0005). The machine's object (cloud_machine.ts) saves it as the
// machine goes to sleep, after the agents stopped and `model-env forget` took
// their sign-ins and keys off the disk, and puts it back on a start from the
// image, before the server runs.
//
// `DirectoryBackup` of @cloudflare/sandbox does the work: a helper in the
// container packs a folder and sends it through `DirectoryBackupGateway`, which
// lets it reach that one object only. The machine needs no R2 key.
//
// The objects of a machine are under `<label>/` in the COPIES bucket. A save
// writes new ones and then removes the rest; the daily run removes those of
// machines that are gone, for a removal that could not.

import { DirectoryBackup, SandboxBackupError, type DirectoryBackupGatewayBinding, type DirectoryBackupRecord } from "@cloudflare/sandbox";
import { REBUILT } from "./cloud_copy_rebuilt";
import { RELEASES } from "./cloud_release";
import { report } from "./telemetry";
import type { Env } from "./util";

/// The helper `DirectoryBackup` runs. The image does not have it, and adding
/// it there would be a new image, so a machine fetches it once: the one layer
/// of `cloudflare/sandbox` on Docker Hub at the version of the package, which
/// must match, checked against both hashes.
const SHIM = "/usr/local/bin/sandbox-shim";
const SHIM_SHA256 = "4c99ed1b832a302ead75aaa4942dbe6f071e2f115b98f7ed16b4a91ebd3025bd";
const SHIM_LAYER = "f7a1c91dcb86ff275307a455c11809413cf7c07d7dfc09f6222c87ed5a3b7ab3";
/// The CA of this start (cloud_egress.ts). A restore runs before the
/// entrypoint adds it to the system's store, so the script trusts it by itself.
const START_CA = "/etc/cloudflare/certs/cloudflare-containers-ca.crt";
const INSTALL_SHIM = `set -eu
has() { echo "${SHIM_SHA256}  $1" | sha256sum -c --status 2>/dev/null; }
has ${SHIM} && exit 0
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cat /etc/ssl/certs/ca-certificates.crt >"$dir/ca"
cat ${START_CA} >>"$dir/ca" 2>/dev/null || true
get() { curl -fsSL --cacert "$dir/ca" --retry 2 --max-time 30 "$@"; }
token=$(get "https://auth.docker.io/token?service=registry.docker.io&scope=repository:cloudflare/sandbox:pull" | jq -er .token)
get -H "Authorization: Bearer $token" -o "$dir/layer" "https://registry-1.docker.io/v2/cloudflare/sandbox/blobs/sha256:${SHIM_LAYER}"
echo "${SHIM_LAYER}  $dir/layer" | sha256sum -c --status
tar -xzf "$dir/layer" -C "$dir" --no-same-owner usr/local/bin/sandbox-shim
has "$dir/usr/local/bin/sandbox-shim"
install -o root -g root -m 755 "$dir/usr/local/bin/sandbox-shim" ${SHIM}`;

/// The folders a copy holds, by name in its record. The patterns are
/// .gitignore's, from the folder, and REBUILT adds to them. `model-env forget` has removed the plan
/// sign-ins by then; they are named here too, with where other tools keep
/// theirs, so a copy holds none whatever happened before.
const FOLDERS = {
  work: { dir: "/work", exclude: [] },
  home: {
    dir: "/home/agent",
    exclude: [
      "/.cache/",
      "/.npm/",
      "/.cargo/registry/",
      "/.rustup/",
      "/.claude/.credentials.json",
      "/.codex/auth.json",
      "/.ssh/",
      "/.aws/",
      "/.docker/config.json",
      "/.config/gh/",
      "/.config/gcloud/",
      "/.git-credentials",
      "/.netrc",
      "/.npmrc",
    ],
  },
} as const;
type Folder = keyof typeof FOLDERS;
const NAMES = Object.keys(FOLDERS) as Folder[];

/// A copy, as the machine's object keeps it.
export interface Copy {
  /// Unix milliseconds when it was started.
  at: number;
  folders: Record<Folder, DirectoryBackupRecord>;
}

type Container = ConstructorParameters<typeof DirectoryBackup>[0];

/// What the lifecycle needs of the copies, so tests can stand in for them.
export interface Copies {
  save(box: Container, label: string, signal: AbortSignal): Promise<Copy>;
  restore(box: Container, label: string, copy: Copy, signal: AbortSignal): Promise<void>;
  /// Routes the container's copies, before a handler for all of its HTTP does.
  route(box: Container, label: string): Promise<void>;
  /// Copies another machine's copy to this one.
  adopt(from: string, label: string, copy: Copy): Promise<void>;
  /// Removes the machine's objects, except those of the copies in `keep`.
  sweep(label: string, keep: Copy[]): Promise<void>;
}

/// The file whose presence lets a held start go on.
const READY = "/run/arakun-copy-ready";
/// How long a held start waits for its files at most. Longer than
/// RESTORE_MS, so a restore that is given up on is over before the server runs.
const HOLD_SECONDS = 330;
/// How long putting a copy back may take.
export const RESTORE_MS = 5 * 60 * 1000;

/// What a start that gets its copy back runs before the entrypoint. The folders
/// are replaced whole, so nothing may run in them before.
export const HOLD = `n=0; while [ ! -e ${READY} ] && [ "$n" -lt ${HOLD_SECONDS * 5} ]; do sleep 0.2; n=$((n + 1)); done`;

/// Lets a held start go on.
export async function release(box: Container): Promise<void> {
  await run(box, ["touch", READY]);
}

/// Whether trying the restore again cannot help: the object is gone or is not
/// what was saved.
export function lost(e: unknown): boolean {
  return SandboxBackupError.is(e) && (e.code === "BACKUP_NOT_FOUND" || e.code === "BACKUP_INTEGRITY");
}

async function run(box: Container, cmd: string[], signal?: AbortSignal): Promise<void> {
  const code = await (await box.exec(cmd, { stdout: "ignore", stderr: "ignore", signal })).exitCode;
  if (code !== 0) throw new Error(`${cmd[0]} exited ${code}`);
}

export class R2Copies implements Copies {
  constructor(
    private readonly gateway: DirectoryBackupGatewayBinding,
    private readonly bucket: R2Bucket,
  ) {}

  private of(box: Container, label: string): DirectoryBackup {
    return new DirectoryBackup(box, this.gateway, { binding: "COPIES", prefix: `${label}/` });
  }

  route(box: Container, label: string): Promise<void> {
    return this.of(box, label).intercept();
  }

  async save(box: Container, label: string, signal: AbortSignal): Promise<Copy> {
    const at = Date.now();
    await run(box, ["sh", "-c", INSTALL_SHIM], signal);
    const backup = this.of(box, label);
    const save = async (name: Folder) => {
      const { dir, exclude } = FOLDERS[name];
      const found = await (await box.exec(["sh", "-c", REBUILT, "sh", dir], { user: "agent", env: { HOME: FOLDERS.home.dir }, stderr: "ignore", signal })).output();
      const rebuilt = new TextDecoder().decode(found.stdout).split("\n").filter(Boolean);
      return backup.backup({ dir, exclude: [...exclude, ...rebuilt], name, signal });
    };
    return { at, folders: { work: await save("work"), home: await save("home") } };
  }

  async restore(box: Container, label: string, copy: Copy, signal: AbortSignal): Promise<void> {
    await run(box, ["sh", "-c", INSTALL_SHIM], signal);
    const backup = this.of(box, label);
    for (const name of NAMES) await backup.restore(copy.folders[name], { signal });
    // A copy keeps no setgid bit, and /work needs it (machine/Dockerfile): what
    // the server and the agents make there belongs to the group of both.
    await run(box, ["find", FOLDERS.work.dir, "-type", "d", "-group", "work", "-exec", "chmod", "g+s", "{}", "+"], signal);
  }

  async adopt(from: string, label: string, copy: Copy): Promise<void> {
    for (const name of NAMES) {
      const { id, size } = copy.folders[name];
      const to = keyOf(label, id);
      // There from a try that stopped halfway.
      if ((await this.bucket.head(to))?.size === size) continue;
      const found = await this.bucket.get(keyOf(from, id));
      if (!found) throw new Error(`the ${name} folder of the checkpoint is gone`);
      await this.bucket.put(to, found.body, { customMetadata: found.customMetadata, httpMetadata: found.httpMetadata });
    }
  }

  async sweep(label: string, keep: Copy[]): Promise<void> {
    const kept = new Set(keep.flatMap((c) => NAMES.map((n) => keyOf(label, c.folders[n].id))));
    await removeAll(this.bucket, `${label}/`, (key) => !kept.has(key));
  }
}

/// Where `DirectoryBackup` keeps a folder.
const keyOf = (label: string, id: string) => `${label}/${id}.tar.zst`;

/// Removes the objects under `prefix` that `drop` picks.
async function removeAll(bucket: R2Bucket, prefix: string, drop: (key: string) => boolean): Promise<void> {
  let cursor: string | undefined;
  do {
    const page = await bucket.list({ prefix, cursor });
    const keys = page.objects.map((o) => o.key).filter(drop);
    if (keys.length > 0) await bucket.delete(keys);
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
}

/// The daily run: removes the copies of machines that no longer exist. A
/// machine's row is there before its first copy and goes after its object.
export async function sweepCopies(env: Env): Promise<void> {
  const bucket = env.COPIES;
  if (!bucket) return;
  let cursor: string | undefined;
  do {
    const page = await bucket.list({ delimiter: "/", cursor });
    for (const prefix of page.delimitedPrefixes) {
      try {
        if (prefix === RELEASES) {
          await removeAll(bucket, prefix, (key) => !key.startsWith(`${RELEASES}${env.CLOUD_SERVER_VERSION}/`));
          continue;
        }
        const row = await env.DB.prepare("SELECT 1 FROM cloud_machines WHERE label = ?").bind(prefix.slice(0, -1)).first();
        if (!row) await removeAll(bucket, prefix, () => true);
      } catch (e) {
        report("cloud copies: could not remove those of a machine that is gone", e, { label: prefix.slice(0, -1) });
      }
    }
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
}
