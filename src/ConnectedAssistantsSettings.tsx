import { useCallback, useEffect, useState } from "react";
import { Copy, Check } from "lucide-react";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { InlineConfirm } from "./InlineConfirm";
import type { Account, CalendarAccount } from "./domain";
import { taskOwnerAccounts } from "./taskAccounts";
import {
  ACCESS_LEVELS,
  accessLevelLabel,
  mcpAddToClaudeDesktop,
  mcpDisconnectClient,
  mcpForgetClient,
  mcpGetSettings,
  mcpGetSkill,
  mcpInstallCli,
  mcpCreateToken,
  mcpListActivity,
  mcpListClients,
  mcpListTokens,
  mcpRevokeToken,
  mcpSaveSettings,
  mcpSetEnabled,
  mcpSetupInfo,
  mcpTestConnection,
  visibleAccountsForSave,
  type CreatedMcpToken,
  type McpActivityRow,
  type McpClaudeDesktopInstall,
  type McpCliInstallResult,
  type McpClient,
  type McpSettings,
  type McpSetupInfo,
  type McpTestConnection,
  type McpTokenAccessLevel,
  type McpTokenSummary,
} from "./mcpSettings";

function formatTimestamp(iso: string): string {
  try {
    const date = new Date(iso);
    if (isNaN(date.getTime())) return iso;
    return date.toLocaleString();
  } catch {
    return iso;
  }
}

