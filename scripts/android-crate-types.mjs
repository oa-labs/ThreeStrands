// Tauri's Android build reads the app library's crate types from
// src-tauri/Cargo.toml and needs a cdylib, the .so that Gradle packages.
// Desktop builds and tests link only the rlib, and each extra crate type makes
// every `cargo test` link the whole app again as another library. So the
// manifest lists only the rlib, and `pnpm tauri android ...` adds the cdylib
// while the command runs. Gradle calls back through `pnpm tauri android
// android-studio-script`, so Android Studio builds get it too.
import { readFileSync, statSync, utimesSync, writeFileSync } from "node:fs";

export const DESKTOP_CRATE_TYPES = 'crate-type = ["rlib"]';
export const ANDROID_CRATE_TYPES = 'crate-type = ["cdylib", "rlib"]';

const INTERRUPTS = ["SIGINT", "SIGTERM", "SIGHUP"];

/** Whether Tauri CLI arguments run an Android command (`android build`, ...). */
export function isAndroidCommand(args) {
  return args.find((arg) => !arg.startsWith("-")) === "android";
}

/**
 * The manifest with the cdylib added, or null when it already has one (an
 * Android command further up, such as the `android build` that started
 * Gradle, added it and restores it).
 */
export function withAndroidCrateTypes(manifest) {
  if (manifest.includes(ANDROID_CRATE_TYPES)) return null;
  const count = manifest.split(DESKTOP_CRATE_TYPES).length - 1;
  if (count !== 1) {
    throw new Error(
      `src-tauri/Cargo.toml should have exactly one \`${DESKTOP_CRATE_TYPES}\` line for Android builds to extend; found ${count}`,
    );
  }
  return manifest.replace(DESKTOP_CRATE_TYPES, ANDROID_CRATE_TYPES);
}

/**
 * Runs `run` with the cdylib added to the manifest at `manifestPath`, then
 * restores the file's content and modification time, so Git and Cargo see it
 * unchanged. Interrupts are held off until the file is restored: `run` spawns
 * synchronously, and the terminal's Ctrl-C still stops the child, whose exit
 * ends `run`.
 */
export function runWithAndroidCrateTypes(manifestPath, run) {
  const original = readFileSync(manifestPath, "utf8");
  const patched = withAndroidCrateTypes(original);
  if (patched === null) return run();

  const { atime, mtime } = statSync(manifestPath);
  const hold = () => {};
  for (const signal of INTERRUPTS) process.on(signal, hold);
  try {
    writeFileSync(manifestPath, patched);
    return run();
  } finally {
    writeFileSync(manifestPath, original);
    utimesSync(manifestPath, atime, mtime);
    for (const signal of INTERRUPTS) process.off(signal, hold);
  }
}
