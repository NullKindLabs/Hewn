import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Afterquill desktop frontend. No remote origins are allowed by the Tauri CSP; every font and asset
// is bundled from local npm packages.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
  },
  preview: {
    port: 4173,
    strictPort: true,
    host: "127.0.0.1",
  },
  build: {
    target: "es2021",
    sourcemap: false,
    outDir: "dist",
  },
});
