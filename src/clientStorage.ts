export type ClientStorageBootstrap = {
  entries: Record<string, string>;
  migrated: boolean;
  allowLegacyMigration: boolean;
};

type ClientStorageUpdate = {
  key: string;
  value: string | null;
};

declare global {
  interface Window {
    __THREESTRANDS_STORAGE__?: ClientStorageBootstrap;
  }
}

const MAX_BATCH_UPDATES = 256;
const DEMO_STORAGE_KEYS = new Set([
  "threestrands.demo.fileStars",
  "threestrands.demoCorrespondence",
  "threestrands.demoSignatures",
]);

type NativeRuntime = {
  entries: Map<string, string>;
  migrated: boolean;
  allowLegacyMigration: boolean;
  pending: Map<string, string | null>;
  flushTimer: number | null;
  writeChain: Promise<void>;
};

let initialized = false;
let nativeRuntime: NativeRuntime | null = null;
const listenersByKey = new Map<string, Set<() => void>>();

function ensureInitialized(): NativeRuntime | null {
  if (initialized) return nativeRuntime;
  initialized = true;
  if (typeof window === "undefined") return null;
  const bootstrap = window.__THREESTRANDS_STORAGE__;
  if (!bootstrap) return null;
  nativeRuntime = {
    entries: new Map(Object.entries(bootstrap.entries)),
    migrated: bootstrap.migrated,
    allowLegacyMigration: bootstrap.allowLegacyMigration,
    pending: new Map(),
    flushTimer: null,
    writeChain: Promise.resolve(),
  };
  return nativeRuntime;
}

function notifyListeners(key: string): void {
  const listeners = listenersByKey.get(key);
  if (!listeners) return;
  for (const listener of [...listeners]) {
    listener();
  }
}

function isLegacyMigratedKey(key: string): boolean {
  return (
    key.startsWith("threestrands.") &&
    !key.startsWith("threestrands.demo.") &&
    !DEMO_STORAGE_KEYS.has(key)
  );
}

function enqueueNativeWrite(runtime: NativeRuntime, task: () => Promise<void>): Promise<void> {
  const next = runtime.writeChain.then(task).catch(() => {
    // Keep subsequent preference writes runnable even if one batch fails.
  });
  runtime.writeChain = next;
  return next;
}

function drainPending(runtime: NativeRuntime): void {
  if (runtime.flushTimer !== null) {
    window.clearTimeout(runtime.flushTimer);
    runtime.flushTimer = null;
  }
  if (runtime.pending.size === 0) return;
  const updates: ClientStorageUpdate[] = [];
  for (const [key, value] of runtime.pending) {
    updates.push({ key, value });
  }
  runtime.pending.clear();
  enqueueNativeWrite(runtime, async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    for (let offset = 0; offset < updates.length; offset += MAX_BATCH_UPDATES) {
      const batch = updates.slice(offset, offset + MAX_BATCH_UPDATES);
      await invoke<void>("client_storage_update", { updates: batch });
    }
  });
}

function scheduleFlush(runtime: NativeRuntime): void {
  if (runtime.flushTimer !== null) return;
  runtime.flushTimer = window.setTimeout(() => {
    runtime.flushTimer = null;
    drainPending(runtime);
  }, 0);
}

/** Reads a preference or local UI value synchronously. */
export function getStorageItem(key: string): string | null {
  const runtime = ensureInitialized();
  if (runtime) {
    return runtime.entries.get(key) ?? null;
  }
  return localStorage.getItem(key);
}

/** Writes a preference or local UI value synchronously in memory and persists asynchronously. */
export function setStorageItem(key: string, value: string): void {
  const runtime = ensureInitialized();
  if (runtime) {
    runtime.entries.set(key, value);
    runtime.pending.set(key, value);
    scheduleFlush(runtime);
    notifyListeners(key);
    return;
  }
  localStorage.setItem(key, value);
  notifyListeners(key);
}

/** Removes a preference or local UI value synchronously in memory and persists asynchronously. */
export function removeStorageItem(key: string): void {
  const runtime = ensureInitialized();
  if (runtime) {
    runtime.entries.delete(key);
    runtime.pending.set(key, null);
    scheduleFlush(runtime);
    notifyListeners(key);
    return;
  }
  localStorage.removeItem(key);
  notifyListeners(key);
}

/** Subscribes to changes for `key` (in-process, plus `storage` events in browser mode). */
export function subscribeStorageKey(key: string, listener: () => void): () => void {
  let listeners = listenersByKey.get(key);
  if (!listeners) {
    listeners = new Set();
    listenersByKey.set(key, listeners);
  }
  listeners.add(listener);

  const runtime = ensureInitialized();
  if (runtime || typeof window === "undefined") {
    return () => {
      const current = listenersByKey.get(key);
      if (!current) return;
      current.delete(listener);
      if (current.size === 0) listenersByKey.delete(key);
    };
  }

  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === key) listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener("storage", onStorage);
    const current = listenersByKey.get(key);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) listenersByKey.delete(key);
  };
}

/**
 * One-time migration from legacy WebView `localStorage` into SQLite for the
 * default profile. Leaves `localStorage` untouched so downgrades stay safe.
 */
export function migrateLegacyLocalStorageIfNeeded(): void {
  const runtime = ensureInitialized();
  if (!runtime || !runtime.allowLegacyMigration || runtime.migrated) {
    return;
  }
  runtime.migrated = true;

  const entries: Record<string, string> = {};
  try {
    for (let index = 0; index < window.localStorage.length; index++) {
      const key = window.localStorage.key(index);
      if (!key || !isLegacyMigratedKey(key)) continue;
      const value = window.localStorage.getItem(key);
      if (value === null) continue;
      entries[key] = value;
      if (!runtime.entries.has(key)) {
        runtime.entries.set(key, value);
      }
    }
  } catch {
    return;
  }

  enqueueNativeWrite(runtime, async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke<boolean>("client_storage_migrate_legacy", { entries });
  });
}

/** Flushes any queued storage writes to SQLite and waits for pending IPC calls. */
export async function flushClientStorage(): Promise<void> {
  const runtime = ensureInitialized();
  if (!runtime) return;
  drainPending(runtime);
  await runtime.writeChain;
}

/** Test-only reset to exercise native bootstrap and browser fallback deterministically. */
export function __resetClientStorageForTest(bootstrap?: ClientStorageBootstrap): void {
  if (nativeRuntime?.flushTimer !== null && nativeRuntime?.flushTimer !== undefined) {
    window.clearTimeout(nativeRuntime.flushTimer);
  }
  nativeRuntime = null;
  initialized = false;
  listenersByKey.clear();
  if (typeof window !== "undefined") {
    if (bootstrap) {
      window.__THREESTRANDS_STORAGE__ = bootstrap;
    } else {
      delete window.__THREESTRANDS_STORAGE__;
    }
  }
}
