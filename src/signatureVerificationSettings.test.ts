import { beforeEach, describe, expect, it, vi } from "vitest";

describe("browser signature verification defaults", () => {
  beforeEach(() => {
    vi.resetModules();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("defaults to people you know and preserves a choice of manual", async () => {
    const { getSignatureVerification, setSignatureVerification } = await import("./signatureVerificationSettings");
    expect(await getSignatureVerification()).toBe("known");
    await setSignatureVerification("manual");
    expect(await getSignatureVerification()).toBe("manual");
    await setSignatureVerification("all");
    expect(await getSignatureVerification()).toBe("all");
  });
});
