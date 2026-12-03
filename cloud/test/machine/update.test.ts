// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// machine/update on a disk of its own, in each of its modes: a start waits for
// it only on a disk with nothing to run, and the update beside the server
// never changes what the server runs from. It runs as the test's user, with
// stand-ins for what only root or the machine's image has (id, install,
// chown, setpriv) and for npm. The server is never downloaded here: the disk
// has the one named.
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const SCRIPT = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../machine/update"), "utf8");

const SERVER = "v1.0.0";
const codex = (version: string) => `@agentclientprotocol/codex-acp@${version}`;
const codexDir = (version: string) => `agentclientprotocol+codex-acp@${version}`;

const STUBS: Record<string, string> = {
  id: "echo 0",
  chown: "exit 0",
  // install -d -o root -g root -m MODE DIR
  install: `mode=755
while [ $# -gt 1 ]; do
  case $1 in -m) mode=$2; shift 2 ;; -o | -g) shift 2 ;; *) shift ;; esac
done
mkdir -p "$1" && chmod "$mode" "$1"`,
  setpriv: `while [ "$1" != -- ]; do shift; done
shift
exec "$@"`,
  // \`install\` lays out an adapter's programs and logs the package; a
  // version 9.9.9 does not install. \`audit signatures\` passes.
  npm: `prefix= cmd= pkg=
while [ $# -gt 0 ]; do
  case $1 in
    --prefix | --cache) [ "$1" = --prefix ] && prefix=$2; shift 2 ;;
    install | audit) cmd=$1; shift ;;
    -*) shift ;;
    *) pkg=$1; shift ;;
  esac
done
[ "$cmd" = install ] || exit 0
echo "$pkg" >>"$NPM_LOG"
case $pkg in *@9.9.9) exit 1 ;; esac
sdk=$prefix/node_modules/@anthropic-ai/claude-agent-sdk-linux-x64
mkdir -p "$prefix/node_modules/.bin" "$sdk"
for f in .bin/claude-agent-acp .bin/codex-acp .bin/codex; do
  printf '#!/bin/sh\\necho 1\\n' >"$prefix/node_modules/$f" && chmod 755 "$prefix/node_modules/$f"
done
printf '#!/bin/sh\\necho 1\\n' >"$sdk/claude" && chmod 755 "$sdk/claude"`,
};

let dir: string;
let root: string;
let script: string;
let npmLog: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "arakun-update-"));
  root = join(dir, "disk");
  npmLog = join(dir, "npm.log");
  const bin = join(dir, "bin");
  mkdirSync(bin);
  for (const [name, body] of Object.entries(STUBS)) {
    writeFileSync(join(bin, name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  }
  // The disk and the stand-ins in place of the machine's.
  const local = SCRIPT.replace("root=/var/opt/arakun\n", `root='${root}'\n`).replace("export PATH=", `export PATH='${bin}':`);
  if (local === SCRIPT || !local.includes(`root='${root}'`) || !local.includes(`PATH='${bin}'`)) throw new Error("machine/update no longer sets root and PATH as this test expects");
  script = join(dir, "update");
  writeFileSync(script, local);
});

afterEach(() => {
  rmSync(dir, { recursive: true, force: true });
});

/// Runs the update with the versions the Worker names.
function update(mode: string | null, codexNamed: string | null = codex("1.0.0")) {
  const env: Record<string, string> = { PATH: process.env.PATH ?? "/usr/bin:/bin", HOME: dir, NPM_LOG: npmLog, ARAKUN_CLOUD_SERVER_VERSION: SERVER };
  if (codexNamed) env.ARAKUN_CLOUD_CODEX_ACP = codexNamed;
  const run = spawnSync("sh", mode ? [script, mode] : [script], { env, encoding: "utf8", timeout: 30_000 });
  if (run.error) throw run.error;
  return run.status;
}

/// Puts the server named on the disk, in use.
function serverOnDisk() {
  mkdirSync(join(root, "server", SERVER), { recursive: true });
  writeFileSync(join(root, "server", SERVER, "arakun-server"), "#!/bin/sh\necho 1\n");
  chmodSync(join(root, "server", SERVER, "arakun-server"), 0o755);
  symlinkSync(SERVER, join(root, "server", "current"));
}

