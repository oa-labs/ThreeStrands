import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { logBackgroundFailure } from "./errors";

/** Handler receiving the native event; only `payload` is relied on. */
export type NativeEventHandler<T> = (event: { payload: T }) => void;

export type ListenNativeEventOptions = {
  /** Label for listener-registration and unlisten failures. Defaults to `${event} listener`. */
  task?: string;
  /** Label for `onReady` failures; defaults to `task`. Ignored when `onError` is set. */
  readyTask?: string;
  /** Receives listener, `onReady`, and unlisten failures instead of `logBackgroundFailure`. */
  onError?: (reason: unknown) => void;
  /** Runs once the listener is live, unless cleanup already ran. A rejection is caught. */
  onReady?: () => void | Promise<unknown>;
};

/**
 * Subscribes to a native event with the rejection and cleanup handling the
 * raw `listen(...)` promise lacks on its own: a `.catch` is attached
 * synchronously at creation (so a rejection never fires
 * `unhandledrejection` while mounted), and cleanup before resolution
 * unlistens as soon as the subscription lands instead of leaking it. The
 * returned cleanup is idempotent, and unlisten failures are reported, never
 * thrown. Callers keep their own `__TAURI_INTERNALS__` guard; this helper
 * always calls `listen`.
 */
export function listenNativeEvent<T = unknown>(
  event: string,
  handler: NativeEventHandler<T>,
  options: ListenNativeEventOptions = {},
): () => void {
  const task = options.task ?? `${event} listener`;
  const onError = options.onError;
  // A failing reporter (e.g. `writeNativeLog` under a partial test mock of
  // `__TAURI_INTERNALS__`) must not turn the handled rejection back into an
  // unhandled one or break cleanup.
  const guard = (reportFn: (reason: unknown) => void): (reason: unknown) => void =>
    (reason) => { try { reportFn(reason); } catch { /* nothing left to report to */ } };
  const report: (reason: unknown) => void = guard(onError ?? logBackgroundFailure(task));
  const reportReady: (reason: unknown) => void = onError || !options.readyTask
    ? report
    : guard(logBackgroundFailure(options.readyTask));
  let active = true;
  let stop: UnlistenFn | undefined;

  const callStop = (candidate: unknown) => {
    if (typeof candidate !== "function") return;
    try {
      const result = (candidate as () => unknown)();
      if (result && typeof (result as PromiseLike<unknown>).then === "function") {
        void Promise.resolve(result as PromiseLike<unknown>).catch(report);
      }
    } catch (reason) {
      report(reason);
    }
  };

  let pending: Promise<UnlistenFn>;
  try {
    pending = Promise.resolve(listen<T>(event, handler));
  } catch (reason) {
    pending = Promise.reject(reason);
  }
  // The catch is attached synchronously, in the same tick as `listen`.
  void pending
    .then((unlisten) => {
      if (!active) {
        callStop(unlisten);
        return;
      }
      stop = unlisten;
      if (!options.onReady) return;
      try {
        const ready = options.onReady();
        if (ready && typeof (ready as PromiseLike<unknown>).then === "function") {
          void Promise.resolve(ready as PromiseLike<unknown>).catch(reportReady);
        }
      } catch (reason) {
        reportReady(reason);
      }
    })
    .catch(report);

  return () => {
    if (!active) return;
    active = false;
    if (stop) {
      const stored = stop;
      stop = undefined;
      callStop(stored);
    }
  };
}
