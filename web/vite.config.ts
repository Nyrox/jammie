import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

const backend = process.env.JAMMIE_BACKEND ?? "http://localhost:8080";

// Forward the browser's Host (changeOrigin: false) so the backend sees the dev server as its own
// origin: its CSRF check compares Origin with Host (cookie-authenticated mutations and the
// websocket get 403 otherwise), and URLs it builds from Host, such as the Last.fm callback,
// lead back to the dev server. For a backend behind a name-based reverse proxy that needs its
// own Host, set changeOrigin: true and add the dev origin to the server's JAMMIE_ALLOWED_ORIGINS.
const proxy = { target: backend, changeOrigin: false };

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  server: {
    port: 5173,
    proxy: {
      "/api/v1/ws": { ...proxy, ws: true },
      "/api": proxy,
      "/healthz": proxy,
    },
  },
  build: {
    outDir: "dist",
    sourcemap: true,
    chunkSizeWarningLimit: 1500,
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
  },
});
