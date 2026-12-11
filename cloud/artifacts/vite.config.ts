// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { cloudflare } from "@cloudflare/vite-plugin";
import { tanstackRouter } from "@tanstack/router-plugin/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, searchForWorkspaceRoot } from "vite";

export default defineConfig({
  plugins: [
    // Before react(): it writes src/routeTree.gen.ts from src/routes and
    // splits each route into its own chunk.
    tanstackRouter({ target: "react", autoCodeSplitting: true, routeFileIgnorePattern: "\\.test\\." }),
    react(),
    // The cloud Worker's local state, so `npm run dev` here serves what
    // `cf dev` in cloud/ stored in its local bucket.
    cloudflare({ persistState: { path: "../.cloudflare/state" } }),
  ],
  server: {
    // Where the cloud Worker's ARTIFACTS_ORIGIN points in development.
    port: 8789,
    strictPort: true,
    // The Geist files live once, in the repository's mobile/public/fonts.
    fs: { allow: [searchForWorkspaceRoot(process.cwd()), "../../mobile/public/fonts"] },
  },
});
