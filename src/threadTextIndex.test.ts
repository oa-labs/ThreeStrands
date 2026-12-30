import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { EMPTY_PRIOR_THREAD_TEXT } from "./quotedHistory";
import { threadTextIndex, useStablePriorThreadTexts } from "./threadTextIndex";

describe("threadTextIndex", () => {
  it("indexes decoded plain text and falls back to the HTML body", () => {
    const index = threadTextIndex([
      { bodyText: "Tom &amp; Jerry went home early", bodyHtml: "<p>ignored when text exists</p>" },
      { bodyText: "  ", bodyHtml: "<p>Only <b>rich</b> text here</p><script>never indexed words</script>" },
    ]);
    const prior = index.before(2);
    expect(prior.has("tom jerry went home")).toBe(true);
    expect(prior.has("tom amp jerry went")).toBe(false);
    expect(prior.has("ignored when text exists")).toBe(false);
    expect(prior.has("only rich text here")).toBe(true);
    expect(prior.has("never indexed words")).toBe(false);
  });

  it("returns EMPTY_PRIOR_THREAD_TEXT when no earlier message has text and keeps prior identity when only later messages load", () => {
    const m0 = { bodyText: "alpha beta gamma delta", bodyHtml: "" };
    const m1 = { bodyText: "epsilon zeta eta theta", bodyHtml: "" };
    const m2Pending = { bodyText: "", bodyHtml: "" };
    const m2Loaded = { bodyText: "iota kappa lambda mu", bodyHtml: "" };

    const { result, rerender } = renderHook(
      ({ messages }) => useStablePriorThreadTexts(messages, threadTextIndex(messages)),
      { initialProps: { messages: [m0, m1, m2Pending] } },
    );
    const initial = result.current;
    expect(initial[0]).toBe(EMPTY_PRIOR_THREAD_TEXT);
    expect(initial[1]?.has("alpha beta gamma delta")).toBe(true);
    expect(initial[2]?.has("epsilon zeta eta theta")).toBe(true);

    rerender({ messages: [m0, m1, m2Loaded] });
    expect(result.current[0]).toBe(EMPTY_PRIOR_THREAD_TEXT);
    expect(result.current[1]).toBe(initial[1]);
    expect(result.current[2]).toBe(initial[2]);

    const m0Empty = { bodyText: "", bodyHtml: "" };
    const emptyIndex = threadTextIndex([m0Empty, m2Pending]);
    expect(emptyIndex.before(0)).toBe(EMPTY_PRIOR_THREAD_TEXT);
    expect(emptyIndex.before(1)).toBe(EMPTY_PRIOR_THREAD_TEXT);
  });
});
