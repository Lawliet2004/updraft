import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, host: "localhost" },
  build: { target: "es2023", assetsInlineLimit: 0 },
  test: { environment: "happy-dom", setupFiles: "src/test-setup.ts" },
});
