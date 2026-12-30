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
  httpEnabled: boolean;
  httpPort: number;
};

/** A stored answer for a claimed name. "allowed" is legacy from before approval became per-connection: it grants no access. "denied" is a saved denial that blocks new sessions with the name until Forget. */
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
  canInstallCli: boolean;
  cliInstalledPath: string | null;
  cliInPath: boolean;
  httpEndpoint: string | null;
};

export type McpCliInstallResult = {
  linkPath: string;
  targetPath: string;
  alreadyInstalled: boolean;
  inPath: boolean;
  pathExportHint: string | null;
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

/** Access a device-local capability token may grant. Tokens are capped below send: `read_organize_send` can never be granted unattended. */
export type McpTokenAccessLevel = "read_only" | "read_organize";

/** One capability token as Settings shows it: metadata only, never a secret or digest. */
export type McpTokenSummary = {
  id: string;
  label: string;
  accessLevel: McpTokenAccessLevel;
  visibleAccounts: string[] | null;
  createdAt: string;
  lastUsedAt: string | null;
  revokedAt: string | null;
};

/** A freshly created token. `rawToken` is shown once and must never be persisted. */
export type CreatedMcpToken = {
  token: McpTokenSummary;
  rawToken: string;
};

const DEFAULT_MCP_SETTINGS: McpSettings = {
  enabled: false,
  accessLevel: "read_organize",
  visibleAccounts: null,
  calendarEnabled: true,
  tasksEnabled: true,
  notesEnabled: true,
  contactsEnabled: true,
  httpEnabled: false,
  httpPort: 8787,
};

function parseSettings(value: unknown): McpSettings | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;

  const enabled = record.enabled;
  if (typeof enabled !== "boolean") return null;

  const accessLevel = record.accessLevel;
  if (
    accessLevel !== "read_only" &&
    accessLevel !== "read_organize" &&
    accessLevel !== "read_organize_send"
  ) {
    return null;
  }

  if (!("visibleAccounts" in record)) return null;
  const rawVisibleAccounts = record.visibleAccounts;
  let visibleAccounts: string[] | null;
  if (rawVisibleAccounts === null) {
    visibleAccounts = null;
  } else if (
    Array.isArray(rawVisibleAccounts) &&
    rawVisibleAccounts.every(
      (item) => typeof item === "string" && item.trim().length > 0,
    )
  ) {
    visibleAccounts = rawVisibleAccounts.slice();
  } else {
    return null;
  }

  const calendarEnabled = record.calendarEnabled;
  if (typeof calendarEnabled !== "boolean") return null;
  const tasksEnabled = record.tasksEnabled;
  if (typeof tasksEnabled !== "boolean") return null;
  const notesEnabled = record.notesEnabled;
  if (typeof notesEnabled !== "boolean") return null;
  const contactsEnabled = record.contactsEnabled;
  if (typeof contactsEnabled !== "boolean") return null;

  let httpEnabled: boolean;
  if (record.httpEnabled === undefined) {
    httpEnabled = DEFAULT_MCP_SETTINGS.httpEnabled;
  } else if (typeof record.httpEnabled === "boolean") {
    httpEnabled = record.httpEnabled;
  } else {
    return null;
  }

  let httpPort: number;
  if (record.httpPort === undefined) {
    httpPort = DEFAULT_MCP_SETTINGS.httpPort;
  } else if (
    typeof record.httpPort === "number" &&
    Number.isInteger(record.httpPort) &&
    record.httpPort >= 1024 &&
    record.httpPort <= 65535
  ) {
    httpPort = record.httpPort;
  } else {
    return null;
  }

  return {
    enabled,
    accessLevel,
    visibleAccounts,
    calendarEnabled,
    tasksEnabled,
    notesEnabled,
    contactsEnabled,
    httpEnabled,
    httpPort,
  };
}

export async function mcpGetSettings(): Promise<McpSettings> {
  const value = await invoke<unknown>("mcp_get_settings");
  const parsed = parseSettings(value);
  if (parsed === null) {
    throw new Error("Connected Assistants returned invalid settings.");
  }
  return parsed;
}

export async function mcpSaveSettings(settings: McpSettings): Promise<McpSettings> {
  const value = await invoke<unknown>("mcp_save_settings", { settings });
  const parsed = parseSettings(value);
  if (parsed === null) {
    throw new Error("Connected Assistants returned invalid settings.");
  }
  return parsed;
}

export async function mcpSetEnabled(enabled: boolean): Promise<McpSettings> {
  const value = await invoke<unknown>("mcp_set_enabled", { enabled });
  const parsed = parseSettings(value);
  if (parsed === null) {
    throw new Error("Connected Assistants returned invalid settings.");
  }
  return parsed;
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
      canInstallCli: Boolean(v.canInstallCli),
      cliInstalledPath: typeof v.cliInstalledPath === "string" ? v.cliInstalledPath : null,
      cliInPath: Boolean(v.cliInPath),
      httpEndpoint: typeof v.httpEndpoint === "string" ? v.httpEndpoint : null,
    };
  }
  return {
    executablePath: "",
    socketPath: null,
    pipeName: null,
    isWindows: false,
    claudeDesktopInstalled: false,
    canInstallCli: false,
    cliInstalledPath: null,
    cliInPath: false,
    httpEndpoint: null,
  };
}

export async function mcpInstallCli(): Promise<McpCliInstallResult> {
  const value = await invoke<unknown>("mcp_install_cli");
  if (
    typeof value === "object" &&
    value !== null &&
    "linkPath" in value &&
    typeof (value as { linkPath?: unknown }).linkPath === "string"
  ) {
    const v = value as McpCliInstallResult;
    return {
      linkPath: v.linkPath,
      targetPath: typeof v.targetPath === "string" ? v.targetPath : "",
      alreadyInstalled: Boolean(v.alreadyInstalled),
      inPath: Boolean(v.inPath),
      pathExportHint: typeof v.pathExportHint === "string" ? v.pathExportHint : null,
    };
  }
  throw new Error("Could not install CLI command.");
}

