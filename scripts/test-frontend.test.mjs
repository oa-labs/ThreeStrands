import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { resolveWorkers } from "./test-frontend.mjs";

test("rejects a Bun archive with a mismatched checksum before extracting it", (t) => {
  const cache = mkdtempSync(join(tmpdir(), "threestrands-bun-test-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  const launcher = fileURLToPath(new URL("./test-frontend.mjs", import.meta.url));
  const stub = encodeURIComponent('globalThis.fetch = async () => new Response("invalid archive");');
  const result = spawnSync(process.execPath, ["--import", `data:text/javascript,${stub}`, launcher], {
    encoding: "utf8",
    env: { ...process.env, XDG_CACHE_HOME: cache, LOCALAPPDATA: cache },
  });

  assert.ifError(result.error);
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /Checksum mismatch for bun-/);
  assert.deepEqual(readdirSync(cache), []);
});

test("resolveWorkers defaults to half cores locally (min 1) and all cores in CI", () => {
  assert.equal(resolveWorkers({}, 6), 3);
  assert.equal(resolveWorkers({}, 5), 2);
  assert.equal(resolveWorkers({}, 1), 1);
  assert.equal(resolveWorkers({ CI: "true" }, 6), 6);
  assert.equal(resolveWorkers({ CI: "1" }, 1), 1);
});

test("resolveWorkers honors THREESTRANDS_TEST_WORKERS overrides", () => {
  assert.equal(resolveWorkers({ THREESTRANDS_TEST_WORKERS: "max" }, 6), 6);
  assert.equal(resolveWorkers({ THREESTRANDS_TEST_WORKERS: "all" }, 6), 6);
  assert.equal(resolveWorkers({ THREESTRANDS_TEST_WORKERS: " 4 " }, 6), 4);
  assert.equal(resolveWorkers({ CI: "true", THREESTRANDS_TEST_WORKERS: "2" }, 6), 2);
  assert.equal(resolveWorkers({ THREESTRANDS_TEST_WORKERS: "max" }, 0), 1);
});

test("resolveWorkers rejects invalid THREESTRANDS_TEST_WORKERS values", () => {
  for (const value of ["0", "-2", "abc", "1.5"]) {
    assert.throws(
      () => resolveWorkers({ THREESTRANDS_TEST_WORKERS: value }, 6),
      /Invalid THREESTRANDS_TEST_WORKERS value/,
    );
  }
});
