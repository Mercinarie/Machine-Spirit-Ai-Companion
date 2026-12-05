/// <reference types="vitest/config" />
import { defineConfig } from "vite";

// Tauri expects a fixed dev port and serves the built files from dist/ in release.
// Nothing here loads from a CDN: three.js is bundled from npm (plan section 1, privacy).
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    chunkSizeWarningLimit: 1500,
    // Two pages: the body (index.html) and the chat panel (chat.html). The harness pages
    // (dev.html, chat-dev.html) are for `npm run dev` only and are not built.
    rolldownOptions: {
      input: { index: "index.html", chat: "chat.html" },
    },
  },
  // The theme test reads the stylesheets as text (?raw); without this vitest hands it
  // empty strings.
  test: { css: true },
});
