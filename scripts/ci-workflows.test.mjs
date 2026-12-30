import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { findStep, job, readWorkflow, steps as jobSteps, value } from "./workflowYaml.mjs";

// workflowYaml.mjs is indentation-based for jobs/steps, so the top-level
// `on:` block is parsed here with helpers anchored at column 0.
const indentOf = (line) => line.length - line.trimStart().length;
const isContent = (line) => line.trim() !== "" && !line.trim().startsWith("#");

/** Lines under a top-level `key:` key, up to the next top-level key. */
function topLevelBlock(text, key) {
  const lines = text.split("\n");
  const start = lines.findIndex((line) => indentOf(line) === 0 && line.trim() === `${key}:`);
  if (start < 0) return [];
  const body = [];
  for (const line of lines.slice(start + 1)) {
    if (isContent(line) && indentOf(line) === 0) break;
    body.push(line);
  }
  return body;
}

/** Lines under one `on:` trigger (indent 2), or undefined when absent. */
function triggerBlock(onLines, name) {
  const start = onLines.findIndex((line) => indentOf(line) === 2 && line.trim() === `${name}:`);
  if (start < 0) return undefined;
  const body = [];
  for (const line of onLines.slice(start + 1)) {
    if (isContent(line) && indentOf(line) <= 2) break;
    body.push(line);
  }
  return body;
}

