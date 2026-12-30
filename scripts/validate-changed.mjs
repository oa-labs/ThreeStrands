// Runs the subset of `agents.toml` validation checks affected by changed files.
// Cross-stack changes, unknown files, and empty diffs fail closed to full validation.
//
//   pnpm validate:changed
//   pnpm validate:changed -- --base origin/master --dry-run
import { spawn, spawnSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const FULL_JS_COMMANDS = [
  ["pnpm", "lint"],
  ["pnpm", "lint:types"],
  ["pnpm", "exec", "tsc", "--noEmit"],
  ["pnpm", "exec", "tsc", "--noEmit", "-p", "site"],
  ["pnpm", "test"],
];

const FULL_RUST_COMMANDS = [
  ["cargo", "test", "--manifest-path", "src-tauri/Cargo.toml"],
  ["cargo", "test", "--workspace"],
];

const SHARED_FRONTEND_FOR_RUST = new Set([
  "src/aiSettings.ts",
  "src/contactGroupStyles.json",
  "src/data/showcaseImages/ridge-line.jpg",
]);

const SITE_SHARED_FRONTEND = new Set([
  "src/helpDocs.ts",
  "src/gettingStartedSteps.ts",
  "src/settingsTransferCatalog.ts",
  "src/shortcutCatalog.ts",
  "src/commands.ts",
]);

const FRONTEND_ROOT_FILES = new Set([
  "index.html",
  "vite.config.ts",
  "tsconfig.json",
  "bunfig.toml",
]);

const ALL_JS_CONFIG_FILES = new Set([
  "package.json",
  "pnpm-lock.yaml",
  "pnpm-workspace.yaml",
  "eslint.config.js",
  "eslint.typecheck.config.js",
]);

const PLAYWRIGHT_CONFIG_FILES = new Set([
  "playwright.config.ts",
  "playwright.site.config.ts",
  "playwright.screenshots.config.ts",
]);

const COMMAND_HANDLER_FILES = new Set([
  "src-tauri/src/mobile.rs",
  "src-tauri/src/app_update.rs",
  "src-tauri/src/attachment_sharing.rs",
  "src-tauri/src/calendar_files.rs",
  "src-tauri/src/default_apps.rs",
  "src-tauri/src/gmail_signatures.rs",
  "src-tauri/src/mail_links.rs",
  "src-tauri/src/note_publishing.rs",
  "src-tauri/src/open_external.rs",
  "src-tauri/src/system_contacts.rs",
  "src-tauri/src/system_fonts.rs",
]);

const TAURI_ROOT_FILES = new Set([
  "rust-toolchain.toml",
  "deny.toml",
  "supply-chain-release-age.json",
  "evals/ai/cases.json",
]);

const PURE_META_FILES = new Set([
  "LICENSE",
  ".gitignore",
  ".gitattributes",
  ".env.example",
  "agents.toml",
]);

const SCRIPT_TEST_CMD = [
  "node",
  "--test",
  "scripts/release.test.mjs",
  "scripts/changelog.test.mjs",
  "scripts/license-rtf.test.mjs",
  "scripts/supply-chain.test.mjs",
  "scripts/test-frontend.test.mjs",
  "scripts/prune-cargo-cache.test.mjs",
  "scripts/validate-changed.test.mjs",
];

const WORKFLOW_TEST_CMD = [
  "node",
  "--test",
  "scripts/ci-workflows.test.mjs",
  "scripts/release.test.mjs",
  "scripts/supply-chain.test.mjs",
];

const CHANGELOG_TEST_CMD = ["node", "--test", "scripts/changelog.test.mjs"];

function normalizePath(file) {
  return file.replace(/\\/g, "/").replace(/^\.\//, "").trim();
}

function fullFallback(reason) {
  return {
    jsCommands: FULL_JS_COMMANDS.map((cmd) => [...cmd]),
    rustCommands: FULL_RUST_COMMANDS.map((cmd) => [...cmd]),
    scriptCommands: [],
    fullFallback: true,
    reasons: [reason],
  };
}

/**
 * Plans the validation commands required for `changedFiles`.
 */
export function planValidation(changedFiles) {
  const files = [...new Set(changedFiles.map(normalizePath).filter(Boolean))];
  if (!files.length) {
    return fullFallback("No changed files detected; running full validation.");
  }

  let lint = false;
  let lintTypes = false;
  let tscApp = false;
  let tscSite = false;
  let frontendTests = false;
  let commandContractOnly = false;
  let tauriTests = false;
  let workspaceTests = false;
  let changelogCheck = false;
  let scriptTests = false;
  let workflowTests = false;
  const reasons = [];

  for (const file of files) {
    if (SHARED_FRONTEND_FOR_RUST.has(file)) {
      lint = true;
      lintTypes = true;
      tscApp = true;
      frontendTests = true;
      tauriTests = true;
      reasons.push(`${file} is read by both frontend and src-tauri tests`);
    } else if (SITE_SHARED_FRONTEND.has(file)) {
      lint = true;
      lintTypes = true;
      tscApp = true;
      tscSite = true;
      frontendTests = true;
    } else if (
      file.startsWith("src/")
      || file.startsWith("apps/mobile/")
      || file.startsWith("public/")
      || file.startsWith("assets/")
      || FRONTEND_ROOT_FILES.has(file)
    ) {
      lint = true;
      if (
        file.startsWith("src/")
        || file.startsWith("apps/mobile/")
        || FRONTEND_ROOT_FILES.has(file)
      ) {
        lintTypes = true;
      }
      tscApp = true;
      frontendTests = true;
    } else if (ALL_JS_CONFIG_FILES.has(file)) {
      lint = true;
      lintTypes = true;
      tscApp = true;
      tscSite = true;
      frontendTests = true;
    } else if (file.startsWith("site/")) {
      lint = true;
      lintTypes = true;
      tscSite = true;
    } else if (file.startsWith("crates/") || file === "Cargo.toml" || file === "Cargo.lock") {
      workspaceTests = true;
      tauriTests = true;
    } else if (file.startsWith("src-tauri/src/commands/") || COMMAND_HANDLER_FILES.has(file)) {
      tauriTests = true;
      commandContractOnly = true;
      reasons.push(`${file} changes Tauri commands; adding commandContract check`);
    } else if (
      file.startsWith("src-tauri/")
      || file.startsWith(".cargo/")
      || file.startsWith("supply-chain/")
      || TAURI_ROOT_FILES.has(file)
    ) {
      tauriTests = true;
    } else if (file === "scripts/test-frontend.mjs") {
      scriptTests = true;
      frontendTests = true;
    } else if (file.startsWith("scripts/")) {
      scriptTests = true;
    } else if (file.startsWith(".github/workflows/")) {
      workflowTests = true;
    } else if (file.startsWith("tests/") || PLAYWRIGHT_CONFIG_FILES.has(file)) {
      lint = true;
      tscApp = true;
    } else if (file.startsWith("changes/") || file === "CHANGELOG.md") {
      changelogCheck = true;
    } else if (
      file.startsWith("docs/")
      || (!file.includes("/") && file.endsWith(".md"))
      || PURE_META_FILES.has(file)
    ) {
      reasons.push(`${file} is docs/metadata only`);
    } else {
      return fullFallback(`Unrecognized path "${file}"; falling back to full validation.`);
    }
  }

  const jsCommands = [];
  if (lint) jsCommands.push(["pnpm", "lint"]);
  if (lintTypes) jsCommands.push(["pnpm", "lint:types"]);
  if (tscApp) jsCommands.push(["pnpm", "exec", "tsc", "--noEmit"]);
  if (tscSite) jsCommands.push(["pnpm", "exec", "tsc", "--noEmit", "-p", "site"]);
  if (frontendTests) jsCommands.push(["pnpm", "test"]);
  else if (commandContractOnly) jsCommands.push(["pnpm", "test", "src/data/commandContract.test.ts"]);

  const scriptCommands = [];
  if (scriptTests) scriptCommands.push([...SCRIPT_TEST_CMD]);
  else if (workflowTests) scriptCommands.push([...WORKFLOW_TEST_CMD]);
  else if (changelogCheck) scriptCommands.push([...CHANGELOG_TEST_CMD]);

  const rustCommands = [];
  if (tauriTests) rustCommands.push(["cargo", "test", "--manifest-path", "src-tauri/Cargo.toml"]);
  if (workspaceTests) rustCommands.push(["cargo", "test", "--workspace"]);

  return {
    jsCommands,
    rustCommands,
    scriptCommands,
    fullFallback: false,
    reasons,
  };
}

function parseArgs(argv) {
  let base = "";
  let dryRun = false;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--dry-run") {
      dryRun = true;
    } else if (arg === "--base" && i + 1 < argv.length) {
      base = argv[i + 1];
      i += 1;
    } else {
      throw new Error(`Unknown argument "${arg}". Usage: node scripts/validate-changed.mjs [--base <ref>] [--dry-run]`);
    }
  }
  return { base, dryRun };
}

