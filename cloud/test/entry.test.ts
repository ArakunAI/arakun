// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { expect, it } from "vitest";
import * as entry from "../src/index";

// workerd refuses to start a Worker whose entry module exports a plain value,
// but vitest imports the module itself and never sees that error.
it("exports only the handler and classes", () => {
  const { default: handler, ...named } = entry;
  expect(handler).toBeTypeOf("object");
  expect(Object.entries(named).filter(([, value]) => typeof value !== "function")).toEqual([]);
});
