import { readFileSync } from "node:fs";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

const { version: appVersion } = JSON.parse(
  readFileSync(new URL("./package.json", import.meta.url), "utf8"),
) as { version: string };

if (process.env.VITEST) {
  // Date and Intl code must not pass or fail depending on the machine. Set
  // before workers start so they inherit it. New York observes DST, so
  // transition edges remain reachable in tests that construct them.
  process.env.TZ = "America/New_York";
  process.env.LANG = "en_US.UTF-8";
  process.env.LC_ALL = "en_US.UTF-8";
}

export default defineConfig(({ command }) => ({
  plugins: [react()],
  define: {
    // The demo client ships only in the dev server, tests, and builds made with
    // DEMO_CLIENT=1; release builds leave it out.
    __DEMO_CLIENT__: JSON.stringify(command === "serve" || process.env.DEMO_CLIENT === "1"),
    __APP_VERSION__: JSON.stringify(appVersion),
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome105" : "safari13",
    minify: process.env.TAURI_ENV_DEBUG ? false : "oxc",
    sourcemap: true,
    rolldownOptions: {
      output: {
        // Keep large third-party libraries out of the app chunk.
        codeSplitting: {
          groups: [
            { name: "jodit", test: /node_modules[\\/](jodit)[\\/]/ },
            { name: "react", test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/ },
            { name: "sanitizer", test: /node_modules[\\/](dompurify|postcss|postcss-selector-parser|cssesc|nanoid|picocolors|util-deprecate|source-map-js)[\\/]/ },
          ],
        },
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    include: ["{src,apps/mobile}/**/*.{test,spec}.{ts,tsx}"],
    exclude: ["tests/e2e/**", "node_modules/**", "dist/**", ".delta/**/node_modules/**"],
    // Several agents and the developer often run the suite at once on one
    // machine; half the cores leaves room so concurrent runs don't starve and
    // time out. CI runners are small and dedicated, so they keep the default.
    maxWorkers: process.env.CI ? undefined : "50%",
    // Leaves room for several 5 s Testing Library waits in one App test.
    testTimeout: 20_000,
  },
}));
