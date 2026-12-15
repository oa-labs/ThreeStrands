import { useCallback, useEffect, useState } from "react";
import { Copy, Check } from "lucide-react";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import type { Account, CalendarAccount } from "./domain";
import { taskOwnerAccounts } from "./taskAccounts";
import {
  ACCESS_LEVELS,
  accessLevelLabel,
  mcpAddToClaudeDesktop,
  mcpDisconnectClient,
  mcpForgetClient,
  mcpGetSettings,
  mcpListActivity,
  mcpListClients,
  mcpSaveSettings,
  mcpSetEnabled,
  mcpSetupInfo,
  mcpTestConnection,
  visibleAccountsForSave,
  type McpActivityRow,
  type McpClaudeDesktopInstall,
  type McpClient,
  type McpSettings,
  type McpSetupInfo,
  type McpTestConnection,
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

function setupSnippets(executablePath: string) {
  const exe = quoteForShell(executablePath);
  const launch = `${exe} mcp --launch`;
  return [
    {
      id: "claude-desktop",
      title: "Claude Desktop",
      hint: "Creates a three-strands.mcpb bundle that uses the installed path with --launch.",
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

export function ConnectedAssistantsSettings({
  accounts,
  calendarAccounts = [],
}: {
  accounts: Account[];
  calendarAccounts?: CalendarAccount[];
}) {
  const [settings, setSettings] = useState<McpSettings | null>(null);
  const [clients, setClients] = useState<McpClient[]>([]);
  const [activity, setActivity] = useState<McpActivityRow[]>([]);
  const [setupInfo, setSetupInfo] = useState<McpSetupInfo | null>(null);
  const [testResult, setTestResult] = useState<McpTestConnection | null>(null);
  const [installResult, setInstallResult] = useState<McpClaudeDesktopInstall | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [accountChecked, setAccountChecked] = useState<Set<string>>(new Set());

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

  const copyText = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      window.setTimeout(() => setCopiedId((current) => (current === id ? null : current)), 1500);
    } catch (reason) {
      setActionError(errorMessage(reason));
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
  const snippets = setupInfo ? setupSnippets(setupInfo.executablePath) : [];
  const taskOwners = taskOwnerAccounts(
    accounts,
    calendarAccounts.filter((a) => a.status === "connected"),
  );
  const mailOwnerLower = new Set(accounts.map((a) => a.email.toLowerCase()));

  return (
    <section className="settings-section" aria-label="Connected Assistants">
      <h3>Allow Assistants on This Computer</h3>

      <label className="settings-switch">
        <span id="mcp-enable-label">Allow AI assistants on this computer to use ThreeStrands</span>
        <input
          type="checkbox"
          aria-labelledby="mcp-enable-label"
          aria-describedby="mcp-enable-hint mcp-enable-trust-hint"
          checked={enabled}
          disabled={busy !== null && busy !== "enabled"}
          onChange={(event) => void toggleEnabled(event.target.checked)}
        />
      </label>
      <span className="settings-hint" id="mcp-enable-hint">
        Off by default. Turning it on starts a local listener that only your user can reach. Assistants can search and read mail and prepare drafts, but sends always ask you in ThreeStrands.
      </span>
      <span className="settings-hint" id="mcp-enable-trust-hint">
        Client names are whatever the assistant claims, so the name can be faked. The listener keeps other users out, but any program running as you can already read the local mail cache. This control makes access visible and revocable; it is not a defense against malware running as you.
      </span>
      {actionError ? (
        <p className="form-error" role="alert">{actionError}</p>
      ) : null}
      {loadError ? (
        <p className="form-error" role="alert">{loadError}</p>
      ) : null}

      <h3 id="mcp-access-heading">Access Level</h3>
      <p className="settings-hint" id="mcp-access-hint">
        Choose what assistants may do. You can change this any time; new sessions use the new level.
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
      <p className="settings-hint" aria-live="polite">
        Current level: {accessLevelLabel(accessLevel)}
      </p>

      <h3>Accounts</h3>
      <p className="settings-hint" id="mcp-accounts-hint">
        Which accounts assistants can see. Mail accounts give mail and task access; a calendar account listed as tasks only gives access only to tasks owned by that calendar account. Checking every account stores “all visible” so new accounts start visible. Unchecking any account hides the rest, including new ones.
      </p>
      <div aria-describedby="mcp-accounts-hint">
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
      <label className="settings-switch">
        <span id="mcp-calendar-label">Calendar</span>
        <input
          type="checkbox"
          aria-labelledby="mcp-calendar-label"
          aria-describedby="mcp-toggles-hint"
          checked={settings?.calendarEnabled ?? true}
          disabled={!enabled || busy !== null}
          onChange={(event) => void toggleData("calendarEnabled", event.target.checked)}
        />
      </label>
      <label className="settings-switch">
        <span id="mcp-tasks-label">Tasks</span>
        <input
          type="checkbox"
          aria-labelledby="mcp-tasks-label"
          aria-describedby="mcp-toggles-hint"
          checked={settings?.tasksEnabled ?? true}
          disabled={!enabled || busy !== null}
          onChange={(event) => void toggleData("tasksEnabled", event.target.checked)}
        />
      </label>
      <label className="settings-switch">
        <span id="mcp-notes-label">Notes</span>
        <input
          type="checkbox"
          aria-labelledby="mcp-notes-label"
          aria-describedby="mcp-toggles-hint"
          checked={settings?.notesEnabled ?? true}
          disabled={!enabled || busy !== null}
          onChange={(event) => void toggleData("notesEnabled", event.target.checked)}
        />
      </label>
      <label className="settings-switch">
        <span id="mcp-contacts-label">Contacts</span>
        <input
          type="checkbox"
          aria-labelledby="mcp-contacts-label"
          aria-describedby="mcp-toggles-hint"
          checked={settings?.contactsEnabled ?? true}
          disabled={!enabled || busy !== null}
          onChange={(event) => void toggleData("contactsEnabled", event.target.checked)}
        />
      </label>
      <span className="settings-hint" id="mcp-toggles-hint">
        Notes marked Exclude from AI are never returned, whatever this toggle says.
      </span>

      <h3>Connected Clients</h3>
      <p className="settings-hint" id="mcp-clients-hint">
        Client names are only labels for display and the audit log: any program can claim a name, so an approval applies only to that live connection. You will be asked again on every new connection, even with the same name and after Disconnect. Don’t Allow also saves a denial for the name until you choose Forget. Disconnect closes its live sessions now; Forget removes the record and any saved denial.
      </p>
      {clients.length === 0 ? (
        <p className="settings-hint">No assistants have connected yet.</p>
      ) : (
        <div aria-describedby="mcp-clients-hint">
          {clients.map((client) => (
            <div key={client.name} className="settings-item">
              <div className="settings-item-control">
                <span>
                  <strong>{client.name}</strong>{" "}
                  <span className="settings-hint">
                    {client.decision === "denied" ? "Denied" : "Asks each connection"}
                  </span>
                </span>
                <div className="settings-row">
                  <button
                    type="button"
                    className="btn"
                    aria-label={`Disconnect ${client.name}`}
                    aria-describedby={`mcp-disconnect-${client.name.replace(/\W+/g, "-")}-hint`}
                    disabled={busy !== null}
                    onClick={() => void disconnect(client.name)}
                  >
                    {busy === `disconnect-${client.name}` ? "Disconnecting…" : "Disconnect"}
                  </button>
                  <button
                    type="button"
                    className="btn"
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
            </div>
          ))}
        </div>
      )}

      <h3>Recent Activity</h3>
      {activity.length === 0 ? (
        <p className="settings-hint">No assistant activity yet.</p>
      ) : (
        <div>
          {activity.slice(0, 20).map((row, index) => (
            <div key={`${row.at}-${row.sessionId}-${row.toolName}-${index}`} className="settings-item">
              <div className="settings-item-control">
                <span>
                  <strong>{row.toolName}</strong>{" "}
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
            </div>
          ))}
        </div>
      )}

      <h3>Set Up a Client</h3>
      <p className="settings-hint" id="mcp-setup-hint">
        Copy a configuration that points the assistant at this app’s installed executable with `mcp --launch`. The app does not edit other apps’ files.
      </p>
      {setupInfo === null ? (
        <p className="settings-hint">Loading setup instructions…</p>
      ) : (
        <>
          <p className="settings-hint" aria-describedby="mcp-setup-hint">
            Executable: <code>{setupInfo.executablePath}</code>
          </p>
          {setupInfo.isWindows && setupInfo.pipeName ? (
            <p className="settings-hint">Diagnostics pipe: <code>{setupInfo.pipeName}</code></p>
          ) : setupInfo.socketPath ? (
            <p className="settings-hint">Socket: <code>{setupInfo.socketPath}</code></p>
          ) : null}
          {setupInfo.claudeDesktopInstalled ? (
            <div className="settings-field settings-field-inline">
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
                Builds a three-strands.mcpb bundle for this installation and opens it in Claude Desktop, which shows its install prompt. The temporary file is removed after opening.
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
          <div aria-describedby="mcp-setup-hint">
            {snippets.map((snippet) => (
              <div key={snippet.id} className="settings-item">
                <div className="settings-item-control">
                  <span><strong>{snippet.title}</strong></span>
                  <div className="settings-row">
                    <button
                      type="button"
                      className="btn"
                      aria-label={snippet.copyLabel}
                      aria-describedby={`mcp-copy-${snippet.id}-hint`}
                      onClick={() => void copyText(snippet.id, snippet.text)}
                    >
                      {copiedId === snippet.id ? (
                        <><Check size={ICON_SIZE.sm} aria-hidden="true" /> Copied</>
                      ) : (
                        <><Copy size={ICON_SIZE.sm} aria-hidden="true" /> Copy</>
                      )}
                    </button>
                  </div>
                </div>
                <span className="settings-hint" id={`mcp-copy-${snippet.id}-hint`}>{snippet.hint}</span>
                <pre className="settings-copy-details">
                  <code>{snippet.text}</code>
                </pre>
              </div>
            ))}
          </div>
        </>
      )}

      <div className="settings-field settings-field-inline">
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
            <>Connected Assistants is off. Turn it on above, then test again.</>
          )}
        </div>
      ) : null}
    </section>
  );
}
