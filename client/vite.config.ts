import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  define: {
    __SENTRY_DSN__: JSON.stringify(process.env.SUPERMESSAGE_SENTRY_DSN ?? ""),
  },
  server: { port: 1420, strictPort: true },
  // A debug build keeps its code readable, so the stack frames in the log can be followed.
  build: { target: "safari18", minify: process.env.TAURI_ENV_DEBUG !== "true" },
  test: { environment: "jsdom", setupFiles: ["src/testSetup.ts"] },
});
