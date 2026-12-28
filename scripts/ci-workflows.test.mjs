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

const PULL_REQUEST_WORKFLOWS = [
  "lint.yml",
  "windows-build.yml",
  "linux-build.yml",
  "android-build.yml",
  "rust-format.yml",
  "supply-chain.yml",
  "site.yml",
];

describe("push-to-master CI triggers", () => {
  for (const file of PULL_REQUEST_WORKFLOWS) {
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

  for (const file of ["lint.yml", "linux-build.yml"]) {
    it(`${file} push trigger is unfiltered`, async () => {
      const push = triggerBlock(onBlock(await readWorkflow(file)), "push");
      assert.ok(push, `${file} must have a push trigger`);
      assert.equal(hasKey(push, "paths"), false, `${file} push must not filter by paths`);
      assert.equal(hasKey(push, "paths-ignore"), false, `${file} push must not ignore paths`);
    });
  }

  it("android-build.yml uses the same paths on push as on pull requests", async () => {
    const on = onBlock(await readWorkflow("android-build.yml"));
    assert.deepEqual(
      listValue(triggerBlock(on, "push") ?? [], "paths"),
      listValue(triggerBlock(on, "pull_request") ?? [], "paths"),
    );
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
  it("linux-build.yml keeps secrets behind the release input and cancels only superseded push runs", async () => {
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