function quoteForShell(value: string): string {
  // Shell paths with spaces need quoting. Single-quote and escape.
  if (!/\s/.test(value)) return value;
  return `'${value.replace(/'/g, `'\\''`)}'`;
}

/** Token grants stop below send approval: these are the only levels a token may ever carry. */
const TOKEN_ACCESS_LEVEL_OPTIONS = ACCESS_LEVELS.filter(
  (level): level is (typeof ACCESS_LEVELS)[number] & { value: McpTokenAccessLevel } =>
    level.value !== "read_organize_send",
);

function setupSnippets(executablePath: string) {
  const exe = quoteForShell(executablePath);
  const launch = `${exe} mcp --launch`;
  return [
    {
      id: "claude-desktop",
      title: "Claude Desktop",
      hint: "Paste into Claude Desktop’s config file (claude_desktop_config.json) for manual setup.",
      copyLabel: "Copy Claude Desktop Config",
      text: `{
  "mcpServers": {
    "threestrands": {
      "command": "${executablePath}",
      "args": ["mcp", "--launch"]
    }
  }
}`,
    },
    {
      id: "claude-code",
      title: "Claude Code",
      hint: "Run once in a terminal; it points at the installed executable.",
      copyLabel: "Copy Claude Code Command",
      text: `claude mcp add threestrands -- ${launch}`,
    },
    {
      id: "codex",
      title: "Codex",
      hint: "Run once in a terminal; it points at the installed executable.",
      copyLabel: "Copy Codex Command",
      text: `codex mcp add threestrands -- ${launch}`,
    },
    {
      id: "cursor",
      title: "Cursor",
      hint: "Paste into Cursor’s MCP settings (mcp.json).",
      copyLabel: "Copy Cursor Config",
      text: `{
  "mcpServers": {
    "threestrands": {
      "command": "${executablePath}",
      "args": ["mcp", "--launch"]
    }
  }
}`,
    },
    {
      id: "vscode",
      title: "VS Code",
      hint: "Paste into VS Code’s MCP settings (.vscode/mcp.json).",
      copyLabel: "Copy VS Code Config",
      text: `{
  "servers": {
    "threestrands": {
      "command": "${executablePath}",
      "args": ["mcp", "--launch"]
    }
  }
}`,
    },
  ];
}

export type ConnectedAssistantsPage = "access" | "setup" | "tokens";

type ClientSetupId =
  | "claude-desktop"
  | "claude-code"
  | "codex"
  | "cursor"
  | "vscode"
  | "remote-http";

const CLIENT_OPTIONS: Array<{ id: ClientSetupId; label: string }> = [
  { id: "claude-desktop", label: "Claude Desktop" },
  { id: "claude-code", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "cursor", label: "Cursor" },
  { id: "vscode", label: "VS Code" },
  { id: "remote-http", label: "Remote Assistant (Grok Bot / Streamable HTTP)" },
];

export function ConnectedAssistantsSettings({
  page = "access",
  accounts,
  calendarAccounts = [],
}: {
  page?: ConnectedAssistantsPage;
  accounts: Account[];
  calendarAccounts?: CalendarAccount[];
}) {
  const [settings, setSettings] = useState<McpSettings | null>(null);
  const [clients, setClients] = useState<McpClient[]>([]);
  const [activity, setActivity] = useState<McpActivityRow[]>([]);
  const [setupInfo, setSetupInfo] = useState<McpSetupInfo | null>(null);
  const [testResult, setTestResult] = useState<McpTestConnection | null>(null);
  const [installResult, setInstallResult] = useState<McpClaudeDesktopInstall | null>(null);
  const [cliInstallResult, setCliInstallResult] = useState<McpCliInstallResult | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [accountChecked, setAccountChecked] = useState<Set<string>>(new Set());
  const [tokens, setTokens] = useState<McpTokenSummary[]>([]);
  const [tokenLabel, setTokenLabel] = useState("");
  const [tokenAccessLevel, setTokenAccessLevel] =
    useState<McpTokenAccessLevel>("read_only");
  // The raw secret lives only in this state until dismissed; it is
  // never written to localStorage or client storage.
  const [createdToken, setCreatedToken] = useState<CreatedMcpToken | null>(null);
  const [confirmingRevokeId, setConfirmingRevokeId] = useState<string | null>(null);
  const [httpPortInput, setHttpPortInput] = useState("8787");
  const [selectedClient, setSelectedClient] = useState<ClientSetupId>("claude-desktop");

  const refresh = useCallback(async () => {
    try {
      setLoadError(null);
      const [s, c, a] = await Promise.all([
        mcpGetSettings(),
        mcpListClients(),
        mcpListActivity(50),
      ]).catch(() => [null, null, null] as const);
      if (s === null) {
        // Keep old settings if reload failed; show error.
        throw new Error("Could not load Connected Assistants settings");
      }
      setSettings(s);
      setHttpPortInput(String(s.httpPort ?? 8787));
      if (c !== null) setClients(c);
      if (a !== null) setActivity(a);
      // Derive checked set from stored visibility over the full
      // task-owner list (mail plus connected calendar). None means all
      // visible, so every owner is checked.
      const allIds = taskOwnerAccounts(
        accounts,
        calendarAccounts.filter((a) => a.status === "connected"),
      );
      if (s.visibleAccounts === null) {
        setAccountChecked(new Set(allIds));
      } else {
        const visibleLower = new Set(s.visibleAccounts.map((id) => id.toLowerCase()));
        setAccountChecked(
          new Set(allIds.filter((id) => visibleLower.has(id.toLowerCase()))),
        );
      }
    } catch (reason) {
      setLoadError(errorMessage(reason));
    }
    try {
      const info = await mcpSetupInfo();
      setSetupInfo(info);
    } catch {
      // Setup info is best-effort; the pane still works without it.
    }
    try {
      setTokens(await mcpListTokens());
    } catch {
      // Tokens are best-effort too; a failed load must not blank the
      // settings, clients, and activity already shown above.
    }
  }, [accounts, calendarAccounts]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Keep checked in sync when accounts change.
  useEffect(() => {
    if (settings === null) return;
    const allIds = taskOwnerAccounts(
      accounts,
      calendarAccounts.filter((a) => a.status === "connected"),
    );
    // If accounts arrived after settings, recompute.
    if (accountChecked.size === 0 && allIds.length > 0) {
      if (settings.visibleAccounts === null) {
        setAccountChecked(new Set(allIds));
      } else {
        const visibleLower = new Set(
          settings.visibleAccounts.map((id) => id.toLowerCase()),
        );
        setAccountChecked(
          new Set(allIds.filter((id) => visibleLower.has(id.toLowerCase()))),
        );
      }
    }
  }, [accounts, calendarAccounts, settings, accountChecked.size]);

  const saveSettings = async (next: McpSettings) => {
    setActionError(null);
    setBusy("save");
    try {
      const saved = await mcpSaveSettings(next);
      setSettings(saved);
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const toggleEnabled = async (enabled: boolean) => {
    setActionError(null);
    setBusy("enabled");
    try {
      const saved = await mcpSetEnabled(enabled);
      setSettings(saved);
      try {
        setSetupInfo(await mcpSetupInfo());
      } catch {
        // Best-effort refresh for httpEndpoint.
      }
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const toggleHttpEnabled = async (httpEnabled: boolean) => {
    if (settings === null) return;
    setActionError(null);
    setBusy("http-enabled");
    try {
      const saved = await mcpSaveSettings({ ...settings, httpEnabled });
      setSettings(saved);
      setSetupInfo(await mcpSetupInfo().catch(() => setupInfo));
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const saveHttpPort = async () => {
    if (settings === null) return;
    const parsed = Number.parseInt(httpPortInput, 10);
    if (!Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
      setActionError("HTTP port must be between 1024 and 65535.");
      return;
    }
    setActionError(null);
    setBusy("http-port");
    try {
      const saved = await mcpSaveSettings({ ...settings, httpPort: parsed });
      setSettings(saved);
      setHttpPortInput(String(saved.httpPort));
      setSetupInfo(await mcpSetupInfo().catch(() => setupInfo));
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const toggleAccount = async (accountId: string, checked: boolean) => {
    if (settings === null) return;
    const nextChecked = new Set(accountChecked);
    if (checked) nextChecked.add(accountId);
    else nextChecked.delete(accountId);
    setAccountChecked(nextChecked);
    const allIds = taskOwnerAccounts(
      accounts,
      calendarAccounts.filter((a) => a.status === "connected"),
    );
    const visible = visibleAccountsForSave(nextChecked, allIds);
    setActionError(null);
    try {
      const saved = await mcpSaveSettings({ ...settings, visibleAccounts: visible });
      setSettings(saved);
    } catch (reason) {
      setActionError(errorMessage(reason));
      // Revert optimistic check on failure.
      setAccountChecked(accountChecked);
    }
  };

  const toggleData = async (
    key: "calendarEnabled" | "tasksEnabled" | "notesEnabled" | "contactsEnabled",
    value: boolean,
  ) => {
    if (settings === null) return;
    const next = { ...settings, [key]: value };
    await saveSettings(next);
  };

  const disconnect = async (clientName: string) => {
    setActionError(null);
    setBusy(`disconnect-${clientName}`);
    try {
      await mcpDisconnectClient(clientName);
      await refresh();
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const forget = async (clientName: string) => {
    setActionError(null);
    setBusy(`forget-${clientName}`);
    try {
      await mcpForgetClient(clientName);
      await refresh();
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const createToken = async () => {
    const label = tokenLabel.trim();
    if (!label) {
      setActionError("Give the token a label first.");
      return;
    }
    setActionError(null);
    setBusy("create-token");
    try {
      const created = await mcpCreateToken(label, tokenAccessLevel, null);
      // One-time reveal only: component state, never persisted.
      setCreatedToken(created);
      setTokenLabel("");
      await refresh();
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const revokeToken = async (id: string) => {
    setActionError(null);
    setBusy(`revoke-${id}`);
    setConfirmingRevokeId(null);
    try {
      await mcpRevokeToken(id);
      setCreatedToken((current) =>
        current?.token.id === id ? null : current,
      );
      await refresh();
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const testConnection = async () => {
    setActionError(null);
    setBusy("test");
    try {
      const result = await mcpTestConnection();
      setTestResult(result);
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const addToClaudeDesktop = async () => {
    setActionError(null);
    setBusy("claude-desktop");
    try {
      const result = await mcpAddToClaudeDesktop();
      setInstallResult(result);
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const installCli = async () => {
    setActionError(null);
    setBusy("install-cli");
    try {
      const result = await mcpInstallCli();
      setCliInstallResult(result);
      setSetupInfo((current) =>
        current
          ? {
              ...current,
              cliInstalledPath: result.linkPath,
              cliInPath: result.inPath,
            }
          : current,
      );
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  const copyText = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      window.setTimeout(() => setCopiedId((current) => (current === id ? null : current)), 1500);
    } catch (reason) {
      setActionError(errorMessage(reason));
    }
  };

  const copySkill = async () => {
    setActionError(null);
    setBusy("copy-skill");
    try {
      const text = await mcpGetSkill();
      await navigator.clipboard.writeText(text);
      setCopiedId("skill-md");
      window.setTimeout(() => setCopiedId((current) => (current === "skill-md" ? null : current)), 1500);
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  if (loadError && settings === null) {
    return (
      <section className="settings-section" aria-label="Connected Assistants">
        <h3>Connected Assistants</h3>
        <p className="form-error" role="alert">{loadError}</p>
        <button type="button" className="btn" onClick={() => void refresh()}>
          Retry
        </button>
      </section>
    );
  }

  const enabled = settings?.enabled ?? false;
  const accessLevel = settings?.accessLevel ?? "read_organize";
  const cliCommand = setupInfo?.cliInPath
    ? "threestrands"
    : quoteForShell(setupInfo?.executablePath ?? "threestrands");
  const skillInstallCommand = `${cliCommand} skill install`;
  const snippets = setupInfo ? setupSnippets(setupInfo.executablePath) : [];
  const createdTokenSnippet = createdToken
    ? `THREESTRANDS_MCP_TOKEN=${createdToken.rawToken} ${quoteForShell(setupInfo?.executablePath ?? "threestrands")} mcp`
    : null;
  const createdCliSnippet = createdToken
    ? `export THREESTRANDS_MCP_TOKEN=${createdToken.rawToken}\n${cliCommand} status`
    : null;
  const taskOwners = taskOwnerAccounts(
    accounts,
    calendarAccounts.filter((a) => a.status === "connected"),
  );
  const mailOwnerLower = new Set(accounts.map((a) => a.email.toLowerCase()));

  const activeSnippet = snippets.find((item) => item.id === selectedClient) ?? null;

  const renderErrors = () => (
    <>
      {actionError ? (
        <p className="form-error" role="alert">{actionError}</p>
      ) : null}
      {loadError ? (
        <p className="form-error" role="alert">{loadError}</p>
      ) : null}
    </>
  );

  if (page === "access") {
    return (
      <section className="settings-section" aria-label="Access & Permissions">
        <h3>Local Access</h3>

        <div className="settings-toggle-list">
          <label className="settings-switch settings-toggle">
            <span className="settings-toggle-text">
              <span className="settings-toggle-label" id="mcp-enable-label">
                Allow AI assistants on this computer to use ThreeStrands
              </span>
              <span className="settings-toggle-description" id="mcp-enable-hint">
                Off by default. Sends always ask for approval in ThreeStrands.
              </span>
            </span>
            <input
              type="checkbox"
              aria-labelledby="mcp-enable-label"
              aria-describedby="mcp-enable-hint mcp-enable-trust-hint"
              checked={enabled}
              disabled={busy !== null && busy !== "enabled"}
              onChange={(event) => void toggleEnabled(event.target.checked)}
            />
          </label>
        </div>
        <span className="settings-hint" id="mcp-enable-trust-hint">
          Client names are whatever the assistant claims, so the name can be faked. The listener keeps other users out, but any program running as you can already read the local mail cache.
        </span>
        {renderErrors()}

        <h3 id="mcp-access-heading">Access Level</h3>
        <p className="settings-hint" id="mcp-access-hint">
          Choose what assistants may do. New sessions use the updated level.
        </p>
        <div className="settings-radio-list" role="radiogroup" aria-labelledby="mcp-access-heading" aria-describedby="mcp-access-hint">
          {ACCESS_LEVELS.map((level) => (
            <label key={level.value} className="settings-radio-option">
              <input
                type="radio"
                name="mcp-access-level"
                value={level.value}
                aria-labelledby={`mcp-access-${level.value}-label`}
                aria-describedby={`mcp-access-${level.value}-hint`}
                checked={accessLevel === level.value}
                disabled={!enabled || busy !== null}
                onChange={() => settings && void saveSettings({ ...settings, accessLevel: level.value })}
              />
              <span id={`mcp-access-${level.value}-label`}>{level.label}</span>
              <span className="settings-hint" id={`mcp-access-${level.value}-hint`}>
                {level.description}
              </span>
            </label>
          ))}
        </div>
        <p className="sr-only" aria-live="polite">
          Current level: {accessLevelLabel(accessLevel)}
        </p>

        <h3>Accounts</h3>
        <p className="settings-hint" id="mcp-accounts-hint">
          Which accounts assistants can see. Checking every account stores “all visible” so new accounts start visible; unchecking any account hides the rest, including new ones. Calendar accounts listed as tasks only give access only to their tasks.
        </p>
        <div className="mcp-accounts-list" aria-describedby="mcp-accounts-hint">
          {taskOwners.length === 0 ? (
            <p className="settings-hint">No accounts are connected.</p>
          ) : (
            taskOwners.map((id) => {
              const account = accounts.find((a) => a.email === id);
              const calendarOnly = !mailOwnerLower.has(id.toLowerCase());
              const label = account?.nickname?.trim() || account?.displayName?.trim() || id;
              const checked = accountChecked.has(id);
              return (
                <label key={id} className="settings-checkbox">
                  <input
                    type="checkbox"
                    aria-label={calendarOnly ? `${id} (tasks only)` : `${label} (${id})`}
                    aria-describedby="mcp-accounts-hint"
                    checked={checked}
                    disabled={!enabled || busy !== null}
                    onChange={(event) => void toggleAccount(id, event.target.checked)}
                  />
                  {calendarOnly ? (
                    <span>{id} <span className="settings-hint">(tasks only)</span></span>
                  ) : (
                    <span>{label} <span className="settings-hint">({id})</span></span>
                  )}
                </label>
              );
            })
          )}
        </div>

        <h3>What Assistants Can See</h3>
        <div className="settings-toggle-list">
          <label className="settings-switch settings-toggle">
            <span className="settings-toggle-text">
              <span className="settings-toggle-label" id="mcp-calendar-label">Calendar</span>
            </span>
            <input
              type="checkbox"
              aria-labelledby="mcp-calendar-label"
              aria-describedby="mcp-toggles-hint"
              checked={settings?.calendarEnabled ?? true}
              disabled={!enabled || busy !== null}
              onChange={(event) => void toggleData("calendarEnabled", event.target.checked)}
            />
          </label>
          <label className="settings-switch settings-toggle">
            <span className="settings-toggle-text">
              <span className="settings-toggle-label" id="mcp-tasks-label">Tasks</span>
            </span>
            <input
              type="checkbox"
              aria-labelledby="mcp-tasks-label"
              aria-describedby="mcp-toggles-hint"
              checked={settings?.tasksEnabled ?? true}
              disabled={!enabled || busy !== null}
              onChange={(event) => void toggleData("tasksEnabled", event.target.checked)}
            />
          </label>
          <label className="settings-switch settings-toggle">
            <span className="settings-toggle-text">
              <span className="settings-toggle-label" id="mcp-notes-label">Notes</span>
            </span>
            <input
              type="checkbox"
              aria-labelledby="mcp-notes-label"
              aria-describedby="mcp-toggles-hint"
              checked={settings?.notesEnabled ?? true}
              disabled={!enabled || busy !== null}
              onChange={(event) => void toggleData("notesEnabled", event.target.checked)}
            />
          </label>
          <label className="settings-switch settings-toggle">
            <span className="settings-toggle-text">
              <span className="settings-toggle-label" id="mcp-contacts-label">Contacts</span>
            </span>
            <input
              type="checkbox"
              aria-labelledby="mcp-contacts-label"
              aria-describedby="mcp-toggles-hint"
              checked={settings?.contactsEnabled ?? true}
              disabled={!enabled || busy !== null}
              onChange={(event) => void toggleData("contactsEnabled", event.target.checked)}
            />
          </label>
        </div>
        <span className="settings-hint" id="mcp-toggles-hint">
          Notes marked Exclude from AI are never returned, whatever this toggle says.
        </span>
      </section>
    );
  }

  if (page === "setup") {
    return (
      <section className="settings-section" aria-label="Client Setup & Remote">
        <h3>Set Up a Client</h3>
        <p className="settings-hint" id="mcp-setup-hint">
          Choose an assistant to copy its setup. ThreeStrands does not edit other apps’ files.
        </p>
        {renderErrors()}

        {setupInfo === null ? (
          <p className="settings-hint">Loading setup instructions…</p>
        ) : (
          <>
            <label className="settings-field settings-field-row">
              <span id="mcp-client-picker-label">Assistant Client</span>
              <select
                aria-labelledby="mcp-client-picker-label"
                value={selectedClient}
                onChange={(event) => setSelectedClient(event.target.value as ClientSetupId)}
              >
                {CLIENT_OPTIONS.map((option) => (
                  <option key={option.id} value={option.id}>
                    {option.label}
                  </option>
                ))}
              </select>
            </label>

            {selectedClient === "claude-desktop" ? (
              <>
                {setupInfo.claudeDesktopInstalled ? (
                  <div className="mcp-action-row">
                    <button
                      type="button"
                      className="btn"
                      aria-label="Add to Claude Desktop"
                      aria-describedby="mcp-claude-desktop-hint"
                      disabled={busy !== null}
                      onClick={() => void addToClaudeDesktop()}
                    >
                      {busy === "claude-desktop" ? "Opening…" : "Add to Claude Desktop"}
                    </button>
                    <span className="settings-hint" id="mcp-claude-desktop-hint">
                      Builds a three-strands.mcpb bundle and opens it in Claude Desktop.
                    </span>
                  </div>
                ) : (
                  <p className="settings-hint">Claude Desktop isn&apos;t installed on this computer — copy the Claude Desktop configuration below instead.</p>
                )}
                {installResult !== null ? (
                  <div role="status" className="settings-hint">
                    {installResult.installed && installResult.opened ? (
                      <>Opened in Claude Desktop. Use its install prompt to add ThreeStrands.</>
                    ) : (
                      <>Claude Desktop isn&apos;t installed. Copy the Claude Desktop configuration below instead.</>
                    )}
                  </div>
                ) : null}
              </>
            ) : null}

            {activeSnippet ? (
              <div className="settings-item" aria-describedby="mcp-setup-hint">
                <div className="settings-item-control">
                  <span className="settings-hint" id={`mcp-copy-${activeSnippet.id}-hint`}>{activeSnippet.hint}</span>
                  <div className="mcp-actions">
                    <button
                      type="button"
                      className="btn btn-sm"
                      aria-label={activeSnippet.copyLabel}
                      aria-describedby={`mcp-copy-${activeSnippet.id}-hint`}
                      onClick={() => void copyText(activeSnippet.id, activeSnippet.text)}
                    >
                      {copiedId === activeSnippet.id ? (
                        <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                      ) : (
                        <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy</>
                      )}
                    </button>
                  </div>
                </div>
                <pre className="settings-code-block">
                  <code>{activeSnippet.text}</code>
                </pre>
              </div>
            ) : null}

            {selectedClient === "remote-http" ? (
              <div className="settings-item">
                <label className="settings-switch">
                  <span id="mcp-http-enable-label">
                    Enable local Streamable HTTP MCP listener (127.0.0.1 only)
                  </span>
                  <input
                    type="checkbox"
                    aria-labelledby="mcp-http-enable-label"
                    aria-describedby="mcp-http-hint"
                    checked={settings?.httpEnabled ?? false}
                    disabled={!enabled || busy !== null}
                    onChange={(event) => void toggleHttpEnabled(event.target.checked)}
                  />
                </label>
                <p className="settings-hint" id="mcp-http-hint">
                  Loopback endpoint for remote assistants such as Grok Bot behind your own HTTPS tunnel. Requires a revocable Access Token from <strong>Tokens &amp; Activity</strong> via <code>Authorization: Bearer &lt;token&gt;</code>. See Help for tunnel steps.
                </p>
                <form
                  className="mcp-form"
                  onSubmit={(event) => {
                    event.preventDefault();
                    void saveHttpPort();
                  }}
                >
                  <div className="settings-field-row">
                    <label htmlFor="mcp-http-port-input">Port</label>
                    <div className="mcp-port-controls">
                      <input
                        id="mcp-http-port-input"
                        type="number"
                        min={1024}
                        max={65535}
                        value={httpPortInput}
                        aria-describedby="mcp-http-hint"
                        disabled={!enabled || busy !== null}
                        onChange={(event) => setHttpPortInput(event.target.value)}
                      />
                      <button
                        type="submit"
                        className="btn"
                        disabled={!enabled || busy !== null}
                        aria-describedby="mcp-http-hint"
                      >
                        {busy === "http-port" ? "Saving…" : "Save Port"}
                      </button>
                    </div>
                  </div>
                </form>
                {settings?.httpEnabled ? (
                  <div className="settings-item">
                    <div className="settings-item-control">
                      <span><strong>Endpoint URL</strong></span>
                      <div className="mcp-actions">
                        <button
                          type="button"
                          className="btn btn-sm"
                          aria-label="Copy HTTP Endpoint URL"
                          onClick={() =>
                            void copyText(
                              "http-endpoint",
                              setupInfo.httpEndpoint ?? `http://127.0.0.1:${settings.httpPort}/mcp`,
                            )
                          }
                        >
                          {copiedId === "http-endpoint" ? (
                            <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                          ) : (
                            <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy URL</>
                          )}
                        </button>
                      </div>
                    </div>
                    <pre className="settings-code-block">
                      <code>{setupInfo.httpEndpoint ?? `http://127.0.0.1:${settings.httpPort}/mcp`}</code>
                    </pre>
                  </div>
                ) : null}
              </div>
            ) : null}

            <h3>Command Line &amp; Agent Skill</h3>
            {setupInfo.canInstallCli ? (
              <>
                <div className="mcp-action-row">
                  <button
                    type="button"
                    className="btn"
                    aria-label={setupInfo.cliInstalledPath ? "Reinstall CLI Command" : "Install CLI Command"}
                    aria-describedby="mcp-install-cli-hint"
                    disabled={busy !== null}
                    onClick={() => void installCli()}
                  >
                    {busy === "install-cli"
                      ? "Installing…"
                      : setupInfo.cliInstalledPath
                        ? "Reinstall CLI Command"
                        : "Install CLI Command"}
                  </button>
                  <span className="settings-hint" id="mcp-install-cli-hint">
                    {setupInfo.cliInstalledPath
                      ? setupInfo.cliInPath
                        ? `Linked at ${setupInfo.cliInstalledPath} and available on your PATH.`
                        : `Linked at ${setupInfo.cliInstalledPath}. Add ~/.local/bin to your PATH to run threestrands directly.`
                      : "Symlinks threestrands into ~/.local/bin/threestrands with no admin prompt."}
                  </span>
                </div>
                {cliInstallResult !== null ? (
                  <div role="status" className="settings-hint">
                    <p>
                      {cliInstallResult.alreadyInstalled ? "Already installed" : "Installed"}{" "}
                      <code>{cliInstallResult.linkPath}</code>.
                    </p>
                    {!cliInstallResult.inPath && cliInstallResult.pathExportHint ? (
                      <div className="mcp-actions">
                        <code>{cliInstallResult.pathExportHint}</code>
                        <button
                          type="button"
                          className="btn btn-sm"
                          aria-label="Copy PATH Export Command"
                          onClick={() =>
                            void copyText("cli-path-hint", cliInstallResult.pathExportHint ?? "")
                          }
                        >
                          {copiedId === "cli-path-hint" ? (
                            <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                          ) : (
                            <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy</>
                          )}
                        </button>
                      </div>
                    ) : null}
                  </div>
                ) : null}
              </>
            ) : null}

            <div className="settings-item">
              <div className="settings-item-control">
                <span><strong>Agent Skill (SKILL.md)</strong></span>
                <div className="mcp-actions">
                  <button
                    type="button"
                    className="btn btn-sm"
                    aria-label="Copy Skill Install Command"
                    aria-describedby="mcp-skill-hint"
                    onClick={() => void copyText("skill-install", skillInstallCommand)}
                  >
                    {copiedId === "skill-install" ? (
                      <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                    ) : (
                      <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy Command</>
                    )}
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    aria-label="Copy SKILL.md"
                    aria-describedby="mcp-skill-hint"
                    disabled={busy !== null}
                    onClick={() => void copySkill()}
                  >
                    {copiedId === "skill-md" ? (
                      <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                    ) : (
                      <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy SKILL.md</>
                    )}
                  </button>
                </div>
              </div>
              <span className="settings-hint" id="mcp-skill-hint">
                Guides agents on ThreeStrands workflows and safety rules. See Help for target folders.
              </span>
              <pre className="settings-code-block">
                <code>{skillInstallCommand}</code>
              </pre>
            </div>

            <details className="settings-disclosure">
              <summary>Connection Details &amp; Diagnostics</summary>
              <div className="settings-disclosure-body">
                <p className="settings-hint">
                  Executable: <code>{setupInfo.executablePath}</code>
                </p>
                {setupInfo.isWindows && setupInfo.pipeName ? (
                  <p className="settings-hint">Diagnostics pipe: <code>{setupInfo.pipeName}</code></p>
                ) : setupInfo.socketPath ? (
                  <p className="settings-hint">Socket: <code>{setupInfo.socketPath}</code></p>
                ) : null}
                <div className="mcp-action-row">
                  <button
                    type="button"
                    className="btn"
                    aria-label="Test Connection"
                    aria-describedby="mcp-test-hint"
                    disabled={busy !== null}
                    onClick={() => void testConnection()}
                  >
                    {busy === "test" ? "Testing…" : "Test Connection"}
                  </button>
                  <span className="settings-hint" id="mcp-test-hint">
                    Last session seen, if any.
                  </span>
                </div>
                {testResult !== null ? (
                  <div role="status" className="settings-hint">
                    {testResult.enabled ? (
                      testResult.lastSeenClient ? (
                        <>Connected Assistants is on. Last seen {testResult.lastSeenClient.name} at {formatTimestamp(testResult.lastSeenClient.lastSeenAt)}.</>
                      ) : (
                        <>Connected Assistants is on. No assistants have connected yet.</>
                      )
                    ) : (
                      <>Connected Assistants is off. Turn it on in Access &amp; Permissions, then test again.</>
                    )}
                  </div>
                ) : null}
              </div>
            </details>
          </>
        )}
      </section>
    );
  }

  return (
    <section className="settings-section" aria-label="Tokens & Activity">
      <h3>Access Tokens</h3>
      <p className="settings-hint" id="mcp-tokens-hint">
        A token lets a headless assistant connect without asking each time. Tokens are capped at Read Only or Read and Organize — they can never send mail — and the secret is shown only once, here. Revoking a token stops it immediately, including any live session using it.
      </p>
      {renderErrors()}
      {createdToken && createdTokenSnippet ? (
        <div className="settings-item" role="status">
          <p>
            <strong>Copy this token now.</strong> It will not be shown again.
          </p>
          <pre className="settings-code-block">
            <code>{createdToken.rawToken}</code>
          </pre>
          <p className="settings-hint">Env snippet for the <code>mcp</code> bridge:</p>
          <pre className="settings-code-block">
            <code>{createdTokenSnippet}</code>
          </pre>
          <div className="mcp-actions">
            <button
              type="button"
              className="btn btn-sm"
              aria-label="Copy Token Env Snippet"
              onClick={() => void copyText("created-token", createdTokenSnippet)}
            >
              {copiedId === "created-token" ? (
                <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
              ) : (
                <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy</>
              )}
            </button>
          </div>
          {createdCliSnippet ? (
            <>
              <p className="settings-hint">Or test it with the CLI:</p>
              <pre className="settings-code-block">
                <code>{createdCliSnippet}</code>
              </pre>
              <div className="mcp-actions">
                <button
                  type="button"
                  className="btn btn-sm"
                  aria-label="Copy CLI Env Snippet"
                  onClick={() => void copyText("created-token-cli", createdCliSnippet)}
                >
                  {copiedId === "created-token-cli" ? (
                    <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                  ) : (
                    <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy CLI</>
                  )}
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => setCreatedToken(null)}
                >
                  Dismiss
                </button>
              </div>
            </>
          ) : (
            <div className="mcp-actions">
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => setCreatedToken(null)}
              >
                Dismiss
              </button>
            </div>
          )}
        </div>
      ) : null}
      <form
        className="mcp-form"
        onSubmit={(event) => {
          event.preventDefault();
          void createToken();
        }}
      >
        <label className="settings-field settings-field-row">
          <span id="mcp-token-label-text">Token Label</span>
          <input
            type="text"
            value={tokenLabel}
            aria-labelledby="mcp-token-label-text"
            aria-describedby="mcp-tokens-hint"
            placeholder="Headless laptop"
            disabled={busy !== null}
            onChange={(event) => setTokenLabel(event.target.value)}
          />
        </label>
        <label className="settings-field settings-field-row">
          <span id="mcp-token-access-text">Access Level</span>
          <select
            value={tokenAccessLevel}
            aria-labelledby="mcp-token-access-text"
            aria-describedby="mcp-tokens-hint"
            disabled={busy !== null}
            onChange={(event) =>
              setTokenAccessLevel(event.target.value as McpTokenAccessLevel)
            }
          >
            {TOKEN_ACCESS_LEVEL_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>
        <div className="settings-field-detail">
          <button
            type="submit"
            className="btn btn-primary"
            disabled={busy !== null || tokenLabel.trim() === ""}
            aria-describedby="mcp-tokens-hint"
          >
            {busy === "create-token" ? "Creating…" : "Create Token"}
          </button>
        </div>
      </form>
      {tokens.length === 0 ? (
        <p className="settings-hint">No access tokens yet.</p>
      ) : (
        <ul className="mcp-entity-list" aria-describedby="mcp-tokens-hint">
          {tokens.map((token) => {
            const status = token.revokedAt ? "Revoked" : "Active";
            return (
              <li key={token.id} className="mcp-entity-row">
                <div className="settings-item-control">
                  <span className="mcp-entity-title">
                    <strong>{token.label}</strong>
                    <span className="settings-hint" aria-hidden="true">·</span>
                    <span className="settings-hint">
                      {accessLevelLabel(token.accessLevel)}
                    </span>
                  </span>
                  {token.revokedAt === null && confirmingRevokeId !== token.id ? (
                    <button
                      type="button"
                      className="btn btn-sm"
                      aria-label={`Revoke ${token.label}`}
                      aria-describedby="mcp-tokens-hint"
                      disabled={busy !== null}
                      onClick={() => setConfirmingRevokeId(token.id)}
                    >
                      Revoke
                    </button>
                  ) : null}
                </div>
                <span className="settings-hint">
                  {status} · Created {formatTimestamp(token.createdAt)}
                  {token.lastUsedAt
                    ? ` · Last used ${formatTimestamp(token.lastUsedAt)}`
                    : " · Not used yet"}
                  {token.revokedAt
                    ? ` · Revoked ${formatTimestamp(token.revokedAt)}`
                    : ""}
                </span>
                {confirmingRevokeId === token.id ? (
                  <InlineConfirm
                    ariaLabel={`Revoke ${token.label} confirmation`}
                    title={<>Revoke {token.label}?</>}
                    cancelLabel="Cancel"
                    onCancel={() => setConfirmingRevokeId(null)}
                    disabled={busy === `revoke-${token.id}`}
                    focusCancel
                    actions={[
                      {
                        label: "Revoke Token",
                        className: "btn-danger",
                        onClick: () => void revokeToken(token.id),
                      },
                    ]}
                  >
                    It stops working immediately, including any live session using
                    it.
                  </InlineConfirm>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}

      <h3>Connected Clients</h3>
      <p className="settings-hint" id="mcp-clients-hint">
        Client names are only labels: an approval applies only to that live connection, and you are asked again on every new connection. Don’t Allow saves a denial until you choose Forget.
      </p>
      {clients.length === 0 ? (
        <p className="settings-hint">No assistants have connected yet.</p>
      ) : (
        <ul className="mcp-entity-list" aria-describedby="mcp-clients-hint">
          {clients.map((client) => (
            <li key={client.name} className="mcp-entity-row">
              <div className="settings-item-control">
                <span className="mcp-entity-title">
                  <strong>{client.name}</strong>
                  <span className="settings-hint" aria-hidden="true">·</span>
                  <span className="settings-hint">
                    {client.decision === "denied" ? "Denied" : "Asks each connection"}
                  </span>
                </span>
                <div className="mcp-actions">
                  <button
                    type="button"
                    className="btn btn-sm"
                    aria-label={`Disconnect ${client.name}`}
                    aria-describedby={`mcp-disconnect-${client.name.replace(/\W+/g, "-")}-hint`}
                    disabled={busy !== null}
                    onClick={() => void disconnect(client.name)}
                  >
                    {busy === `disconnect-${client.name}` ? "Disconnecting…" : "Disconnect"}
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    aria-label={`Forget ${client.name}`}
                    aria-describedby={`mcp-forget-${client.name.replace(/\W+/g, "-")}-hint`}
                    disabled={busy !== null}
                    onClick={() => void forget(client.name)}
                  >
                    {busy === `forget-${client.name}` ? "Forgetting…" : "Forget"}
                  </button>
                </div>
              </div>
              <span className="settings-hint">
                First seen {formatTimestamp(client.firstSeenAt)} · Last seen {formatTimestamp(client.lastSeenAt)}
                <span id={`mcp-disconnect-${client.name.replace(/\W+/g, "-")}-hint`} hidden>
                  Closes {client.name}’s live sessions now. The next connection asks for approval again.
                </span>
                <span id={`mcp-forget-${client.name.replace(/\W+/g, "-")}-hint`} hidden>
                  Removes {client.name}’s record and any saved denial, so the next connection asks again.
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}

      <h3>Recent Activity</h3>
      {activity.length === 0 ? (
        <p className="settings-hint">No assistant activity yet.</p>
      ) : (
        <ul className="mcp-entity-list">
          {activity.slice(0, 20).map((row, index) => (
            <li key={`${row.at}-${row.sessionId}-${row.toolName}-${index}`} className="mcp-entity-row">
              <div className="settings-item-control">
                <span className="mcp-entity-title">
                  <strong>{row.toolName}</strong>
                  <span className="settings-hint" aria-hidden="true">·</span>
                  <span className="settings-hint">by {row.clientName} · {row.outcome}</span>
                </span>
                <span className="settings-hint">{formatTimestamp(row.at)}</span>
              </div>
              <span className="settings-hint">
                {row.accountId ? `Account ${row.accountId} · ` : ""}
                {row.threadId ? `Thread ${row.threadId} · ` : ""}
                {row.draftId ? `Draft ${row.draftId} · ` : ""}
                {row.taskId ? `Task ${row.taskId} · ` : ""}
                {row.resultCount !== null && row.resultCount !== undefined ? `${row.resultCount} result${row.resultCount === 1 ? "" : "s"} · ` : ""}
                Session {row.sessionId.slice(0, 8)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
