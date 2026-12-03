#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Deploys the cloud Worker with a cloud machine image that changes only when
// machine/ does, and names the release its machines update their disks to.
//
//   node scripts/deploy.mjs --env production --release v1.2.3 [--message <text>] [--new-image]
//   node scripts/deploy.mjs --env "" [--release v1.2.3]      # the test Worker
//
// 1. The release (default: GitHub's latest) and the ACP adapters its
//    core/src/agent/launch.rs pins: the Worker hands them to each machine at
//    start, and machine/update brings the disk to them.
// 2. The image: tagged by a hash of machine/ (scripts/deploy_image.ts). When
//    the registry has that tag, its digest is used and nothing is built.
//    Otherwise it is built and pushed (Docker, linux/amd64). A new image starts
//    every machine from an empty disk, so production takes one only with
//    --new-image, after the owners' notice (cloud/README.md, "Cloud machines").
// 3. `wrangler deploy` with a copy of wrangler.toml whose image is pinned to
//    that digest (wrangler.deploy.toml, removed after).
//
// Node 24 or newer: it imports a .ts file. wrangler's login, or
// CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID, as for any deploy.

import { execFileSync } from "node:child_process";
import { readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { join, relative } from "node:path";
import { parseArgs } from "node:util";
import { adapterPackages, imageTag, pinImage } from "./deploy_image.ts";

const CLOUD = join(import.meta.dirname, "..");
const REPO = join(CLOUD, "..");
const MACHINE = join(CLOUD, "machine");
const DEPLOY_CONFIG = "wrangler.deploy.toml";
const REGISTRY = "registry.cloudflare.com";
/// The registry repository of each environment's image: the names wrangler
/// gave them when it built the image itself, so the old tags sit beside them.
const REPOSITORIES = { "": "arakun-cloud-dev-cloudmachine-server", production: "arakun-cloud-cloudmachine-server" };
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
if (env === undefined || !(env in REPOSITORIES)) {
  console.error('usage: node scripts/deploy.mjs --env production|"" [--release vX.Y.Z] [--message <text>] [--new-image]');
  process.exit(2);
}

function run(cmd, argv, opts = {}) {
  return execFileSync(cmd, argv, { cwd: CLOUD, encoding: "utf8", stdio: opts.capture ? ["ignore", "pipe", "inherit"] : "inherit" });
}

const wrangler = (argv, opts) => run("npx", ["wrangler", ...argv], opts);

const release = args.release ?? run("gh", ["release", "view", "--repo", "ArakunHQ/arakun", "--json", "tagName", "--jq", ".tagName"], { capture: true }).trim();
if (!/^v\d{1,4}\.\d{1,4}\.\d{1,4}$/.test(release)) {
  console.error(`${release} is not a release`);
  process.exit(2);
}
const adapters = adapterPackages(execFileSync("git", ["show", `${release}:core/src/agent/launch.rs`], { cwd: REPO, encoding: "utf8" }));

async function machineFiles(dir) {
  const out = [];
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
async function digestOf(repository, tag) {
  const cred = JSON.parse(wrangler(["containers", "registries", "credentials", REGISTRY, "--pull", "--json"], { capture: true }));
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
  if (env === "production" && !args["new-image"]) {
    console.error(
      `machine/ changed: its image ${tag} is new, and every cloud machine would start from an empty disk.\n` +
        `Send the owners the notice first ("Cloud machines" in cloud/README.md), then deploy with --new-image.`,
    );
    process.exit(1);
  }
  console.log(`machine image ${tag} is new: building and pushing it`);
  // Built, then pushed under its tag in a step of its own: `build -p` pushes
  // nothing when the registry has the same image under another tag, and the
  // tag would then be missing.
  wrangler(["containers", "build", "machine", "-t", `${repository}:${tag}`]);
  wrangler(["containers", "push", `${repository}:${tag}`]);
  ref = await digestOf(repository, tag);
  if (!ref) throw new Error(`${repository}:${tag} is not in the registry after the push`);
}

const config = join(CLOUD, DEPLOY_CONFIG);
await writeFile(config, pinImage(await readFile(join(CLOUD, "wrangler.toml"), "utf8"), env, ref));
try {
  console.log(`deploying with ${ref}, ${release}, ${adapters.claude}, ${adapters.codex}`);
  wrangler([
    "deploy",
    "-c",
    DEPLOY_CONFIG,
    `--env=${env}`,
    "--var",
    `CLOUD_SERVER_VERSION:${release}`,
    "--var",
    `CLOUD_CLAUDE_ACP:${adapters.claude}`,
    "--var",
    `CLOUD_CODEX_ACP:${adapters.codex}`,
    ...(args.message ? ["--message", args.message] : []),
  ]);
} finally {
  await rm(config, { force: true });
}
