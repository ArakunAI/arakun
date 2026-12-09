// The computer picked: kept for the next start with its key, and nothing
// kept that this app did not write.
import { loadPicked, pick, pickedComputer } from "./picked";
import type { SessionStore } from "./session";

function memory(value: string | null): SessionStore & { value: string | null } {
  return {
    value,
    async load() {
      return this.value;
    },
    async save(v) {
      this.value = v;
      return true;
    },
  };
}

const studio = { label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA", kind: "app" };

beforeEach(() => pick(null));

describe("the computer picked", () => {
  it("is read from what the last start kept", async () => {
    await loadPicked(memory(JSON.stringify(studio)));
    expect(pickedComputer()).toEqual(studio);
  });

  it("keeps only its label, name, key and kind", async () => {
    const kept = memory(null);
    await loadPicked(kept);
    pick({ ...studio, online: true, last_seen_at: 5 });
    expect(JSON.parse(kept.value!)).toEqual(studio);
    pick(null);
    expect(kept.value).toBeNull();
    expect(pickedComputer()).toBeNull();
  });

  it("is none when what was kept is not a computer", async () => {
    for (const raw of ["{", "null", JSON.stringify({ label: "aaaaaaaaaaaaaaaa", name: "Studio" })]) {
      await loadPicked(memory(raw));
      expect(pickedComputer()).toBeNull();
    }
  });
});
