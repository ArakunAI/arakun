import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// The Worker and the desktop app serve dist/ as it is, so the file names
// carry no hash and the page can be checked in and diffed.
export default defineConfig({
  root: ".",
  base: "./",
  // The page's static files (service worker, manifest, icons, fonts) live in
  // mobile/public, with the Expo app that will take the page's place.
  publicDir: "../mobile/public",
  plugins: [react()],
  // The protocol lives in mobile/src/lib, shared with the Expo app. Its imports
  // resolve from here, so the page builds without mobile/node_modules and has
  // one React.
  // This folder's tsconfig for every file, not mobile/'s, which extends Expo's.
  tsconfig: "tsconfig.json",
  resolve: { dedupe: ["@noble/ciphers", "@noble/curves", "@noble/hashes", "@tanstack/react-query", "react", "react-dom"] },
  server: { fs: { allow: [".", "../mobile/src/lib", "../mobile/public"] } },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: ["safari16.4", "chrome111"],
    modulePreload: { polyfill: false },
    rollupOptions: {
      input: "index.html",
      output: {
        entryFileNames: "assets/app.js",
        chunkFileNames: "assets/[name].js",
        assetFileNames: "assets/[name][extname]",
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["src/test/setup.ts"],
    // Vitest empties CSS by default; the token lint reads it as ?raw text.
    css: { include: [/\.css\?raw$/] },
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
