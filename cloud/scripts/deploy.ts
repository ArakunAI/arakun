#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Deploys the cloud Worker with a cloud machine image that changes only when
// machine/ does, and names the release its machines update their disks to.
//
//   node scripts/deploy.ts --env production --release v1.2.3 [--message <text>] [--new-image]
//   node scripts/deploy.ts --env "" [--release v1.2.3]      # the test Worker
//
// 1. The release (default: GitHub's latest) and the ACP adapters its
//    core/src/agent/launch.rs pins: the Worker hands them to each machine at
//    start, and machine/update brings the disk to them.
// 2. The image: tagged by a hash of machine/ (scripts/deploy_image.ts). When
//    the registry has that tag, its digest is used and nothing is built.
//    Otherwise it is built and pushed (Docker, linux/amd64). A new image starts
//    every machine from an empty disk, so production takes one only with
//    --new-image, after the owners' notice (cloud/README.md, "Cloud machines").
// 3. `cf deploy`, with the digest in CLOUD_MACHINE_IMAGE and the release and
//    adapters in CLOUD_SERVER_VERSION, CLOUD_CLAUDE_ACP and CLOUD_CODEX_ACP,
//    which cloudflare.config.ts reads.
//
// Node 24 or newer: it imports a .ts file. cf's sign-in, or
// CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID, as for any deploy.

import { execFileSync } from "node:child_process";
import { readdir, readFile, stat } from "node:fs/promises";
import { join, relative } from "node:path";
import { parseArgs } from "node:util";
import { SERVER_VERSION } from "../src/machine_versions.ts";
import { adapterPackages, imageTag, type ImageFile, newImageRefused } from "./deploy_image.ts";

const CLOUD = join(import.meta.dirname, "..");
const REPO = join(CLOUD, "..");
const MACHINE = join(CLOUD, "machine");
const REGISTRY = "registry.cloudflare.com";
/// The registry repository of each environment's image: the names wrangler
/// gave them when it built the image itself, so the old tags sit beside them.
const REPOSITORIES = { "": "arakun-cloud-dev-cloudmachine-server", production: "arakun-cloud-cloudmachine-server" };
type Env = keyof typeof REPOSITORIES;
const isEnv = (s: string | undefined): s is Env => s !== undefined && Object.hasOwn(REPOSITORIES, s);
/// The mode of cloudflare.config.ts for each environment; none is the test Worker.
const MODES: Record<Env, string[]> = { "": [], production: ["--mode", "prod"] };
const MANIFESTS = [
  "application/vnd.oci.image.index.v1+json",
  "application/vnd.oci.image.manifest.v1+json",
  "application/vnd.docker.distribution.manifest.list.v2+json",
  "application/vnd.docker.distribution.manifest.v2+json",
].join(", ");

const { values: args } = parseArgs({
  options: {
    env: { type: "string" },
    release: { type: "string" },
    message: { type: "string" },
    "new-image": { type: "boolean", default: false },
  },
});
const env = args.env;
if (!isEnv(env)) {
  console.error('usage: node scripts/deploy.ts --env production|"" [--release vX.Y.Z] [--message <text>] [--new-image]');
  process.exit(2);
}

type RunOptions = { env?: Record<string, string>; capture?: boolean };

function run(cmd: string, argv: string[], opts: RunOptions = {}): string {
  return execFileSync(cmd, argv, {
    cwd: CLOUD,
    encoding: "utf8",
    env: { ...process.env, ...opts.env },
    stdio: opts.capture ? ["ignore", "pipe", "inherit"] : "inherit",
  });
}

const cf = (argv: string[], opts?: RunOptions) => run("npx", ["cf", ...argv], opts);

const release = args.release ?? run("gh", ["release", "view", "--repo", "ArakunAI/arakun", "--json", "tagName", "--jq", ".tagName"], { capture: true }).trim();
if (!SERVER_VERSION.test(release)) {
  console.error(`${release} is not a release`);
  process.exit(2);
}
const adapters = adapterPackages(execFileSync("git", ["show", `${release}:core/src/agent/launch.rs`], { cwd: REPO, encoding: "utf8" }));

async function machineFiles(dir: string): Promise<ImageFile[]> {
  const out: ImageFile[] = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await machineFiles(path)));
    else if (entry.isFile()) {
      out.push({ path: relative(MACHINE, path), executable: ((await stat(path)).mode & 0o111) !== 0, bytes: new Uint8Array(await readFile(path)) });
    } else throw new Error(`${path} is neither a file nor a folder`);
  }
  return out;
}

/// The digest the registry has for repository:tag, or null.
async function digestOf(repository: string, tag: string): Promise<string | null> {
  const cred: { account_id: string; username: string; password: string } = JSON.parse(
    cf(["containers", "registries", "credentials", "generate", REGISTRY, "--expiration-minutes", "5", "--permissions", "pull"], { capture: true }),
  );
  const res = await fetch(`https://${REGISTRY}/v2/${cred.account_id}/${repository}/manifests/${tag}`, {
    method: "HEAD",
    headers: { authorization: `Basic ${Buffer.from(`${cred.username}:${cred.password}`).toString("base64")}`, accept: MANIFESTS },
  });
  if (res.status === 404) return null;
  const digest = res.headers.get("docker-content-digest");
  if (!res.ok || !digest || !/^sha256:[0-9a-f]{64}$/.test(digest)) throw new Error(`the registry answered ${res.status} for ${repository}:${tag}`);
  return `${REGISTRY}/${cred.account_id}/${repository}@${digest}`;
}

const repository = REPOSITORIES[env];
const tag = await imageTag(await machineFiles(MACHINE));
let ref = await digestOf(repository, tag);
if (ref) {
  console.log(`machine image ${tag} is in the registry: the machines keep their disks`);
} else {
  const refused = newImageRefused(env, args["new-image"]);
  if (refused) {
    console.error(`machine/ changed: its image ${tag} is new, and every cloud machine would start from an empty disk.\n${refused}`);
    process.exit(1);
  }
  console.log(`machine image ${tag} is new: building and pushing it`);
  // Built, then pushed under its tag in a step of its own: `build -p` pushes
  // nothing when the registry has the same image under another tag, and the
  // tag would then be missing.
  cf(["containers", "build", "machine", "-t", `${repository}:${tag}`]);
  cf(["containers", "push", "-t", `${repository}:${tag}`]);
  ref = await digestOf(repository, tag);
  if (!ref) throw new Error(`${repository}:${tag} is not in the registry after the push`);
}

console.log(`deploying with ${ref}, ${release}, ${adapters.claude}, ${adapters.codex}`);
cf(["deploy", ...MODES[env], ...(args.message ? ["--message", args.message] : [])], {
  env: {
    CLOUD_MACHINE_IMAGE: ref,
    CLOUD_SERVER_VERSION: release,
    CLOUD_CLAUDE_ACP: adapters.claude,
    CLOUD_CODEX_ACP: adapters.codex,
  },
});
