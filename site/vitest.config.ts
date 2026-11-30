import { defineConfig } from "vitest/config";

// Browser-free checks of the site's docs and changelog renderers.
export default defineConfig({
  test: { environment: "node", include: ["site/**/*.test.ts"] },
});
