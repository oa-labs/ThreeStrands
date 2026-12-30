import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { planValidation } from "./validate-changed.mjs";

const cmd = (parts) => parts.join(" ");

describe("planValidation", () => {
  it("runs only JS checks for a pure frontend edit", () => {
    const plan = planValidation(["src/Composer.tsx"]);
    assert.equal(plan.fullFallback, false);
    assert.deepEqual(plan.jsCommands.map(cmd), [
      "pnpm lint",
      "pnpm lint:types",
      "pnpm exec tsc --noEmit",
      "pnpm test",
    ]);
    assert.deepEqual(plan.rustCommands, []);
    assert.deepEqual(plan.scriptCommands, []);
  });

  it("includes src-tauri tests for shared frontend files read by Rust tests", () => {
    for (const file of [
      "src/aiSettings.ts",
      "src/contactGroupStyles.json",
      "src/data/showcaseImages/ridge-line.jpg",
    ]) {
      const plan = planValidation([file]);
      assert.equal(plan.fullFallback, false);
      assert.deepEqual(plan.rustCommands.map(cmd), [
        "cargo test --manifest-path src-tauri/Cargo.toml",
      ]);
      assert.deepEqual(plan.jsCommands.map(cmd), [
        "pnpm lint",
        "pnpm lint:types",
        "pnpm exec tsc --noEmit",
        "pnpm test",
      ]);
    }
  });

  it("includes site typecheck for site-shared frontend catalogs", () => {
    const plan = planValidation(["src/shortcutCatalog.ts"]);
    assert.deepEqual(plan.jsCommands.map(cmd), [
      "pnpm lint",
      "pnpm lint:types",
      "pnpm exec tsc --noEmit",
      "pnpm exec tsc --noEmit -p site",
      "pnpm test",
    ]);
    assert.deepEqual(plan.rustCommands, []);
  });

  it("runs only lint and site typecheck for site-only edits", () => {
    const plan = planValidation(["site/docs/compose.md"]);
    assert.deepEqual(plan.jsCommands.map(cmd), [
      "pnpm lint",
      "pnpm lint:types",
      "pnpm exec tsc --noEmit -p site",
    ]);
    assert.deepEqual(plan.rustCommands, []);
  });

  it("runs type-checked lint for mobile and eslint config edits", () => {
    for (const file of ["apps/mobile/App.tsx", "eslint.typecheck.config.js"]) {
      const plan = planValidation([file]);
      assert.ok(plan.jsCommands.map(cmd).includes("pnpm lint:types"), `${file} must run lint:types`);
    }
  });

  it("does not run type-checked lint for Playwright-only tests edits", () => {
    const plan = planValidation(["tests/compose.spec.ts"]);
    assert.deepEqual(plan.jsCommands.map(cmd), [
      "pnpm lint",
      "pnpm exec tsc --noEmit",
    ]);
  });

  it("runs only src-tauri tests for a src-tauri-only edit", () => {
    const plan = planValidation(["src-tauri/src/sync/tests.rs"]);
    assert.deepEqual(plan.jsCommands, []);
    assert.deepEqual(plan.scriptCommands, []);
    assert.deepEqual(plan.rustCommands.map(cmd), [
      "cargo test --manifest-path src-tauri/Cargo.toml",
    ]);
  });

  it("adds commandContract test when Tauri command handlers change", () => {
    const plan = planValidation(["src-tauri/src/commands/desktop.rs"]);
    assert.deepEqual(plan.jsCommands.map(cmd), [
      "pnpm test src/data/commandContract.test.ts",
    ]);
    assert.deepEqual(plan.rustCommands.map(cmd), [
      "cargo test --manifest-path src-tauri/Cargo.toml",
    ]);
  });

  it("runs src-tauri and workspace tests for crates edits without pnpm test", () => {
    const plan = planValidation(["crates/mail-mime/src/lib.rs"]);
    assert.deepEqual(plan.jsCommands, []);
    assert.deepEqual(plan.rustCommands.map(cmd), [
      "cargo test --manifest-path src-tauri/Cargo.toml",
      "cargo test --workspace",
    ]);
  });

  it("runs script tests for scripts edits and frontend tests when test-frontend.mjs changes", () => {
    const scriptOnly = planValidation(["scripts/release.mjs"]);
    assert.deepEqual(scriptOnly.jsCommands, []);
    assert.deepEqual(scriptOnly.rustCommands, []);
    assert.equal(scriptOnly.scriptCommands.length, 1);
    assert.match(cmd(scriptOnly.scriptCommands[0]), /^node --test .*scripts\/validate-changed\.test\.mjs$/);

    const runner = planValidation(["scripts/test-frontend.mjs"]);
    assert.deepEqual(runner.jsCommands.map(cmd), ["pnpm test"]);
    assert.equal(runner.scriptCommands.length, 1);
  });

  it("runs changelog check for changes/ edits and skips checks for pure docs", () => {
    const changelog = planValidation(["changes/my-feature.md"]);
    assert.deepEqual(changelog.jsCommands, []);
    assert.deepEqual(changelog.rustCommands, []);
    assert.deepEqual(changelog.scriptCommands.map(cmd), ["node --test scripts/changelog.test.mjs"]);

    const docs = planValidation(["README.md", "docs/imap-design.md"]);
    assert.equal(docs.fullFallback, false);
    assert.deepEqual(docs.jsCommands, []);
    assert.deepEqual(docs.rustCommands, []);
    assert.deepEqual(docs.scriptCommands, []);
  });

  it("fails closed to full validation on empty or unrecognized paths", () => {
    for (const input of [[], ["new-root-config.toml"]]) {
      const plan = planValidation(input);
      assert.equal(plan.fullFallback, true);
      assert.deepEqual(plan.jsCommands.map(cmd), [
        "pnpm lint",
        "pnpm lint:types",
        "pnpm exec tsc --noEmit",
        "pnpm exec tsc --noEmit -p site",
        "pnpm test",
      ]);
      assert.deepEqual(plan.rustCommands.map(cmd), [
        "cargo test --manifest-path src-tauri/Cargo.toml",
        "cargo test --workspace",
      ]);
    }
  });
});
