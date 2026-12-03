// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { defineConfig } from "vitest/config";

// src/life.ts needs no Workers runtime: the tests stand in for the container.
export default defineConfig({
  test: { include: ["test/*.test.ts"] },
});
