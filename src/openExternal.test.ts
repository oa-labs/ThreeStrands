import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "./openExternal";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

describe("openUrl", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
  });

  it("invokes the native external-url command with the url", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(undefined);
    await openUrl("https://example.com/a?b=1");
    expect(invoke).toHaveBeenCalledWith("open_external_url", { url: "https://example.com/a?b=1" });
  });

  it("propagates native refusals to the caller", async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error("That link type cannot be opened."));
    await expect(openUrl("file:///etc/passwd")).rejects.toThrow("That link type cannot be opened.");
  });
});
