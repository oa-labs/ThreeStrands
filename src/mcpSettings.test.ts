import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { invoke } from "@tauri-apps/api/core";
import {
  mcpGetSettings,
  mcpSaveSettings,
  mcpSetEnabled,
  type McpSettings,
} from "./mcpSettings";

const validSettings: McpSettings = {
  enabled: true,
  accessLevel: "read_only",
  visibleAccounts: ["a@example.com"],
  calendarEnabled: false,
  tasksEnabled: true,
  notesEnabled: true,
  contactsEnabled: false,
  httpEnabled: false,
  httpPort: 9000,
};

function omit(key: string): Record<string, unknown> {
  const copy: Record<string, unknown> = {
    ...(validSettings as unknown as Record<string, unknown>),
  };
  delete copy[key];
  return copy;
}

function replaced(key: string, value: unknown): Record<string, unknown> {
  return {
    ...(validSettings as unknown as Record<string, unknown>),
    [key]: value,
  };
}

beforeEach(() => {
  vi.mocked(invoke).mockReset();
});

afterEach(() => {
  vi.mocked(invoke).mockReset();
});

describe("mcp settings wrappers", () => {
  it("mcpGetSettings resolves a normalized copy of native settings", async () => {
    const fixture: McpSettings = {
      ...validSettings,
      visibleAccounts: ["a@example.com"],
    };
    vi.mocked(invoke).mockResolvedValue(fixture);
    const result = await mcpGetSettings();
    expect(result).toEqual(validSettings);
    expect(result.accessLevel).toBe("read_only");
    expect(result.calendarEnabled).toBe(false);
    expect(result.visibleAccounts).not.toBe(fixture.visibleAccounts);
    result.visibleAccounts?.push("b@example.com");
    expect(fixture.visibleAccounts).toEqual(["a@example.com"]);
  });

  it("mcpGetSettings preserves visibleAccounts null as all accounts", async () => {
    vi.mocked(invoke).mockResolvedValue({
      ...validSettings,
      visibleAccounts: null,
    });
    const result = await mcpGetSettings();
    expect(result.visibleAccounts).toBeNull();
  });

  it("mcpSaveSettings resolves the native-returned settings, including its enabled value", async () => {
    const input: McpSettings = { ...validSettings, enabled: true };
    const native: McpSettings = { ...validSettings, enabled: false };
    vi.mocked(invoke).mockResolvedValue(native);
    const result = await mcpSaveSettings(input);
    expect(invoke).toHaveBeenCalledWith("mcp_save_settings", { settings: input });
    expect(result.enabled).toBe(false);
    expect(result).toEqual(native);
  });

  it("mcpSetEnabled resolves the native-returned settings", async () => {
    vi.mocked(invoke).mockResolvedValue({ ...validSettings, enabled: true });
    const result = await mcpSetEnabled(true);
    expect(invoke).toHaveBeenCalledWith("mcp_set_enabled", { enabled: true });
    expect(result.enabled).toBe(true);
    expect(result.accessLevel).toBe("read_only");
    expect(result.calendarEnabled).toBe(false);
  });

  it("defaults omitted httpEnabled and httpPort while preserving restricted state", async () => {
    vi.mocked(invoke).mockResolvedValue({
      enabled: true,
      accessLevel: "read_only",
      visibleAccounts: ["a@example.com"],
      calendarEnabled: false,
      tasksEnabled: true,
      notesEnabled: true,
      contactsEnabled: false,
    });
    const result = await mcpGetSettings();
    expect(result.httpEnabled).toBe(false);
    expect(result.httpPort).toBe(8787);
    expect(result.visibleAccounts).toEqual(["a@example.com"]);
    expect(result.accessLevel).toBe("read_only");
    expect(result.enabled).toBe(true);
    expect(result.calendarEnabled).toBe(false);
  });

  it("accepts httpPort at both ends of the valid range", async () => {
    for (const httpPort of [1024, 65535]) {
      vi.mocked(invoke).mockResolvedValue({ ...validSettings, httpPort });
      const result = await mcpGetSettings();
      expect(result.httpPort).toBe(httpPort);
    }
  });

  const invalidCases: Array<[string, unknown]> = [
    ["null", null],
    ["an array", []],
    ["an empty object", {}],
    ["enabled as a string", replaced("enabled", "true")],
    ["an unknown accessLevel", replaced("accessLevel", "admin")],
    ["accessLevel undefined", replaced("accessLevel", undefined)],
    ["accessLevel deleted", omit("accessLevel")],
    ["accessLevel null", replaced("accessLevel", null)],
    ["visibleAccounts deleted", omit("visibleAccounts")],
    ["visibleAccounts undefined", replaced("visibleAccounts", undefined)],
    ["visibleAccounts as a string", replaced("visibleAccounts", "a@example.com")],
    ["visibleAccounts with a non-string item", replaced("visibleAccounts", ["ok", 42])],
    ["visibleAccounts with a blank id", replaced("visibleAccounts", [""])],
    ["calendarEnabled deleted", omit("calendarEnabled")],
    ["calendarEnabled as a string", replaced("calendarEnabled", "false")],
    ["tasksEnabled deleted", omit("tasksEnabled")],
    ["tasksEnabled undefined", replaced("tasksEnabled", undefined)],
    ["notesEnabled deleted", omit("notesEnabled")],
    ["contactsEnabled deleted", omit("contactsEnabled")],
    ["httpEnabled as a string", replaced("httpEnabled", "yes")],
    ["httpPort below the valid range", replaced("httpPort", 80)],
    ["httpPort above the valid range", replaced("httpPort", 70000)],
    ["httpPort fractional", replaced("httpPort", 1024.5)],
    ["httpPort as a string", replaced("httpPort", "8787")],
    ["httpPort null", replaced("httpPort", null)],
  ];

  it.each(invalidCases)(
    "rejects %s in all three wrappers instead of falling back to defaults",
    async (_name, payload) => {
      vi.mocked(invoke).mockResolvedValue(payload);
      await expect(mcpGetSettings()).rejects.toThrow();
      await expect(mcpSaveSettings(validSettings)).rejects.toThrow();
      await expect(mcpSetEnabled(true)).rejects.toThrow();
    },
  );

  it("propagates invoke rejections from all three wrappers", async () => {
    vi.mocked(invoke).mockRejectedValue(new Error("db locked"));
    await expect(mcpGetSettings()).rejects.toThrow("db locked");
    await expect(mcpSaveSettings(validSettings)).rejects.toThrow("db locked");
    await expect(mcpSetEnabled(true)).rejects.toThrow("db locked");
  });
});
