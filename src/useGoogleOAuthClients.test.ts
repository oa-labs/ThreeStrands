import { act, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useGoogleOAuthClients } from "./useGoogleOAuthClients";

it("loads OAuth settings without a native event listener in the browser", async () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  try {
    renderHook(() => useGoogleOAuthClients());
    await act(async () => {});
    expect(warn).not.toHaveBeenCalled();
  } finally {
    warn.mockRestore();
  }
});
