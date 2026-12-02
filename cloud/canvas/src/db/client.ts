// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { drizzle } from "drizzle-orm/d1";
import * as schema from "./schema";

/** Drizzle over the Worker's D1 binding. */
export function createDb(d1: D1Database) {
  return drizzle(d1, { schema, casing: "snake_case" });
}

export type Db = ReturnType<typeof createDb>;
export { schema };
