import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { ReaderMessageBody, ThreadDetail } from "./domain";
import { useReaderMessageBodies } from "./useReaderMessageBodies";

const headers = (id: string, ids: string[]) => ({
  thread: { id },
  messages: ids.map((messageId) => ({ id: messageId, bodyPending: true, bodyText: "", bodyHtml: "" })),
}) as ThreadDetail;
const body = (text: string): ReaderMessageBody => ({ bodyText: text, bodyHtml: "" });
function deferredBody() {
  let resolve!: (value: ReaderMessageBody) => void;
  const promise = new Promise<ReaderMessageBody>((done) => { resolve = done; });
  return { promise, resolve };
}

afterEach(() => vi.restoreAllMocks());

describe("useReaderMessageBodies", () => {
  it("reveals the first body before the rest of the expanded messages and leaves collapsed bodies unread", async () => {
    const active = deferredBody();
    const expanded = deferredBody();
    const getBody = vi.spyOn(mailClient, "getReaderMessageBody")
      .mockReturnValueOnce(active.promise)
      .mockReturnValueOnce(expanded.promise)
      .mockResolvedValueOnce(body("Expanded later"));
    const detail = headers("thread", ["collapsed", "expanded", "active"]);
    const { result, rerender } = renderHook(({ ids }) => useReaderMessageBodies(detail, ids), {
      initialProps: { ids: ["active", "expanded"] },
    });
    expect(getBody.mock.calls).toEqual([["thread", "active"]]);
    expect(result.current.detail?.messages.map(({ bodyPending }) => bodyPending)).toEqual([true, true, true]);

    await act(async () => { active.resolve(body("Active body")); });
    expect(result.current.detail?.messages[2]?.bodyText).toBe("Active body");
    expect(result.current.detail?.messages[1]?.bodyPending).toBe(true);
    expect(getBody.mock.calls).toEqual([["thread", "active"], ["thread", "expanded"]]);

    await act(async () => { expanded.resolve(body("Other body")); });
    expect(getBody).toHaveBeenCalledTimes(2);
    rerender({ ids: ["collapsed", "expanded", "active"] });
    await waitFor(() => expect(result.current.detail?.messages[0]?.bodyText).toBe("Expanded later"));
    rerender({ ids: ["active"] });
    expect(result.current.detail?.messages[0]?.bodyText).toBe("Expanded later");
    expect(getBody.mock.calls.map(([, id]) => id)).toEqual(["active", "expanded", "collapsed"]);
  });

  it("returns an error for just the failed body and retries it on request", async () => {
    const getBody = vi.spyOn(mailClient, "getReaderMessageBody")
      .mockRejectedValueOnce(new Error("Cannot read body"))
      .mockResolvedValueOnce(body("Second body"))
      .mockResolvedValueOnce(body("Recovered body"));
    const detail = headers("thread", ["first", "second"]);
    const { result } = renderHook(() => useReaderMessageBodies(detail, ["first", "second"]));
    await waitFor(() => expect(result.current.detail?.messages[1]?.bodyText).toBe("Second body"));
    expect(result.current.outcomes.get("first")).toEqual({ error: "Cannot read body" });
    act(() => result.current.retry("first"));
    await waitFor(() => expect(result.current.detail?.messages[0]?.bodyText).toBe("Recovered body"));
    expect(getBody.mock.calls.map(([, id]) => id)).toEqual(["first", "second", "first"]);
  });

  it("ignores a body that resolves after switching conversations", async () => {
    const previous = deferredBody();
    vi.spyOn(mailClient, "getReaderMessageBody")
      .mockReturnValueOnce(previous.promise)
      .mockResolvedValueOnce(body("Current body"));
    const { result, rerender } = renderHook(({ detail }) => useReaderMessageBodies(detail, ["message"]), {
      initialProps: { detail: headers("old-thread", ["message"]) },
    });
    rerender({ detail: headers("new-thread", ["message"]) });
    await waitFor(() => expect(result.current.detail?.messages[0]?.bodyText).toBe("Current body"));
    await act(async () => { previous.resolve(body("Old body")); });
    expect(result.current.detail?.messages[0]?.bodyText).toBe("Current body");
  });

  it("loads the first body alone, then up to four remaining bodies concurrently", async () => {
    const ids = ["m0", "m1", "m2", "m3", "m4", "m5"];
    const deferred = new Map(ids.map((id) => [id, deferredBody()]));
    const getBody = vi.spyOn(mailClient, "getReaderMessageBody")
      .mockImplementation((_threadId, messageId) => deferred.get(messageId)!.promise);
    const detail = headers("thread", ids);
    renderHook(() => useReaderMessageBodies(detail, ids));

    expect(getBody.mock.calls).toEqual([["thread", "m0"]]);

    await act(async () => { deferred.get("m0")!.resolve(body("Body 0")); });
    await waitFor(() => expect(getBody.mock.calls.map(([, id]) => id)).toEqual(["m0", "m1", "m2", "m3", "m4"]));

    await act(async () => { deferred.get("m1")!.resolve(body("Body 1")); });
    await waitFor(() => expect(getBody.mock.calls.map(([, id]) => id)).toEqual(["m0", "m1", "m2", "m3", "m4", "m5"]));
  });

  it("preserves already-loaded message object identity as later bodies resolve", async () => {
    const first = deferredBody();
    const second = deferredBody();
    vi.spyOn(mailClient, "getReaderMessageBody")
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    const detail = headers("thread", ["first", "second"]);
    const { result } = renderHook(() => useReaderMessageBodies(detail, ["first", "second"]));

    await act(async () => { first.resolve(body("First body")); });
    const loadedFirst = result.current.detail!.messages[0];
    if (!loadedFirst) throw new Error("expected the first message");
    expect(loadedFirst.bodyText).toBe("First body");

    await act(async () => { second.resolve(body("Second body")); });
    expect(result.current.detail!.messages[0]).toBe(loadedFirst);
    expect(result.current.detail!.messages[1]?.bodyText).toBe("Second body");
  });
});
