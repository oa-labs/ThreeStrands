import { describe, expect, it, vi } from "vitest";
import { submitOnModEnter } from "./submitOnModEnter";

function keyEvent(overrides: Partial<{ key: string; metaKey: boolean; ctrlKey: boolean }> = {}) {
  return {
    key: "Enter",
    metaKey: false,
    ctrlKey: false,
    ...overrides,
    preventDefault: vi.fn(),
    currentTarget: { requestSubmit: vi.fn() },
  };
}

describe("submitOnModEnter", () => {
  it("submits the form on Meta+Enter and Ctrl+Enter", () => {
    for (const overrides of [{ metaKey: true }, { ctrlKey: true }]) {
      const event = keyEvent(overrides);
      submitOnModEnter(event);
      expect(event.preventDefault).toHaveBeenCalledOnce();
      expect(event.currentTarget.requestSubmit).toHaveBeenCalledOnce();
    }
  });

  it("ignores plain Enter and other keys", () => {
    for (const overrides of [{}, { key: "a", metaKey: true }]) {
      const event = keyEvent(overrides);
      submitOnModEnter(event);
      expect(event.preventDefault).not.toHaveBeenCalled();
      expect(event.currentTarget.requestSubmit).not.toHaveBeenCalled();
    }
  });

  it("still submits with Shift or Alt held, as the inline handlers did", () => {
    const event = { ...keyEvent({ metaKey: true }), shiftKey: true, altKey: true };
    submitOnModEnter(event);
    expect(event.preventDefault).toHaveBeenCalledOnce();
    expect(event.currentTarget.requestSubmit).toHaveBeenCalledOnce();
  });
});
