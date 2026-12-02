import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    host: "127.0.0.1",
    port: 5173,
    proxy: {
      "/api": {
        target: "http://127.0.0.1:18790",
        changeOrigin: true,
        ws: true
      }
    }
  },
  build: {
    target: "es2022",
    sourcemap: false,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes("@xyflow")) {
            return "flow";
          }
          if (id.includes("@codemirror") || id.includes("@lezer")) {
            return "codemirror";
          }
          if (id.includes("echarts") || id.includes("zrender")) {
            return "charts";
          }
          if (id.includes("@tanstack") || id.includes("zustand")) {
            return "state";
          }
          return undefined;
        }
      }
    }
  }
});
