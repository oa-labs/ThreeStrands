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
    expect(result.current.detail?.messages[2].bodyText).toBe("Active body");
    expect(result.current.detail?.messages[1].bodyPending).toBe(true);
    expect(getBody.mock.calls).toEqual([["thread", "active"], ["thread", "expanded"]]);

    await act(async () => { expanded.resolve(body("Other body")); });
    expect(getBody).toHaveBeenCalledTimes(2);
    rerender({ ids: ["collapsed", "expanded", "active"] });
    await waitFor(() => expect(result.current.detail?.messages[0].bodyText).toBe("Expanded later"));
    rerender({ ids: ["active"] });
    expect(result.current.detail?.messages[0].bodyText).toBe("Expanded later");
    expect(getBody.mock.calls.map(([, id]) => id)).toEqual(["active", "expanded", "collapsed"]);
  });

  it("returns an error for just the failed body and retries it on request", async () => {
    const getBody = vi.spyOn(mailClient, "getReaderMessageBody")
      .mockRejectedValueOnce(new Error("Cannot read body"))
      .mockResolvedValueOnce(body("Second body"))
      .mockResolvedValueOnce(body("Recovered body"));
    const detail = headers("thread", ["first", "second"]);
    const { result } = renderHook(() => useReaderMessageBodies(detail, ["first", "second"]));
    await waitFor(() => expect(result.current.detail?.messages[1].bodyText).toBe("Second body"));
    expect(result.current.outcomes.get("first")).toEqual({ error: "Cannot read body" });
    act(() => result.current.retry("first"));
    await waitFor(() => expect(result.current.detail?.messages[0].bodyText).toBe("Recovered body"));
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
    await waitFor(() => expect(result.current.detail?.messages[0].bodyText).toBe("Current body"));
    await act(async () => { previous.resolve(body("Old body")); });
    expect(result.current.detail?.messages[0].bodyText).toBe("Current body");
  });
});
