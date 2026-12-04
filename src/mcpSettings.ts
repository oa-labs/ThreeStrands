import { invoke } from "@tauri-apps/api/core";

export type McpAccessLevel = "read_only" | "read_organize" | "read_organize_send";

export type McpSettings = {
  enabled: boolean;
  accessLevel: McpAccessLevel;
  visibleAccounts: string[] | null;
  calendarEnabled: boolean;
  tasksEnabled: boolean;
  notesEnabled: boolean;
  contactsEnabled: boolean;
};

export type McpClientDecision = "allowed" | "denied";

export type McpClient = {
  name: string;
  decision: McpClientDecision | null;
  firstSeenAt: string;
  lastSeenAt: string;
};

export type McpActivityOutcome = "ok" | "refused" | "error" | "approved" | "declined" | "timed_out";

export type McpActivityRow = {
  at: string;
  sessionId: string;
  clientName: string;
  toolName: string;
  accountId: string | null;
  threadId: string | null;
  draftId: string | null;
  taskId: string | null;
  outcome: McpActivityOutcome;
  resultCount: number | null;
};

export type McpSetupInfo = {
  executablePath: string;
  socketPath: string | null;
  pipeName: string | null;
  isWindows: boolean;
  claudeDesktopInstalled: boolean;
};

export type McpClaudeDesktopInstall = {
  installed: boolean;
  opened: boolean;
};

export type McpTestConnection = {
  enabled: boolean;
  activeSessions: number;
  lastSeenClient: McpClient | null;
};

function isSettingsShape(value: unknown): value is {
  enabled: boolean;
  accessLevel: string;
  visibleAccounts: string[] | null;
  calendarEnabled: boolean;
  tasksEnabled: boolean;
  notesEnabled: boolean;
  contactsEnabled: boolean;
} {
  return (
    typeof value === "object" &&
    value !== null &&
    "enabled" in value &&
    typeof (value as { enabled?: unknown }).enabled === "boolean"
  );
}

function normSettings(value: {
  enabled: boolean;
  accessLevel: string;
  visibleAccounts: string[] | null;
  calendarEnabled: boolean;
  tasksEnabled: boolean;
  notesEnabled: boolean;
  contactsEnabled: boolean;
}): McpSettings {
  return {
    enabled: value.enabled,
    accessLevel: (value.accessLevel as McpAccessLevel) ?? "read_organize",
    visibleAccounts: value.visibleAccounts ?? null,
    calendarEnabled: value.calendarEnabled ?? false,
    tasksEnabled: value.tasksEnabled ?? false,
    notesEnabled: value.notesEnabled ?? false,
    contactsEnabled: value.contactsEnabled ?? false,
  };
}

const DEFAULT_MCP_SETTINGS: McpSettings = {
  enabled: false,
  accessLevel: "read_organize",
  visibleAccounts: null,
  calendarEnabled: true,
  tasksEnabled: true,
  notesEnabled: true,
  contactsEnabled: true,
};

export async function mcpGetSettings(): Promise<McpSettings> {
  const value = await invoke<unknown>("mcp_get_settings");
  if (!isSettingsShape(value)) return DEFAULT_MCP_SETTINGS;
  return normSettings(value);
}

export async function mcpSaveSettings(settings: McpSettings): Promise<McpSettings> {
  const value = await invoke<unknown>("mcp_save_settings", { settings });
  if (!isSettingsShape(value)) return settings;
  return normSettings(value);
}

export async function mcpSetEnabled(enabled: boolean): Promise<McpSettings> {
  const value = await invoke<unknown>("mcp_set_enabled", { enabled });
  if (!isSettingsShape(value)) return { ...DEFAULT_MCP_SETTINGS, enabled };
  return normSettings(value);
}

export async function mcpListClients(): Promise<McpClient[]> {
  const value = await invoke<McpClient[]>("mcp_list_clients");
  return Array.isArray(value) ? value : [];
}

export async function mcpDisconnectClient(name: string): Promise<number> {
  return invoke<number>("mcp_disconnect_client", { name });
}

export async function mcpForgetClient(name: string): Promise<void> {
  await invoke<void>("mcp_forget_client", { name });
}

export async function mcpListActivity(limit?: number): Promise<McpActivityRow[]> {
  const value = await invoke<McpActivityRow[]>("mcp_list_activity", { limit: limit ?? 50 });
  return Array.isArray(value) ? value : [];
}

export async function mcpSetupInfo(): Promise<McpSetupInfo> {
  const value = await invoke<unknown>("mcp_setup_info");
  if (
    typeof value === "object" &&
    value !== null &&
    "executablePath" in value &&
    typeof (value as { executablePath?: unknown }).executablePath === "string"
  ) {
    const v = value as McpSetupInfo;
    return {
      executablePath: v.executablePath,
      socketPath: v.socketPath ?? null,
      pipeName: v.pipeName ?? null,
      isWindows: Boolean(v.isWindows),
      claudeDesktopInstalled: Boolean(v.claudeDesktopInstalled),
    };
  }
  return {
    executablePath: "",
    socketPath: null,
    pipeName: null,
    isWindows: false,
    claudeDesktopInstalled: false,
  };
}

export async function mcpAddToClaudeDesktop(): Promise<McpClaudeDesktopInstall> {
  const value = await invoke<unknown>("mcp_add_to_claude_desktop");
  if (
    typeof value === "object" &&
    value !== null &&
    "installed" in value &&
    "opened" in value
  ) {
    const v = value as McpClaudeDesktopInstall;
    return { installed: Boolean(v.installed), opened: Boolean(v.opened) };
  }
  return { installed: false, opened: false };
}

export async function mcpTestConnection(): Promise<McpTestConnection> {
  const value = await invoke<unknown>("mcp_test_connection");
  if (
    typeof value === "object" &&
    value !== null &&
    "enabled" in value
  ) {
    const v = value as McpTestConnection;
    return {
      enabled: Boolean(v.enabled),
      activeSessions: typeof v.activeSessions === "number" ? v.activeSessions : 0,
      lastSeenClient: v.lastSeenClient ?? null,
    };
  }
  return { enabled: false, activeSessions: 0, lastSeenClient: null };
}

/** Computes what to persist for account visibility. `None` clears the stored selection. */
export function visibleAccountsForSave(
  checked: Set<string>,
  allAccountIds: string[],
): string[] | null {
  if (checked.size === allAccountIds.length) return null;
  if (checked.size === 0) return [];
  // Only keep ids that are still known; unknown ids are dropped.
  return allAccountIds.filter((id) => checked.has(id));
}

export const ACCESS_LEVELS: Array<{ value: McpAccessLevel; label: string; description: string }> = [
  {
    value: "read_only",
    label: "Read Only",
    description: "Search and read mail, labels, splits, drafts, calendar, tasks, notes, and contacts.",
  },
  {
    value: "read_organize",
    label: "Read and Organize",
    description: "Also archive, trash, restore, mark read or unread, star, label, snooze, create and update tasks, and create, edit, or discard drafts.",
  },
  {
    value: "read_organize_send",
    label: "Read, Organize, and Send with Approval",
    description: "Also request a send, which always opens the approval sheet in ThreeStrands.",
  },
];

export function accessLevelLabel(level: McpAccessLevel): string {
  return ACCESS_LEVELS.find((item) => item.value === level)?.label ?? level;
}
