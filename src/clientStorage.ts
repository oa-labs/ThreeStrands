export type ClientStorageBootstrap = {
  entries: Record<string, string>;
  migrated: boolean;
  allowLegacyMigration: boolean;
};

type WriteSettlement = { ok: true } | { ok: false; error: unknown };

type PendingUpdate = {
  key: string;
  value: string | null;
  persisted: boolean;
  queuedCount: number;
  waiters: Array<(result: WriteSettlement) => void>;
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
  pending: Map<string, PendingUpdate>;
  pendingMigration: Record<string, string> | null;
  flushTimer: number | null;
  writeChain: Promise<void>;
  hasWriteError: boolean;
  lastWriteError: unknown;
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
    pendingMigration: null,
    flushTimer: null,
    writeChain: Promise.resolve(),
    hasWriteError: false,
    lastWriteError: null,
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

function reportWriteFailure(task: string, reason: unknown): void {
  console.warn(`${task} failed:`, reason);
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
  const detail = reason instanceof Error ? reason.message : String(reason);
  // Dynamic import avoids a static cycle: crashReporting imports clientStorage.
  void import("./crashReporting")
    .then(({ writeNativeLog }) => {
      writeNativeLog("warn", `${task} failed: ${detail}`);
    })
    .catch(() => {
      // A failed log write has nowhere left to go and must not loop.
    });
}

function settleWaiters(update: PendingUpdate, result: WriteSettlement): void {
  if (update.waiters.length === 0) return;
  const waiters = update.waiters.splice(0);
  for (const waiter of waiters) {
    waiter(result);
  }
}

function clearFlushTimer(runtime: NativeRuntime): void {
  if (runtime.flushTimer !== null) {
    window.clearTimeout(runtime.flushTimer);
    runtime.flushTimer = null;
  }
}

function enqueueNativeWrite(runtime: NativeRuntime, task: () => Promise<void>): Promise<void> {
  const next = runtime.writeChain.then(task);
  // Keep the queue usable while returning the original result to its caller.
  runtime.writeChain = next.catch(() => {});
  return next;
}

async function persistMigration(runtime: NativeRuntime): Promise<void> {
  const entries = runtime.pendingMigration;
  if (!entries) return;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke<boolean>("client_storage_migrate_legacy", { entries });
  } catch (error) {
    reportWriteFailure("Client storage legacy migration", error);
    runtime.hasWriteError = true;
    runtime.lastWriteError = error;
    throw error;
  }
  if (runtime.pendingMigration === entries) {
    runtime.pendingMigration = null;
  }
  if (runtime.pending.size === 0 && runtime.pendingMigration === null) {
    runtime.hasWriteError = false;
    runtime.lastWriteError = null;
  }
}

async function persistPending(runtime: NativeRuntime, updates: PendingUpdate[]): Promise<void> {
  const unpersisted = updates.filter((update) => !update.persisted);
  if (unpersisted.length === 0) return;

  let invoke: typeof import("@tauri-apps/api/core").invoke;
  try {
    ({ invoke } = await import("@tauri-apps/api/core"));
  } catch (error) {
    reportWriteFailure("Client storage write", error);
    runtime.hasWriteError = true;
    runtime.lastWriteError = error;
    for (const update of unpersisted) {
      settleWaiters(update, { ok: false, error });
    }
    throw error;
  }

  let hasError = false;
  let firstError: unknown;
  for (let offset = 0; offset < unpersisted.length; offset += MAX_BATCH_UPDATES) {
    const batch = unpersisted
      .slice(offset, offset + MAX_BATCH_UPDATES)
      .filter((update) => !update.persisted);
    if (batch.length === 0) continue;
    try {
      await invoke<void>("client_storage_update", {
        updates: batch.map(({ key, value }) => ({ key, value })),
      });
    } catch (error) {
      reportWriteFailure("Client storage write", error);
      runtime.hasWriteError = true;
      runtime.lastWriteError = error;
      for (const update of batch) {
        settleWaiters(update, { ok: false, error });
      }
      if (!hasError) {
        hasError = true;
        firstError = error;
      }
      // Keep independent later batches running; failed items stay in runtime.pending.
      continue;
    }
    for (const update of batch) {
      update.persisted = true;
      if (runtime.pending.get(update.key) === update) {
        runtime.pending.delete(update.key);
      }
      settleWaiters(update, { ok: true });
    }
  }

  if (hasError) {
    throw firstError;
  }
  if (runtime.pending.size === 0 && runtime.pendingMigration === null) {
    runtime.hasWriteError = false;
    runtime.lastWriteError = null;
  }
}