function unquote(item) {
  const trimmed = item.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) || (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

/** List items under `key:` in a trigger block, or undefined when the key is absent. */
function listValue(blockLines, key) {
  const start = blockLines.findIndex((line) => isContent(line) && line.trim() === `${key}:`);
  if (start < 0) return undefined;
  const items = [];
  for (const line of blockLines.slice(start + 1)) {
    if (!isContent(line)) continue;
    if (line.trimStart().startsWith("- ")) {
      items.push(unquote(line.trimStart().slice(2)));
      continue;
    }
    break;
  }
  return items;
}

function hasKey(blockLines, key) {
  return blockLines.some((line) => line.trim() === `${key}:`);
}

function onBlock(text) {
  return topLevelBlock(text, "on");
}

// linux-build.yml and android-build.yml stay off pushes to master: the full
// Linux container packaging and Android NDK builds on every master land are
// heavy and duplicate the tag/release builds. Run them manually on a branch
// (`gh workflow run linux-build.yml --ref <branch>`) before landing, or via
// pull requests and tags.
const PUSH_TO_MASTER_WORKFLOWS = [
  "lint.yml",
  "windows-build.yml",
  "rust-format.yml",
  "supply-chain.yml",
  "site.yml",
];

const PR_AND_MANUAL_ONLY_WORKFLOWS = [
  "linux-build.yml",
  "android-build.yml",
];

describe("push-to-master CI triggers", () => {
  for (const file of PUSH_TO_MASTER_WORKFLOWS) {
    it(`${file} also runs on push to master`, async () => {
      const on = onBlock(await readWorkflow(file));
      assert.ok(triggerBlock(on, "pull_request"), `${file} must run on pull requests`);
      const push = triggerBlock(on, "push");
      assert.ok(push, `${file} must also run on push`);
      assert.ok(
        (listValue(push, "branches") ?? []).includes("master"),
        `${file} push trigger must include master`,
      );
    });
  }

  for (const file of PR_AND_MANUAL_ONLY_WORKFLOWS) {
    it(`${file} runs on pull requests and manual dispatch only, not on push to master`, async () => {
      const on = onBlock(await readWorkflow(file));
      assert.ok(triggerBlock(on, "pull_request"), `${file} must run on pull requests`);
      assert.notEqual(triggerBlock(on, "workflow_dispatch"), undefined, `${file} must run on manual workflow_dispatch`);
      assert.equal(triggerBlock(on, "push"), undefined, `${file} must not run on push to master`);
    });
  }

  for (const file of ["lint.yml", "windows-build.yml"]) {
    it(`${file} push trigger is unfiltered`, async () => {
      const push = triggerBlock(onBlock(await readWorkflow(file)), "push");
      assert.ok(push, `${file} must have a push trigger`);
      assert.equal(hasKey(push, "paths"), false, `${file} push must not filter by paths`);
      assert.equal(hasKey(push, "paths-ignore"), false, `${file} push must not ignore paths`);
    });
  }

  it("android-build.yml pull request paths are a non-empty filter and it has no push trigger", async () => {
    const on = onBlock(await readWorkflow("android-build.yml"));
    const paths = listValue(triggerBlock(on, "pull_request") ?? [], "paths") ?? [];
    assert.ok(paths.length > 0, "android-build.yml pull request paths must be a non-empty list");
    assert.ok(paths.includes("src/**"), "android-build.yml pull request paths must include src/**");
    assert.ok(paths.includes("apps/mobile/**"), "android-build.yml pull request paths must include apps/mobile/**");
    assert.equal(triggerBlock(on, "push"), undefined, "android-build.yml must not have a push trigger");
  });

  it("site.yml push paths omit only the changelog inputs", async () => {
    const on = onBlock(await readWorkflow("site.yml"));
    const pullPaths = listValue(triggerBlock(on, "pull_request") ?? [], "paths") ?? [];
    const expected = pullPaths.filter(
      (path) => path !== "CHANGELOG.md" && path !== "scripts/changelog.mjs",
    );
    assert.deepEqual(listValue(triggerBlock(on, "push") ?? [], "paths"), expected);
  });

  it("lint.yml runs this trigger test after installing dependencies", async () => {
    const lintSteps = jobSteps(job(await readWorkflow("lint.yml"), "check") ?? "");
    const triggerTest = findStep(lintSteps, "Test CI workflow triggers");
    assert.ok(triggerTest, "lint.yml must run the CI workflow trigger tests");
    assert.equal(value(triggerTest, "run"), "node --test scripts/ci-workflows.test.mjs");
    const installIndex = lintSteps.findIndex((step) => value(step, "name") === "Install dependencies");
    assert.ok(installIndex >= 0 && installIndex < lintSteps.indexOf(triggerTest));
  });
});

describe("push-safe build gating", () => {
  it("linux-build.yml keeps secrets behind the release input and cancels only superseded PR runs", async () => {
    const text = await readWorkflow("linux-build.yml");
    const concurrency = topLevelBlock(text, "concurrency").join("\n");
    assert.equal(value(concurrency, "group"), "linux-build-${{ github.ref }}-${{ github.event_name }}");
    assert.equal(value(concurrency, "cancel-in-progress"), "${{ github.event_name != 'workflow_dispatch' }}");

    const buildStep = findStep(
      jobSteps(job(text, "linux-amd64") ?? ""),
      (step) => /^uses: devcontainers\/ci@/m.test(step),
    );
    assert.ok(buildStep, "Missing devcontainer build step");
    for (const secret of [
      "THREESTRANDS_GOOGLE_CALENDAR_CLIENT_ID",
      "THREESTRANDS_GOOGLE_CALENDAR_CLIENT_SECRET",
      "TAURI_SIGNING_PRIVATE_KEY",
      "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
    ]) {
      assert.match(
        buildStep,
        new RegExp(`inputs\\.release == true && secrets\\.${secret}`),
        `${secret} must stay behind inputs.release == true`,
      );
    }
    assert.match(buildStep, /THREESTRANDS_RELEASE_BUILD:.*inputs\.release == true/);
    for (const line of buildStep.split("\n").filter((line) => line.includes("secrets."))) {
      assert.match(line, /inputs\.release == true/, `unguarded secret use: ${line.trim()}`);
    }
  });

  it("android-build.yml never cancels in-progress manual Play bundle builds", async () => {
    const text = await readWorkflow("android-build.yml");
    const concurrency = topLevelBlock(text, "concurrency").join("\n");
    assert.notEqual(value(concurrency, "cancel-in-progress"), "true", "push runs must not cancel manual Play bundle builds");

    const androidSteps = jobSteps(job(text, "build") ?? "");
    const signed = findStep(androidSteps, "Build signed Play bundle");
    assert.ok(signed, "Missing signed Play bundle step");
    assert.match(value(signed, "if") ?? "", /github\.event_name == 'workflow_dispatch'/);
    const debug = findStep(androidSteps, "Build test APK");
    assert.ok(debug, "Missing debug APK step");
    assert.equal(value(debug, "if"), "inputs.version_code == ''");
  });
});

describe("Cargo caching and deduplicated JavaScript tests", () => {
  it("lint.yml runs pnpm test and Cargo cache pruner tests", async () => {
    const lintSteps = jobSteps(job(await readWorkflow("lint.yml"), "check") ?? "");
    const pruneTest = findStep(lintSteps, "Test Cargo cache pruning");
    assert.ok(pruneTest, "lint.yml must test scripts/prune-cargo-cache.test.mjs");
    assert.equal(value(pruneTest, "run"), "node --test scripts/prune-cargo-cache.test.mjs");

    const jsTests = findStep(lintSteps, "Run JavaScript tests");
    assert.ok(jsTests, "lint.yml must run JavaScript tests once for PRs and master");
    assert.equal(value(jsTests, "run"), "pnpm test");
  });

  it("lint.yml runs type-checked lint right after Lint", async () => {
    const lintSteps = jobSteps(job(await readWorkflow("lint.yml"), "check") ?? "");
    const lint = findStep(lintSteps, "Lint");
    const typeChecked = findStep(lintSteps, "Lint (type-checked)");
    assert.ok(lint && typeChecked, "lint.yml must run type-checked lint");
    assert.equal(value(typeChecked, "run"), "pnpm lint:types");
    assert.equal(lintSteps.indexOf(typeChecked), lintSteps.indexOf(lint) + 1);
  });

  it("windows-build.yml omits pnpm test and saves pruned Cargo cache after uploading", async () => {
    const steps = jobSteps(job(await readWorkflow("windows-build.yml"), "windows-x86_64") ?? "");
    assert.equal(findStep(steps, "Run JavaScript tests"), undefined);
    assert.equal(steps.some((step) => /^\s*run:\s*pnpm test\s*$/m.test(step)), false);

    const restore = findStep(steps, "Restore Cargo cache");
    const upload = findStep(steps, "Upload Windows installer");
    const prune = findStep(steps, "Prune Cargo cache");
    const save = findStep(steps, "Save Cargo cache");
    assert.equal(value(restore ?? "", "uses"), "actions/cache/restore@v6");
    assert.equal(value(save ?? "", "uses"), "actions/cache/save@v6");
    assert.equal(value(save ?? "", "if"), "steps.cargo-cache.outputs.cache-hit != 'true'");
    assert.ok(prune, "Missing Prune Cargo cache step");
    assert.ok(upload && steps.indexOf(upload) < steps.indexOf(prune));
    assert.ok(steps.indexOf(prune) < steps.indexOf(save));
  });

  it("linux-build.yml skips pnpm test in the container and forwards Cargo cache settings", async () => {
    const steps = jobSteps(job(await readWorkflow("linux-build.yml"), "linux-amd64") ?? "");
    const restore = findStep(steps, "Restore Cargo cache");
    const build = findStep(steps, (step) => /^uses: devcontainers\/ci@/m.test(step));
    const upload = findStep(steps, "Upload Linux packages");
    const save = findStep(steps, "Save Cargo cache");
    assert.equal(value(restore ?? "", "uses"), "actions/cache/restore@v6");
    assert.match(build ?? "", /^\s+THREESTRANDS_SKIP_JS_TESTS: "1"$/m);
    assert.match(build ?? "", /^\s+THREESTRANDS_SKIP_JS_TESTS$/m);
    assert.match(build ?? "", /^\s+THREESTRANDS_CI_CARGO_CACHE: "\.ci-cargo-cache"$/m);
    assert.match(build ?? "", /^\s+THREESTRANDS_CI_CARGO_CACHE$/m);
    assert.match(build ?? "", /^\s+THREESTRANDS_CI_CARGO_CACHE_HIT: \$\{\{ steps\.cargo-cache\.outputs\.cache-hit \}\}$/m);
    assert.match(build ?? "", /^\s+THREESTRANDS_CI_CARGO_CACHE_HIT$/m);
    assert.equal(value(save ?? "", "uses"), "actions/cache/save@v6");
    assert.ok(upload && steps.indexOf(upload) < steps.indexOf(save));
  });

  it("android-build.yml caches Cargo artifacts by build profile and NDK version after upload", async () => {
    const steps = jobSteps(job(await readWorkflow("android-build.yml"), "build") ?? "");
    const restore = findStep(steps, "Restore Cargo cache");
    const upload = findStep(steps, (step) => /^uses: actions\/upload-artifact@/m.test(step));
    const prune = findStep(steps, "Prune Cargo cache");
    const save = findStep(steps, "Save Cargo cache");
    assert.equal(value(restore ?? "", "uses"), "actions/cache/restore@v6");
    const key = value(restore ?? "", "key") ?? "";
    assert.match(key, /inputs\.version_code != '' && 'release' \|\| 'debug'/);
    assert.match(key, /env\.ANDROID_NDK_VERSION/);
    assert.equal(value(save ?? "", "uses"), "actions/cache/save@v6");
    assert.equal(value(save ?? "", "if"), "steps.cargo-cache.outputs.cache-hit != 'true'");
    assert.ok(prune, "Missing Prune Cargo cache step");
    assert.ok(upload && steps.indexOf(upload) < steps.indexOf(prune));
    assert.ok(steps.indexOf(prune) < steps.indexOf(save));
  });
});
