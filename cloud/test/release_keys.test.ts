// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The keys a cloud machine checks a release with (machine/release-keys) are
// the release keys in assets/, and only those: a machine that kept an old key
// after a rotation would refuse every new server.
import { describe, expect, it } from "vitest";
import machineKeys from "../machine/release-keys?raw";
import backup from "../../assets/release-key-backup.pub?raw";
import release from "../../assets/release-key.pub?raw";

const keyLines = (text: string) => text.split("\n").filter((l) => l.startsWith("RW"));

describe("the machine's release keys", () => {
  it("are assets/release-key.pub and its backup", () => {
    expect(keyLines(machineKeys).sort()).toEqual([...keyLines(release), ...keyLines(backup)].sort());
  });
});