function drainPending(runtime: NativeRuntime): Promise<void> {
  clearFlushTimer(runtime);
  const updates = [...runtime.pending.values()];
  for (const update of updates) {
    update.queuedCount++;
  }
  return enqueueNativeWrite(runtime, async () => {
    let hasError = false;
    let firstError: unknown;
    try {
      if (runtime.pendingMigration !== null) {
        try {
          await persistMigration(runtime);
        } catch (error) {
          hasError = true;
          firstError = error;
        }
      }
      try {
        await persistPending(runtime, updates);
      } catch (error) {
        if (!hasError) {
          hasError = true;
          firstError = error;
        }
      }
    } finally {
      for (const update of updates) {
        update.queuedCount--;
      }
    }
    if (hasError) {
      throw firstError;
    }
  });
}

function scheduleFlush(runtime: NativeRuntime): void {
  if (runtime.flushTimer !== null) return;
  runtime.flushTimer = window.setTimeout(() => {
    runtime.flushTimer = null;
    void drainPending(runtime).catch(() => {
      // Failures are logged in persistPending/persistMigration and retained for retry.
    });
  }, 0);
}

function queuePendingUpdate(runtime: NativeRuntime, key: string, value: string | null): PendingUpdate {
  const next: PendingUpdate = {
    key,
    value,
    persisted: false,
    queuedCount: 0,
    waiters: [],
  };
  const previous = runtime.pending.get(key);
  if (previous && previous.queuedCount === 0) {
    if (value !== null) {
      next.waiters.push(...previous.waiters.splice(0));
    } else {
      settleWaiters(previous, {
        ok: false,
        error: new Error("Storage write was removed before persisting."),
      });
    }
  }
  runtime.pending.set(key, next);
  scheduleFlush(runtime);
  return next;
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
    queuePendingUpdate(runtime, key, value);
    notifyListeners(key);
    return;
  }
  localStorage.setItem(key, value);
  notifyListeners(key);
}

/**
 * Writes a value synchronously in memory for same-session reads and resolves
 * only once the underlying storage acknowledges the write (rejecting on failure
 * or if the key is removed before persisting).
 */
export function persistStorageItem(key: string, value: string): Promise<void> {
  const runtime = ensureInitialized();
  if (runtime) {
    runtime.entries.set(key, value);
    const update = queuePendingUpdate(runtime, key, value);
    const ack = new Promise<void>((resolve, reject) => {
      update.waiters.push((result) => {
        if (result.ok) resolve();
        else reject(result.error);
      });
    });
    notifyListeners(key);
    return ack;
  }
  try {
    localStorage.setItem(key, value);
  } catch (error) {
    return Promise.reject(error);
  }
  notifyListeners(key);
  return Promise.resolve();
}

/** Removes a preference or local UI value synchronously in memory and persists asynchronously. */
export function removeStorageItem(key: string): void {
  const runtime = ensureInitialized();
  if (runtime) {
    runtime.entries.delete(key);
    queuePendingUpdate(runtime, key, null);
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

  runtime.pendingMigration = entries;
  void enqueueNativeWrite(runtime, () => persistMigration(runtime)).catch(() => {
    // Failure is logged in persistMigration and retained for retry on flush.
  });
}

/** Flushes any queued storage writes to SQLite and rejects if any write or migration fails. */
export async function flushClientStorage(): Promise<void> {
  const runtime = ensureInitialized();
  if (!runtime) return;
  await drainPending(runtime);
}

/** Returns the most recent unrecovered SQLite write error, or null when clean. */
export function getLastClientStorageError(): unknown {
  const runtime = ensureInitialized();
  return runtime?.hasWriteError ? runtime.lastWriteError : null;
}

/** Test-only reset to exercise native bootstrap and browser fallback deterministically. */
export function __resetClientStorageForTest(bootstrap?: ClientStorageBootstrap): void {
  if (nativeRuntime) {
    clearFlushTimer(nativeRuntime);
    const resetError = new Error("Client storage reset");
    for (const update of nativeRuntime.pending.values()) {
      settleWaiters(update, { ok: false, error: resetError });
    }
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
