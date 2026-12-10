// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What scripts/deploy.mjs decides before it deploys: the cloud machine's image
// by the content of machine/, the config's image, and the adapters a
// release pins.
import { describe, expect, it } from "vitest";
import { adapterPackages, imageTag, machineImage, newImageRefused, type ImageFile } from "../scripts/deploy_image.ts";

const REF = `registry.cloudflare.com/ccb9d669cdd3197f708762cd21c4acfa/arakun-cloud-dev-cloudmachine-server@sha256:${"a".repeat(64)}`;

describe("the machine image in the config", () => {
  it("is the pinned image whenever the deploy pinned one", () => {
    expect(machineImage(true, REF)).toEqual({ reference: REF });
    expect(machineImage(false, REF)).toEqual({ reference: REF });
  });

  it("is the Dockerfile only for the test Worker", () => {
    expect(machineImage(false, undefined)).toEqual({ dockerfile: "./machine/Dockerfile", buildContext: "./machine" });
    expect(machineImage(false, "")).toEqual({ dockerfile: "./machine/Dockerfile", buildContext: "./machine" });
  });

  // A build would be a new image, and every machine would start from an empty disk.
  it("refuses to build the hosted Worker's", () => {
    expect(() => machineImage(true, undefined)).toThrow(/CLOUD_MACHINE_IMAGE/);
    expect(() => machineImage(true, "")).toThrow(/CLOUD_MACHINE_IMAGE/);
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