function gitLines(args) {
  const result = spawnSync("git", args, { encoding: "utf8" });
  if (result.error || result.status !== 0) {
    throw new Error(result.stderr?.trim() || result.error?.message || `git ${args.join(" ")} failed`);
  }
  return result.stdout.split("\n").map((line) => line.trim()).filter(Boolean);
}

function detectBaseRef() {
  const check = spawnSync("git", ["rev-parse", "--verify", "origin/master"], { stdio: "ignore" });
  return check.status === 0 ? "origin/master" : "master";
}

function collectChangedFiles(baseRef) {
  const committed = gitLines(["diff", "--name-only", `${baseRef}...HEAD`]);
  const unstaged = gitLines(["diff", "--name-only"]);
  const staged = gitLines(["diff", "--cached", "--name-only"]);
  const untracked = gitLines(["ls-files", "--others", "--exclude-standard"]);
  return [...new Set([...committed, ...unstaged, ...staged, ...untracked])];
}

function runCommand(cmd, env) {
  console.log(`==> ${cmd.join(" ")}`);
  return new Promise((resolvePromise) => {
    const child = spawn(cmd[0], cmd.slice(1), { stdio: "inherit", env });
    child.on("error", (error) => {
      console.error(`Failed to run ${cmd[0]}: ${error.message}`);
      resolvePromise(1);
    });
    child.on("close", (code, signal) => {
      resolvePromise(code ?? (signal ? 1 : 0));
    });
  });
}

