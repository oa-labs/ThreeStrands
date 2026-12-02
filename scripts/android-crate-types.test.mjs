import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import {
  ANDROID_CRATE_TYPES,
  DESKTOP_CRATE_TYPES,
  isAndroidCommand,
  runWithAndroidCrateTypes,
  withAndroidCrateTypes,
} from "./android-crate-types.mjs";

const MANIFEST = `[lib]\nname = "threestrands_lib"\n${DESKTOP_CRATE_TYPES}\n\n[dependencies]\n`;
const MODULE = fileURLToPath(new URL("./android-crate-types.mjs", import.meta.url));

describe("Android crate types", () => {
  it("leaves the app manifest building only the rlib, in the form Android builds extend", () => {
    const manifest = readFileSync(new URL("../src-tauri/Cargo.toml", import.meta.url), "utf8");
    assert.equal(withAndroidCrateTypes(manifest).match(/^crate-type = .*$/gm).join(), ANDROID_CRATE_TYPES);
  });

  it("recognizes Android commands, including after global flags", () => {
    assert.equal(isAndroidCommand(["android", "build", "--apk"]), true);
    assert.equal(isAndroidCommand(["android", "android-studio-script", "--target", "aarch64"]), true);
    assert.equal(isAndroidCommand(["-v", "android", "dev"]), true);
    assert.equal(isAndroidCommand(["build", "--debug"]), false);
    assert.equal(isAndroidCommand(["dev"]), false);
    assert.equal(isAndroidCommand([]), false);
  });

  it("adds the cdylib, and leaves a manifest that already has one alone", () => {
    const patched = withAndroidCrateTypes(MANIFEST);
    assert.equal(patched, MANIFEST.replace(DESKTOP_CRATE_TYPES, ANDROID_CRATE_TYPES));
    assert.equal(withAndroidCrateTypes(patched), null);
  });

  it("refuses a manifest without exactly one rlib-only line", () => {
    assert.throws(() => withAndroidCrateTypes('crate-type = ["staticlib", "rlib"]\n'), /found 0/);
    assert.throws(() => withAndroidCrateTypes(`${MANIFEST}${DESKTOP_CRATE_TYPES}\n`), /found 2/);
  });

  describe("while a command runs", () => {
    let dir;
    let manifestPath;
    const mtime = new Date("2026-01-02T03:04:05Z");

    beforeEach(() => {
      dir = mkdtempSync(join(tmpdir(), "android-crate-types-"));
      manifestPath = join(dir, "Cargo.toml");
      writeFileSync(manifestPath, MANIFEST);
      utimesSync(manifestPath, mtime, mtime);
    });
    afterEach(() => rmSync(dir, { recursive: true, force: true }));

    const assertRestored = () => {
      assert.equal(readFileSync(manifestPath, "utf8"), MANIFEST);
      assert.equal(statSync(manifestPath).mtime.getTime(), mtime.getTime());
    };

    it("adds the cdylib for the command, then restores the file and its modification time", () => {
      const seen = runWithAndroidCrateTypes(manifestPath, () => readFileSync(manifestPath, "utf8"));
      assert.match(seen, /crate-type = \["cdylib", "rlib"\]/);
      assertRestored();
    });

    it("restores the file when the command throws", () => {
      assert.throws(
        () =>
          runWithAndroidCrateTypes(manifestPath, () => {
            throw new Error("build failed");
          }),
        /build failed/,
      );
      assertRestored();
    });

    it("leaves restoring to the outer command when Gradle calls back in", () => {
      runWithAndroidCrateTypes(manifestPath, () => {
        const inner = runWithAndroidCrateTypes(manifestPath, () => readFileSync(manifestPath, "utf8"));
        assert.match(inner, /"cdylib"/);
        assert.match(readFileSync(manifestPath, "utf8"), /"cdylib"/);
      });
      assertRestored();
    });

    it("restores the file when the user interrupts the command", () => {
      // The child signals its parent, as Ctrl-C would, then keeps running
      // briefly; without the held interrupt the parent would die patched.
      const script = `
        import { spawnSync } from "node:child_process";
        import { runWithAndroidCrateTypes } from ${JSON.stringify(MODULE)};
        runWithAndroidCrateTypes(${JSON.stringify(manifestPath)}, () =>
          spawnSync("/bin/sh", ["-c", "kill -INT $PPID; sleep 0.2"]));
        console.log("finished");
      `;
      const result = spawnSync(process.execPath, ["--input-type=module", "-e", script], { encoding: "utf8" });
      assert.equal(result.stdout.trim(), "finished");
      assertRestored();
    });
  });
});
