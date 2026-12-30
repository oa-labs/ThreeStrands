import { defineConfig, globalIgnores } from "eslint/config";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default defineConfig([
  globalIgnores([
    ".ci-cargo-cache/",
    "artifacts/",
    "coverage/",
    ".delta/",
    "dist/",
    "site/dist/",
    "node_modules/",
    "playwright-report/",
    "src-tauri/gen/",
    "src-tauri/target/",
    "target/",
    "test-results/",
  ]),
  {
    files: ["src/**/*.{ts,tsx}", "apps/mobile/**/*.{ts,tsx}", "site/**/*.{ts,tsx}"],
    // Files also carry directives for rules enforced by eslint.config.js only.
    linterOptions: {
      reportUnusedDisableDirectives: "off",
    },
    languageOptions: {
      globals: {
        ...globals.browser,
        ...globals.node,
      },
      parser: tseslint.parser,
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    plugins: {
      "@typescript-eslint": tseslint.plugin,
      // Registered so existing react-hooks disable directives resolve here too.
      "react-hooks": reactHooks,
    },
    rules: {
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-misused-promises": "error",
    },
  },
]);
