import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";

const PORT = process.env.HUNT_PORT || "7777";
// dev mode only: inject the backend's per-launch token (80-terminal/.run/token, chmod 600)
const devToken = () => ({
  name: "hunt-dev-token",
  apply: "serve" as const,
  transformIndexHtml(html: string) {
    let t = "";
    try { t = readFileSync(new URL("../.run/token", import.meta.url), "utf8").trim(); } catch { /* backend not started */ }
    return html.replace("</head>", `<script>window.HUNT_TOKEN=${JSON.stringify(t)};</script></head>`);
  },
});

export default defineConfig({
  plugins: [react(), devToken()],
  server: { host: "127.0.0.1", port: 5173, strictPort: true,
            proxy: { "/api": { target: `http://127.0.0.1:${PORT}`, changeOrigin: false } } },
  build: { outDir: "dist", emptyOutDir: true, chunkSizeWarningLimit: 1500 },
});
