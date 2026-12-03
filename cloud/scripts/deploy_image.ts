// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What scripts/deploy.mjs decides before it deploys, apart from the I/O.
//
// A snapshot restores only on the image it was taken from, so the cloud
// machine's image must stay the same from one deploy to the next unless
// machine/ changed. `wrangler deploy` with a Dockerfile builds again every
// time, under a new tag, and a build is not byte for byte the same (the
// layers' times, apt and npm fetch what is newest), so it would be a new image
// on every deploy. Instead the image is named by the content of machine/
// (`imageTag`), pushed under that tag once, and the deploy pins it by digest
// (`pinImage`).

import { ACP_PACKAGE } from "../src/machine_versions.ts";

export interface ImageFile {
  /// Relative to machine/, with `/` between folders.
  path: string;
  executable: boolean;
  bytes: Uint8Array;
}

/// The tag of the image built from these files: a hash of each file's name,
/// whether it may run, and its bytes, in the order of the names. Each field
/// goes in with its length, so no two sets of files give the same input.
export async function imageTag(files: ImageFile[]): Promise<string> {
  const sorted = [...files].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  const parts: Uint8Array[] = [];
  const enc = new TextEncoder();
  const field = (bytes: Uint8Array) => {
    parts.push(enc.encode(`${bytes.length}:`), bytes);
  };
  for (const f of sorted) {
    field(enc.encode(f.path));
    field(enc.encode(f.executable ? "x" : "-"));
    field(f.bytes);
  }
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", all));
  return `machine-${Array.from(hash.subarray(0, 16), (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

/// Why the deploy must stop before building an image the registry does not
/// have, or null to go on. A new image starts every machine from an empty
/// disk, so production takes one only when a person said so, after the
/// owners' notice; the test Worker always may.
export function newImageRefused(env: string, allowed: boolean): string | null {
  if (env !== "production" || allowed) return null;
  return 'Send the owners the notice first ("Cloud machines" in cloud/README.md), then deploy with --new-image.';
}

/// The image block of wrangler.toml for an environment ("" is the top level).
function imageBlock(env: string): string {
  const prefix = env === "" ? "" : `env.${env}.`;
  return `  [${prefix}containers.images.server]\n  dockerfile = "./machine/Dockerfile"\n  build_context = "./machine"\n`;
}

/// wrangler.toml with the environment's machine image pinned to `ref`, a
/// digest in the managed registry, in place of the Dockerfile it would build.
export function pinImage(toml: string, env: string, ref: string): string {
  const block = imageBlock(env);
  const at = toml.indexOf(block);
  if (at < 0 || toml.indexOf(block, at + 1) >= 0) {
    throw new Error(`wrangler.toml does not have the block below once; scripts/deploy_image.ts must learn its new form first:\n${block}`);
  }
  const header = block.slice(0, block.indexOf("\n") + 1);
  return toml.slice(0, at) + `${header}  image = "${ref}"\n` + toml.slice(at + block.length);
}


/// The adapters a release pins, from its core/src/agent/launch.rs.
export function adapterPackages(launchRs: string): { claude: string; codex: string } {
  const read = (name: string) => {
    const m = new RegExp(`^pub const ${name}: &str = "([^"]*)";$`, "m").exec(launchRs);
    if (!m || !ACP_PACKAGE.test(m[1]!)) throw new Error(`launch.rs has no ${name} that is a package at a version`);
    return m[1]!;
  };
  return { claude: read("CLAUDE_ACP_PACKAGE"), codex: read("CODEX_ACP_PACKAGE") };
}
