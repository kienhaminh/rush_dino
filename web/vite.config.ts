import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  server: {
    host: "127.0.0.1",
    port: Number(process.env.RUSHDINO_WEB_VITE_PORT ?? 5173),
    strictPort: true,
    allowedHosts: ["127.0.0.1", "localhost"],
    cors: false,
    proxy: {
      "/api": {
        target: `http://127.0.0.1:${process.env.RUSHDINO_WEB_PORT ?? 3000}`,
        changeOrigin: true,
        ws: true,
      },
      "/studio-frame": {
        target: `http://127.0.0.1:${process.env.RUSHDINO_WEB_PORT ?? 3000}`,
        changeOrigin: true,
      },
      "/healthz": {
        target: `http://127.0.0.1:${process.env.RUSHDINO_WEB_PORT ?? 3000}`,
        changeOrigin: true,
      },
    },
  },
});
