import { afterEach, describe, expect, it, vi } from "vitest";
import { copyTextWhenReady } from "./copyTextWhenReady";

const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
const previousClipboardItem = Object.getOwnPropertyDescriptor(globalThis, "ClipboardItem");

afterEach(() => {
  if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
  if (previousClipboardItem) Object.defineProperty(globalThis, "ClipboardItem", previousClipboardItem);
  else Reflect.deleteProperty(globalThis, "ClipboardItem");
});

class FakeClipboardItem {
  constructor(readonly items: Record<string, Promise<Blob>>) {}
}

function deferred() {
  let resolve!: (value: string) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<string>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

describe("copyTextWhenReady", () => {
  it("claims the clipboard during the call and fills it when the text arrives", async () => {
    const write = vi.fn(async (items: FakeClipboardItem[]) => {
      const blob = await items[0].items["text/plain"];
      return blob.text();
    });
    Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: FakeClipboardItem });
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { write, writeText: vi.fn() } });
    const text = deferred();

    const copied = copyTextWhenReady(text.promise);
    // The write starts before the text exists, inside the click's activation.
    expect(write).toHaveBeenCalledTimes(1);
    text.resolve("https://example.test/link");
    await copied;
    await expect(write.mock.results[0].value).resolves.toBe("https://example.test/link");
  });

  it("writes plain text after it arrives when ClipboardItem is unavailable", async () => {
    Reflect.deleteProperty(globalThis, "ClipboardItem");
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    await copyTextWhenReady(Promise.resolve("https://example.test/link"));
    expect(writeText).toHaveBeenCalledWith("https://example.test/link");
  });

  it("copies nothing and rejects with the reason when the text fails", async () => {
    Reflect.deleteProperty(globalThis, "ClipboardItem");
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    await expect(copyTextWhenReady(Promise.reject(new Error("upload failed")))).rejects.toThrow("upload failed");
    expect(writeText).not.toHaveBeenCalled();
  });
});