/// Puts a codex adapter on the disk, in use.
function codexOnDisk(version: string) {
  const bin = join(root, "codex", codexDir(version), "node_modules", ".bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "codex-acp"), "#!/bin/sh\n");
  chmodSync(join(bin, "codex-acp"), 0o755);
  symlinkSync(codexDir(version), join(root, "codex", "current"));
}

const link = (part: string, name: string) => {
  try {
    return readlinkSync(join(root, part, name));
  } catch {
    return null;
  }
};
const installs = () => (existsSync(npmLog) ? readFileSync(npmLog, "utf8").trim().split("\n") : []);
const status = () => JSON.parse(readFileSync(join(root, "update.json"), "utf8"));

// `mv -T` and `readlink` as the machine's Debian has them.
describe.skipIf(process.platform !== "linux")("machine/update", () => {
  it("refuses a mode it does not know", () => {
    expect(update("sooner")).toBe(64);
  });

  describe("before the server starts (promote)", () => {
    it("makes the start wait on a disk with nothing to run", () => {
      expect(update("promote")).not.toBe(0);
      expect(status()).toMatchObject({ server: null, codex_acp: null, error: null });
    });

    it("makes the start wait when an adapter named is missing", () => {
      serverOnDisk();
      expect(update("promote")).not.toBe(0);
    });

    it("lets the server start at once on what the disk has, at any version, and downloads nothing", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      expect(update("promote", codex("2.0.0"))).toBe(0);
      expect(link("codex", "current")).toBe(codexDir("1.0.0"));
      expect(installs()).toEqual([]);
    });
  });

  describe("beside the server (later)", () => {
    it("stages the version named and leaves the one in use", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      expect(update("later", codex("2.0.0"))).toBe(0);
      expect(link("codex", "current")).toBe(codexDir("1.0.0"));
      expect(link("codex", "next")).toBe(codexDir("2.0.0"));
      expect(existsSync(join(root, "codex", codexDir("1.0.0"), "node_modules", ".bin", "codex-acp"))).toBe(true);
      expect(existsSync(join(root, "codex", codexDir("2.0.0"), "node_modules", ".bin", "codex-acp"))).toBe(true);
      expect(status()).toMatchObject({
        server: SERVER,
        codex_acp: codex("1.0.0"),
        next: { server: null, codex_acp: codex("2.0.0") },
        error: null,
      });
      // Staged once: the next run beside the server downloads nothing.
      expect(update("later", codex("2.0.0"))).toBe(0);
      expect(installs()).toEqual([codex("2.0.0")]);
    });

    it("does nothing when the disk has the version named", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      expect(update("later")).toBe(0);
      expect(link("codex", "next")).toBeNull();
      expect(installs()).toEqual([]);
    });

    it("keeps the one in use and says why when the version named fails", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      update("later", codex("9.9.9"));
      expect(link("codex", "current")).toBe(codexDir("1.0.0"));
      expect(link("codex", "next")).toBeNull();
      expect(status().error).toMatch(/could not install @agentclientprotocol\/codex-acp@9\.9\.9/);
    });
  });

  describe("at the next start", () => {
    it("switches to what was staged, before the server starts", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      update("later", codex("2.0.0"));
      expect(update("promote", codex("2.0.0"))).toBe(0);
      expect(link("codex", "current")).toBe(codexDir("2.0.0"));
      expect(link("codex", "next")).toBeNull();
      expect(existsSync(join(root, "codex", codexDir("1.0.0")))).toBe(false);
      expect(status()).toMatchObject({ codex_acp: codex("2.0.0"), next: { codex_acp: null } });
    });

    it("drops a staged version the Worker no longer names, and starts on the one in use", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      update("later", codex("2.0.0"));
      expect(update("promote", codex("3.0.0"))).toBe(0);
      expect(link("codex", "current")).toBe(codexDir("1.0.0"));
      expect(link("codex", "next")).toBeNull();
      expect(existsSync(join(root, "codex", codexDir("2.0.0")))).toBe(false);
    });

    it("keeps the reason the last update gave", () => {
      serverOnDisk();
      codexOnDisk("1.0.0");
      update("later", codex("9.9.9"));
      expect(update("promote", codex("9.9.9"))).toBe(0);
      expect(status().error).toMatch(/could not install/);
    });
  });

  describe("on a disk with nothing to run (no mode)", () => {
    it("switches to the version named at once", () => {
      serverOnDisk();
      expect(update(null, codex("2.0.0"))).toBe(0);
      expect(link("codex", "current")).toBe(codexDir("2.0.0"));
      expect(link("codex", "next")).toBeNull();
      expect(update("promote", codex("2.0.0"))).toBe(0);
    });
  });
});
