// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import type { Cell, Manifest } from "../../src/transfer";
import { api, newCanvas } from "./helpers";

const token = "transfer-test";

async function op<T>(name: string, body: unknown): Promise<T> {
  const res = await api(`/_transfer/do/CANVAS/${name}`, {
    method: "POST",
    body: JSON.stringify(body),
    token,
  });
  if (!res.ok) throw new Error(`${res.status} ${await res.text()}`);
  return (await res.json()) as T;
}

describe("transfer", () => {
  it("is not there for a session token", async () => {
    expect((await api("/_transfer/do/CANVAS")).status).toBe(401);
  });

  it("names every canvas and copies one's contents to another object", async () => {
    const c = await newCanvas("Moving");
    const list = await api("/_transfer/do/CANVAS", { token });
    expect(((await list.json()) as { names: string[] }).names).toContain(c.id);

    const m = await op<Manifest>(c.id, { op: "manifest" });
    expect(m.tables.find((t) => t.name === "pages")?.rows).toBe(1);
    const to = `copy-${c.id}`;
    await op(to, { op: "begin", manifest: m });
    for (const t of m.tables) {
      const page = await op<{ columns: string[]; rows: Cell[][]; next: number | null }>(c.id, {
        op: "rows",
        table: t.name,
        offset: 0,
      });
      expect(page.next).toBeNull();
      if (page.rows.length)
        await op(to, { op: "put_rows", table: t.name, columns: page.columns, rows: page.rows });
    }
    const got = await op<Manifest>(to, { op: "finish", manifest: m });
    expect(got.tables).toEqual(m.tables);
    expect(got.schema).toEqual(m.schema);
  });
});
