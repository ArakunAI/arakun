// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What scripts/deploy.mjs decides before it deploys: the cloud machine's image
// by the content of machine/, the config that pins it, and the adapters a
// release pins.
import { describe, expect, it } from "vitest";
import { adapterPackages, imageTag, newImageRefused, pinImage, type ImageFile } from "../scripts/deploy_image.ts";

const TOML = `name = "arakun-cloud-dev"

[[containers]]
name = "arakun-cloud-dev-machine"
class_name = "CloudMachine"

  [containers.images.server]
  dockerfile = "./machine/Dockerfile"
  build_context = "./machine"

[[migrations]]
tag = "v1"

[env.production]
name = "arakun-cloud"

[[env.production.containers]]
name = "arakun-cloud-machine"

  [env.production.containers.images.server]
  dockerfile = "./machine/Dockerfile"
  build_context = "./machine"

[[env.production.migrations]]
tag = "v1"
`;

const REF = `registry.cloudflare.com/ccb9d669cdd3197f708762cd21c4acfa/arakun-cloud-dev-cloudmachine-server@sha256:${"a".repeat(64)}`;

describe("the deploy's config", () => {
  it("pins the test Worker's image and leaves production's to build", () => {
    const out = pinImage(TOML, "", REF);
    expect(out).toContain(`  [containers.images.server]\n  image = "${REF}"\n\n[[migrations]]`);
    expect(out).toContain(`  [env.production.containers.images.server]\n  dockerfile = "./machine/Dockerfile"\n  build_context = "./machine"`);
  });

  it("pins production's image and leaves the test Worker's", () => {
    const out = pinImage(TOML, "production", REF);
    expect(out).toContain(`  [env.production.containers.images.server]\n  image = "${REF}"\n\n[[env.production.migrations]]`);
    expect(out).toContain(`  [containers.images.server]\n  dockerfile = "./machine/Dockerfile"`);
  });

  it("refuses a config whose image is not the one it knows", () => {
    expect(() => pinImage(TOML.replace(`build_context = "./machine"\n\n[[migrations]]`, `build_context = ".."\n\n[[migrations]]`), "", REF)).toThrow(
      /containers\.images\.server/,
    );
    expect(() => pinImage(TOML, "staging", REF)).toThrow(/staging/);
    const twice = TOML.replace("[[migrations]]", `  [containers.images.server]\n  dockerfile = "./machine/Dockerfile"\n  build_context = "./machine"\n\n[[migrations]]`);
    expect(() => pinImage(twice, "", REF)).toThrow(/once/);
  });
});

const file = (path: string, text: string, executable = false): ImageFile => ({ path, executable, bytes: new TextEncoder().encode(text) });

describe("the image's tag", () => {
  const files = [file("Dockerfile", "FROM node\n"), file("update", "#!/bin/sh\n", true), file("sudoers", "arakun ALL\n")];

  it("is the same for the same files, in any order", async () => {
    const tag = await imageTag(files);
    expect(tag).toMatch(/^machine-[0-9a-f]{32}$/);
    expect(await imageTag([...files].reverse())).toBe(tag);
  });

  it("changes with a byte, a mode, a name or a file more", async () => {
    const tag = await imageTag(files);
    const others = [
      [file("Dockerfile", "FROM node \n"), files[1]!, files[2]!],
      [files[0]!, file("update", "#!/bin/sh\n", false), files[2]!],
      [files[0]!, file("updater", "#!/bin/sh\n", true), files[2]!],
      [...files, file("gh", "")],
      // A name and its content cannot trade bytes.
      [file("Dockerfile", "FROM node\n"), file("update", "#!/bin/sh\n", true), file("sudoers", "arakun ALL\n"), file("", "")],
    ];
    const tags = await Promise.all(others.map((o) => imageTag(o)));
    // Names and bytes run together the same way here, and must not collide.
    expect(await imageTag([file("a", "b-c")])).not.toBe(await imageTag([file("a-b", "c")]));
    for (const t of tags) expect(t).not.toBe(tag);
    expect(new Set(tags).size).toBe(tags.length);
  });
});

describe("a new machine image", () => {
  it("goes to the test Worker, and to production only when a person said so", () => {
    expect(newImageRefused("", false)).toBeNull();
    expect(newImageRefused("production", true)).toBeNull();
    expect(newImageRefused("production", false)).toMatch(/notice.*--new-image/);
  });
});

describe("the adapters a release pins", () => {
  it("are read from its launch.rs", () => {
    const rs = `/// Claude
pub const CLAUDE_ACP_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp@0.102.0";
pub const CODEX_ACP_PACKAGE: &str = "@agentclientprotocol/codex-acp@2.6.0";
`;
    expect(adapterPackages(rs)).toEqual({ claude: "@agentclientprotocol/claude-agent-acp@0.102.0", codex: "@agentclientprotocol/codex-acp@2.6.0" });
  });

  it("are refused when one is missing or not a package at a version", () => {
    expect(() => adapterPackages(`pub const CLAUDE_ACP_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp@0.102.0";`)).toThrow(/CODEX_ACP_PACKAGE/);
    expect(() =>
      adapterPackages(`pub const CLAUDE_ACP_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp@latest";
pub const CODEX_ACP_PACKAGE: &str = "@agentclientprotocol/codex-acp@2.6.0";`),
    ).toThrow(/CLAUDE_ACP_PACKAGE/);
  });
});
