import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const failures = vi.hoisted(() => [] as { task: string; reason: unknown }[]);
const listenMock = vi.hoisted(() => vi.fn());

vi.mock("./errors", () => ({
  logBackgroundFailure: (task: string) => (reason: unknown) => { failures.push({ task, reason }); },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

import { listenNativeEvent } from "./nativeEvents";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const flush = async () => {
  await new Promise((resolve) => setTimeout(resolve, 0));
  await Promise.resolve();
};

describe("listenNativeEvent", () => {
  beforeEach(() => {
    failures.length = 0;
    listenMock.mockReset();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("reports a listener rejection before unmount without an unhandled rejection", async () => {
    const onUnhandled = vi.fn();
    process.on("unhandledRejection", onUnhandled);
    try {
      const reason = new Error("listen failed");
      listenMock.mockRejectedValue(reason);
      const handler = vi.fn();
      const cleanup = listenNativeEvent("some-event", handler);
      await flush();

      expect(handler).not.toHaveBeenCalled();
      expect(onUnhandled).not.toHaveBeenCalled();
      expect(failures).toEqual([{ task: "some-event listener", reason }]);

      expect(() => cleanup()).not.toThrow();
      expect(() => cleanup()).not.toThrow();
      await flush();
      expect(onUnhandled).not.toHaveBeenCalled();
      expect(failures).toHaveLength(1);
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });

  it("catches a synchronous listen throw and returns a safe cleanup", async () => {
    const reason = new Error("no internals");
    listenMock.mockImplementation(() => { throw reason; });
    let cleanup: () => void = () => {};
    expect(() => { cleanup = listenNativeEvent("some-event", vi.fn()); }).not.toThrow();
    await flush();

    expect(failures).toEqual([{ task: "some-event listener", reason }]);
    expect(() => cleanup()).not.toThrow();
    expect(() => cleanup()).not.toThrow();
    await flush();
    expect(failures).toHaveLength(1);
  });

  it("unlistens immediately when cleanup runs before listen resolves, and never drains onReady", async () => {
    const subscription = deferred<() => void>();
    listenMock.mockReturnValue(subscription.promise);
    const unlisten = vi.fn();
    const onReady = vi.fn();

    const cleanup = listenNativeEvent("some-event", vi.fn(), { onReady });
    cleanup();
    subscription.resolve(unlisten);
    await flush();

    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(onReady).not.toHaveBeenCalled();
    expect(() => cleanup()).not.toThrow();
    await flush();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("passes payloads to the handler and calls unlisten exactly once", async () => {
    const unlisten = vi.fn();
    let handler: ((event: { payload: number }) => void) | undefined;
    listenMock.mockImplementation(async (_event: string, callback: (event: { payload: number }) => void) => {
      handler = callback;
      return unlisten;
    });
    const received: number[] = [];
    const onReady = vi.fn();

    const cleanup = listenNativeEvent<number>("some-event", ({ payload }) => { received.push(payload); }, { onReady });
    await flush();
    expect(onReady).toHaveBeenCalledTimes(1);
    handler?.({ payload: 41 });
    handler?.({ payload: 42 });
    expect(received).toEqual([41, 42]);

    cleanup();
    cleanup();
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(failures).toEqual([]);
  });

  it("catches an onReady rejection under the ready task label without an unhandled rejection", async () => {
    const onUnhandled = vi.fn();
    process.on("unhandledRejection", onUnhandled);
    try {
      listenMock.mockResolvedValue(vi.fn());
      const reason = new Error("drain failed");
      const cleanup = listenNativeEvent("some-event", vi.fn(), {
        task: "some-event listener",
        readyTask: "some-event drain",
        onReady: () => Promise.reject(reason),
      });
      await flush();

      expect(onUnhandled).not.toHaveBeenCalled();
      expect(failures).toEqual([{ task: "some-event drain", reason }]);
      cleanup();
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });

  it("catches a synchronous onReady throw under the ready task label", async () => {
    listenMock.mockResolvedValue(vi.fn());
    const reason = new Error("drain threw");
    listenNativeEvent("some-event", vi.fn(), {
      readyTask: "some-event drain",
      onReady: () => { throw reason; },
    });
    await flush();
    expect(failures).toEqual([{ task: "some-event drain", reason }]);
  });

  it("reports a rejecting unlisten instead of throwing from cleanup", async () => {
    const reason = new Error("unlisten failed");
    const unlisten = vi.fn(() => Promise.reject(reason));
    listenMock.mockResolvedValue(unlisten);

    const cleanup = listenNativeEvent("some-event", vi.fn());
    await flush();
    expect(() => cleanup()).not.toThrow();
    await flush();
    expect(failures).toEqual([{ task: "some-event listener", reason }]);
  });

  it("reports a throwing unlisten instead of propagating it from cleanup", async () => {
    const reason = new Error("unlisten threw");
    const unlisten = vi.fn(() => { throw reason; });
    listenMock.mockResolvedValue(unlisten);

    const cleanup = listenNativeEvent("some-event", vi.fn());
    await flush();
    expect(() => cleanup()).not.toThrow();
    expect(failures).toEqual([{ task: "some-event listener", reason }]);
  });

  it("routes registration failure to onError when one is supplied", async () => {
    const reason = new Error("listen failed");
    listenMock.mockRejectedValue(reason);
    const onError = vi.fn();

    const cleanup = listenNativeEvent("some-event", vi.fn(), { onError });
    await flush();

    expect(onError).toHaveBeenCalledWith(reason);
    expect(failures).toEqual([]);
    expect(() => cleanup()).not.toThrow();
  });

  it("handles a listen mock that resolves to a non-function", async () => {
    listenMock.mockResolvedValue(undefined);
    const onReady = vi.fn();
    const cleanup = listenNativeEvent("some-event", vi.fn(), { onReady });
    await flush();
    expect(onReady).toHaveBeenCalledTimes(1);
    expect(() => cleanup()).not.toThrow();
    expect(failures).toEqual([]);
  });
});