async function runChain(commands, env) {
  for (const cmd of commands) {
    const code = await runCommand(cmd, env);
    if (code !== 0) return code;
  }
  return 0;
}

async function main() {
  const { base, dryRun } = parseArgs(process.argv.slice(2));
  let plan;
  try {
    const baseRef = base || detectBaseRef();
    const files = collectChangedFiles(baseRef);
    plan = planValidation(files);
    if (dryRun) {
      console.log(`Base: ${baseRef}`);
      console.log(`Changed files: ${files.length}`);
    }
  } catch (error) {
    console.warn(`Could not inspect git diff (${error.message}); falling back to full validation.`);
    plan = fullFallback(`git diff failed: ${error.message}`);
  }

  const chainA = [...plan.jsCommands, ...plan.scriptCommands];
  const chainB = [...plan.rustCommands];
  const jsEnv =
    chainB.length === 0 && !process.env.THREESTRANDS_TEST_WORKERS
      ? { ...process.env, THREESTRANDS_TEST_WORKERS: "max" }
      : process.env;

  if (dryRun) {
    if (plan.reasons.length) {
      for (const reason of plan.reasons) console.log(`Note: ${reason}`);
    }
    if (chainA.length === 0 && chainB.length === 0) {
      console.log("No validation commands needed.");
      return;
    }
    if (chainA.length) {
      console.log(`Chain A (JS/scripts${chainB.length === 0 && !process.env.THREESTRANDS_TEST_WORKERS ? ", THREESTRANDS_TEST_WORKERS=max" : ""}):`);
      for (const cmd of chainA) console.log(`  ${cmd.join(" ")}`);
    }
    if (chainB.length) {
      console.log("Chain B (Rust):");
      for (const cmd of chainB) console.log(`  ${cmd.join(" ")}`);
    }
    return;
  }

  if (chainA.length === 0 && chainB.length === 0) {
    console.log("No validation commands needed for these changes.");
    return;
  }

  const codes = await Promise.all([
    chainA.length ? runChain(chainA, jsEnv) : Promise.resolve(0),
    chainB.length ? runChain(chainB, process.env) : Promise.resolve(0),
  ]);
  const failed = codes.find((code) => code !== 0);
  if (failed !== undefined) {
    process.exitCode = failed;
    return;
  }
  console.log("==> Changed-path validation passed");
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
