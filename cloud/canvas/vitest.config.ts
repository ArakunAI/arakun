// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cloudflareTest, readD1Migrations } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

/**
 * Tokens the tests sign in with (StaticVerifier). test/setup.ts puts 1001 on the allowlist;
 * 2002 gets in with the `canvas` flag alone; 4242 has neither.
 */
export const TEST_TOKENS =
  "owner-token:1001,second-token:1001,stranger-token:4242,viewer-token:777,flagged-token:2002:canvas";

export default defineConfig(async () => {
  const migrations = await readD1Migrations("./migrations");
  return {
    test: {
      projects: [
        {
          plugins: [
            cloudflareTest({
              wrangler: { configPath: "./wrangler.toml" },
              miniflare: {
                bindings: {
                  TEST_MIGRATIONS: migrations,
                  DEV_TOKENS: TEST_TOKENS,
                  ACCOUNT_ORIGIN: "",
                  TRANSFER_SECRET: "transfer-test",
                },
              },
            }),
          ],
          test: {
            name: "worker",
            include: ["test/*.test.ts"],
            setupFiles: ["./test/setup.ts"],
          },
        },
      ],
    },
  };
});
