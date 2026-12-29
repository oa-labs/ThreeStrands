import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtemp, mkdir, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { discoverLocalTargets, pruneCargoTarget } from "./prune-cargo-cache.mjs";

const repoRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));

async function exists(filePath) {
  try {
    await stat(filePath);
    return true;
  } catch (error) {
    if (error.code === "ENOENT") return false;
    throw error;
  }
}

async function writeFixtureFile(filePath, content = "x") {
  await mkdir(resolve(filePath, ".."), { recursive: true });
  await writeFile(filePath, content);
}

describe("discoverLocalTargets", () => {
  it("finds src-tauri, integration test, and workspace crate targets in both hyphen and underscore forms", async () => {
    const targets = await discoverLocalTargets(repoRoot);
    for (const expected of [
      "threestrands",
      "threestrands_lib",
      "threestrands-lib",
      "ai-eval",
      "ai_eval",
      "pdf_worker",
      "pdf-worker",
      "transcription_worker",
      "transcription-worker",
      "threestrands_mail_mime",
      "threestrands-mail-mime",
      "threestrands_dns",
      "threestrands-dns",
      "threestrands_dkim",
      "threestrands-dkim",
      "threestrands_smime",
      "threestrands-smime",
      "threestrands_core",
      "threestrands-core",
      "threestrands_mcp",
      "threestrands-mcp",
      "threestrands_cli",
      "threestrands-cli",
    ]) {
      assert.ok(targets.has(expected), `expected local target ${expected}`);
    }
  });
});

describe("pruneCargoTarget", () => {
  it("removes workspace outputs and non-cacheable directories while preserving third-party dependencies", async (t) => {
    const root = await mkdtemp(join(tmpdir(), "threestrands-prune-cache-"));
    t.after(() => rm(root, { recursive: true, force: true }));
    const target = join(root, "target");

    const removePaths = [
      "tmp/work.tmp",
      "doc/index.html",
      "package/crate.crate",
      "debug/threestrands",
      "debug/threestrands.d",
      "debug/ai-eval",
      "debug/LICENSE",
      "debug/threestrands.dSYM/Contents/Info.plist",
      "debug/incremental/session/s.bin",
      "debug/bundle/dmg/app.dmg",
      "debug/examples/demo",
      "debug/tmp/scratch",
      "debug/deps/libthreestrands_lib-0123456789abcdef.rlib",
      "debug/deps/libthreestrands_lib-0123456789abcdef.rmeta",
      "debug/deps/threestrands-0123456789abcdef",
      "debug/deps/threestrands_lib-abcdef0123456789.dSYM/Contents/Info.plist",
      "debug/deps/libthreestrands_mail_mime-1122334455667788.rlib",
      "debug/deps/pdf_worker-8877665544332211",
      "debug/deps/threestrands.pdb",
      "debug/build/threestrands-0123456789abcdef/out/gen.rs",
      "debug/build/threestrands-mail-mime-1122334455667788/output",
      "debug/.fingerprint/threestrands-0123456789abcdef/invoked.timestamp",
      "debug/.fingerprint/threestrands-lib-abcdef0123456789/lib-threestrands",
      "release/libthreestrands_lib.so",
      "release/bundle/appimage/app.AppImage",
      "release/deps/libthreestrands_lib-fedcba9876543210.rlib",
      "release/build/threestrands-fedcba9876543210/output",
      "x86_64-pc-windows-msvc/release/threestrands.exe",
      "x86_64-pc-windows-msvc/release/bundle/nsis/setup.exe",
      "x86_64-pc-windows-msvc/release/deps/threestrands-0011223344556677.exe",
      "x86_64-pc-windows-msvc/release/deps/threestrands.d",
      "x86_64-pc-windows-msvc/release/build/threestrands-0011223344556677/out/rc.lib",
      "x86_64-pc-windows-msvc/release/.fingerprint/threestrands-0011223344556677/dep-bin",
    ];

    const keepPaths = [
      "CACHEDIR.TAG",
      "debug/deps/libserde-0123456789abcdef.rlib",
      "debug/deps/libserde-0123456789abcdef.rmeta",
      "debug/deps/serde-0123456789abcdef.d",
      "debug/deps/libsqlite3_sys-abcdef0123456789.rlib",
      "debug/deps/build_script_build-1234567890abcdef",
      "debug/build/libsqlite3-sys-abcdef0123456789/out/libsqlite3.a",
      "debug/.fingerprint/serde-0123456789abcdef/lib-serde",
      "release/deps/libtokio-fedcba9876543210.rlib",
      "release/build/libsqlite3-sys-fedcba9876543210/out/libsqlite3.a",
      "x86_64-pc-windows-msvc/release/deps/foo.dll",
      "x86_64-pc-windows-msvc/release/deps/bar.lib",
      "x86_64-pc-windows-msvc/release/deps/libserde-0011223344556677.rlib",
      "x86_64-pc-windows-msvc/release/build/libsqlite3-sys-0011223344556677/out/sqlite3.lib",
      "x86_64-pc-windows-msvc/release/.fingerprint/serde-0011223344556677/lib-serde",
    ];

    for (const rel of [...removePaths, ...keepPaths]) {
      await writeFixtureFile(join(target, rel), `content:${rel}`);
    }

    const targets = await discoverLocalTargets(repoRoot);
    const result = await pruneCargoTarget(target, targets);
    assert.ok(result.removedEntries > 0);
    assert.ok(result.removedBytes > 0);

    for (const rel of removePaths) {
      assert.equal(await exists(join(target, rel)), false, `expected removed: ${rel}`);
    }
    for (const rel of keepPaths) {
      assert.equal(await exists(join(target, rel)), true, `expected preserved: ${rel}`);
    }
  });

  it("handles non-existent target directories cleanly via API and CLI", async (t) => {
    const root = await mkdtemp(join(tmpdir(), "threestrands-prune-missing-"));
    t.after(() => rm(root, { recursive: true, force: true }));
    const missing = join(root, "does-not-exist");

    const targets = await discoverLocalTargets(repoRoot);
    assert.deepEqual(await pruneCargoTarget(missing, targets), {
      removedEntries: 0,
      removedBytes: 0,
    });

    const cli = spawnSync(
      process.execPath,
      [join(repoRoot, "scripts/prune-cargo-cache.mjs"), "--root", repoRoot, missing],
      { encoding: "utf8" },
    );
    assert.equal(cli.status, 0, cli.stderr);
    assert.match(cli.stdout, /removed 0 entries/);
  });
});