export async function mcpGetSkill(): Promise<string> {
  return invoke<string>("mcp_get_skill");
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

export async function mcpListTokens(): Promise<McpTokenSummary[]> {
  const value = await invoke<McpTokenSummary[]>("mcp_list_tokens");
  return Array.isArray(value) ? value : [];
}

export async function mcpCreateToken(
  label: string,
  accessLevel: McpTokenAccessLevel,
  visibleAccounts: string[] | null,
): Promise<CreatedMcpToken> {
  return invoke<CreatedMcpToken>("mcp_create_token", {
    label,
    accessLevel,
    visibleAccounts,
  });
}

export async function mcpRevokeToken(id: string): Promise<boolean> {
  const value = await invoke<boolean>("mcp_revoke_token", { id });
  return value === true;
}

/** Computes what to persist for account visibility over the full task-owner list (mail plus connected calendar accounts). Checking every owner stores `null` ("all visible"); `None` clears the stored selection. */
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

export type McpApprovalKind = "new_client" | "send" | "calendar_invitation";

export type McpApprovalDecision = "approved" | "declined" | "edit_in_composer";

export type McpApprovalRequest = {
  id: string;
  kind: McpApprovalKind;
  clientName: string;
  clientVersion: string;
  sessionId: string;
  toolName: string | null;
  title: string;
  description: string;
  createdAt: string;
  /** Kind-specific details the sheet renders (e.g. `new_client` access level and accounts). */
  metadata: Record<string, unknown> | null;
};

/** Emitted by the native layer when an MCP approval is raised; the sheet drains pending approvals on mount too. */
export const MCP_APPROVAL_REQUESTED_EVENT = "mcp-approval-requested";

/** Emitted when workspace data changed behind the views, so tasks and notes refresh without switching windows. */
export const WORKSPACE_DATA_CHANGED_EVENT = "workspace-data-changed";

export type WorkspaceDataKind = "tasks" | "notes";

export type WorkspaceDataChangedPayload = { kind: WorkspaceDataKind; noteIds?: string[] };

/** Emitted when an MCP calendar write changed the schedule, so the schedule views refresh without switching windows. */
export const CALENDAR_SCHEDULE_CHANGED_EVENT = "calendar-schedule-changed";

export type CalendarScheduleChangedPayload = { kind: "calendar" };

function isApprovalShape(value: unknown): value is McpApprovalRequest {
  if (typeof value !== "object" || value === null) return false;
  const record = value as Record<string, unknown>;
  return (
    typeof record.id === "string" &&
    record.id.length > 0 &&
    (record.kind === "new_client" || record.kind === "send" || record.kind === "calendar_invitation") &&
    typeof record.clientName === "string" &&
    typeof record.title === "string"
  );
}

function normApproval(value: McpApprovalRequest): McpApprovalRequest {
  const metadata = value.metadata as Record<string, unknown> | null;
  return {
    id: value.id,
    kind: value.kind,
    clientName: value.clientName,
    clientVersion: typeof value.clientVersion === "string" ? value.clientVersion : "",
    sessionId: typeof value.sessionId === "string" ? value.sessionId : "",
    toolName: typeof value.toolName === "string" ? value.toolName : null,
    title: value.title,
    description: typeof value.description === "string" ? value.description : "",
    createdAt: typeof value.createdAt === "string" ? value.createdAt : "",
    metadata: typeof metadata === "object" && metadata !== null ? metadata : null,
  };
}

export async function mcpListPendingApprovals(): Promise<McpApprovalRequest[]> {
  const value = await invoke<unknown>("mcp_list_pending_approvals");
  if (!Array.isArray(value)) return [];
  return (value as unknown[]).filter(isApprovalShape).map(normApproval);
}

export async function mcpResolveApproval(id: string, decision: McpApprovalDecision): Promise<boolean> {
  const value = await invoke<unknown>("mcp_resolve_approval", { id, decision });
  return value === true;
}

export type McpProposalKind = "send_draft" | "calendar_create" | "calendar_update";

export type McpProposalState =
  | "pending"
  | "approved"
  | "declined"
  | "edited_by_user"
  | "voided"
  | "failed"
  | "canceled"
  | "expired";

/** One staged async MCP proposal as the Rust store (`db::mcp_proposals`) serializes it. */
export type McpProposal = {
  id: string;
  kind: McpProposalKind;
  state: McpProposalState;
  accountId: string;
  clientName: string;
  clientVersion: string;
  tokenId: string | null;
  tokenLabel: string | null;
  title: string;
  summary: string;
  reason: string | null;
  payloadJson: unknown;
  resultJson: unknown;
  error: string | null;
  createdAt: string;
  updatedAt: string;
  expiresAt: string;
  resolvedAt: string | null;
};

/** Emitted by the native layer whenever the async proposal queue changes. */
export const MCP_PROPOSALS_CHANGED_EVENT = "mcp-proposals-changed";

export async function listMcpProposals(
  accountId?: string,
  stateFilter?: string,
): Promise<McpProposal[]> {
  const value = await invoke<unknown>("mcp_list_proposals", {
    accountId: accountId ?? null,
    stateFilter: stateFilter ?? null,
  });
  return Array.isArray(value) ? (value as McpProposal[]) : [];
}

export async function resolveMcpProposal(
  id: string,
  decision: McpApprovalDecision,
): Promise<McpProposal> {
  return invoke<McpProposal>("mcp_resolve_proposal", { id, decision });
}
