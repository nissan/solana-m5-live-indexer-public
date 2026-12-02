import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// The feed page. Built into dist/; M5-002 decides what serves it.
export default defineConfig({
  plugins: [react()],
  test: { include: ["src/**/*.test.tsx"] },
});
