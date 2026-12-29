// Prunes workspace-owned build outputs and non-cacheable directories from
// Cargo target directories before saving them to GitHub Actions cache.
//
//   node scripts/prune-cargo-cache.mjs [--root <repo-root>] <targetDir> [targetDir ...]
import { lstat, readdir, readFile, rm } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const TOP_LEVEL_REMOVE = new Set(["tmp", "doc", "package"]);
const PROFILE_NAMES = new Set(["debug", "release"]);
const PROFILE_REMOVE_DIRS = new Set(["incremental", "bundle", "examples", "tmp"]);
const HASH_SUFFIX_RE = /^(.*)-[0-9a-f]{16}(?:\..*)?$/;
const DIR_HASH_SUFFIX_RE = /-[0-9a-f]{16}$/;
const SECTION_RE = /^\s*\[\[?([^\]]+)\]\]?\s*(?:#.*)?$/;
const NAME_FIELD_RE = /^\s*name\s*=\s*"([^"]+)"/;
const TARGET_SECTIONS = new Set(["package", "lib", "bin"]);

function addNameVariants(set, raw) {
  const lower = raw.toLowerCase();
  set.add(lower);
  set.add(lower.replaceAll("-", "_"));
  set.add(lower.replaceAll("_", "-"));
}

function parseManifestTargetNames(toml) {
  const names = [];
  let section = "";
  for (const line of toml.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const sectionMatch = trimmed.match(SECTION_RE);
    if (sectionMatch) {
      section = sectionMatch[1].trim();
      continue;
    }
    if (!TARGET_SECTIONS.has(section)) continue;
    const nameMatch = trimmed.match(NAME_FIELD_RE);
    if (nameMatch) names.push(nameMatch[1]);
  }
  return names;
}

async function readIfExists(filePath) {
  try {
    return await readFile(filePath, "utf8");
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
}

async function listDirIfExists(dirPath) {
  try {
    return await readdir(dirPath, { withFileTypes: true });
  } catch (error) {
    if (error.code === "ENOENT") return [];
    throw error;
  }
}

async function collectPackageDirTargets(packageDir, targets) {
  const manifest = await readIfExists(join(packageDir, "Cargo.toml"));
  if (!manifest) return;
  for (const name of parseManifestTargetNames(manifest)) {
    addNameVariants(targets, name);
  }
  for (const entry of await listDirIfExists(join(packageDir, "tests"))) {
    if (entry.isFile() && entry.name.endsWith(".rs")) {
      addNameVariants(targets, entry.name.slice(0, -3));
    }
  }
}

/**
 * Discovers lowercase hyphenated and underscored target names owned by this
 * repository's `src-tauri` and `crates/*` packages.
 */
export async function discoverLocalTargets(repoRoot) {
  const targets = new Set();
  await collectPackageDirTargets(join(repoRoot, "src-tauri"), targets);
  for (const cratesDir of [join(repoRoot, "crates"), join(repoRoot, "src-tauri", "crates")]) {
    for (const entry of await listDirIfExists(cratesDir)) {
      if (entry.isDirectory()) {
        await collectPackageDirTargets(join(cratesDir, entry.name), targets);
      }
    }
  }
  return targets;
}

async function pathSize(fullPath) {
  let info;
  try {
    info = await lstat(fullPath);
  } catch (error) {
    if (error.code === "ENOENT") return 0;
    throw error;
  }
  if (!info.isDirectory()) return info.size;
  let total = 0;
  for (const entry of await listDirIfExists(fullPath)) {
    total += await pathSize(join(fullPath, entry.name));
  }
  return total;
}

async function isDirectory(dirPath) {
  try {
    return (await lstat(dirPath)).isDirectory();
  } catch (error) {
    if (error.code === "ENOENT") return false;
    throw error;
  }
}

function depsCandidateName(fileName) {
  let name = fileName.toLowerCase();
  if (name.startsWith("lib")) name = name.slice(3);
  const hashMatch = name.match(HASH_SUFFIX_RE);
  if (hashMatch) return hashMatch[1];
  const dot = name.indexOf(".");
  return dot >= 0 ? name.slice(0, dot) : name;
}

/**
 * Removes workspace-owned artifacts and non-cacheable directories from a Cargo
 * target directory while keeping third-party dependencies and build scripts.
 */
export async function pruneCargoTarget(targetDir, localTargets) {
  let removedEntries = 0;
  let removedBytes = 0;

  async function removeEntry(fullPath) {
    const bytes = await pathSize(fullPath);
    await rm(fullPath, { recursive: true, force: true });
    removedEntries += 1;
    removedBytes += bytes;
  }

  if (!(await isDirectory(targetDir))) {
    return { removedEntries, removedBytes };
  }

  const profileDirs = [];
  for (const entry of await listDirIfExists(targetDir)) {
    if (!entry.isDirectory()) continue;
    const entryPath = join(targetDir, entry.name);
    if (TOP_LEVEL_REMOVE.has(entry.name)) {
      await removeEntry(entryPath);
    } else if (PROFILE_NAMES.has(entry.name)) {
      profileDirs.push(entryPath);
    } else {
      for (const profile of PROFILE_NAMES) {
        const crossProfile = join(entryPath, profile);
        if (await isDirectory(crossProfile)) {
          profileDirs.push(crossProfile);
        }
      }
    }
  }

  for (const profileDir of profileDirs) {
    for (const entry of await listDirIfExists(profileDir)) {
      const entryPath = join(profileDir, entry.name);
      if (entry.isDirectory() && PROFILE_REMOVE_DIRS.has(entry.name)) {
        await removeEntry(entryPath);
      } else if (!entry.isDirectory()) {
        await removeEntry(entryPath);
      } else if (entry.isDirectory() && entry.name.endsWith(".dSYM")) {
        await removeEntry(entryPath);
      }
    }

    const depsDir = join(profileDir, "deps");
    for (const entry of await listDirIfExists(depsDir)) {
      if (entry.name.endsWith(".dSYM") || localTargets.has(depsCandidateName(entry.name))) {
        await removeEntry(join(depsDir, entry.name));
      }
    }

    for (const sub of ["build", ".fingerprint"]) {
      const subDir = join(profileDir, sub);
      for (const entry of await listDirIfExists(subDir)) {
        const candidate = entry.name.toLowerCase().replace(DIR_HASH_SUFFIX_RE, "");
        if (localTargets.has(candidate)) {
          await removeEntry(join(subDir, entry.name));
        }
      }
    }
  }

  return { removedEntries, removedBytes };
}

function parseArgs(argv) {
  let repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const targetDirs = [];
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--root") {
      if (i + 1 >= argv.length) {
        throw new Error("--root requires a directory argument");
      }
      repoRoot = resolve(argv[i + 1]);
      i += 1;
    } else if (arg.startsWith("-")) {
      throw new Error(`Unknown option: ${arg}`);
    } else {
      targetDirs.push(resolve(arg));
    }
  }
  if (!targetDirs.length) {
    throw new Error("Usage: node scripts/prune-cargo-cache.mjs [--root <repo-root>] <targetDir> [targetDir ...]");
  }
  return { repoRoot, targetDirs };
}

async function main() {
  const { repoRoot, targetDirs } = parseArgs(process.argv.slice(2));
  const localTargets = await discoverLocalTargets(repoRoot);
  for (const dir of targetDirs) {
    const { removedEntries, removedBytes } = await pruneCargoTarget(dir, localTargets);
    const mb = (removedBytes / (1024 * 1024)).toFixed(1);
    console.log(`Pruned ${basename(dir)} (${dir}): removed ${removedEntries} entries (${mb} MB)`);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
