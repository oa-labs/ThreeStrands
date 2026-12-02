import { spawnSync } from "node:child_process";
import { delimiter, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isAndroidCommand, runWithAndroidCrateTypes } from "./android-crate-types.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const env = { ...process.env };

// Tauri 2.11.4 inherits a close-on-exec stdin descriptor when its Node CLI
// launches actool, which makes Icon Composer compilation fail. Keep this
// macOS-only shim until https://github.com/tauri-apps/tauri/pull/15991 ships.
if (process.platform === "darwin") {
  env.PATH = `${resolve(root, "scripts/tauri-bin")}${delimiter}${env.PATH ?? ""}`;
}

const args = process.argv.slice(2);
const runTauri = () =>
  spawnSync(process.execPath, [resolve(root, "node_modules/@tauri-apps/cli/tauri.js"), ...args], {
    env,
    stdio: "inherit",
  });

// Android builds need the app library as a cdylib, which desktop builds skip.
const result = isAndroidCommand(args)
  ? runWithAndroidCrateTypes(resolve(root, "src-tauri/Cargo.toml"), runTauri)
  : runTauri();

if (result.error) throw result.error;
process.exit(result.status ?? 1);
