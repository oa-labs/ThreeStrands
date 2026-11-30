import { CircleAlert } from "lucide-react";
import { useId, useState } from "react";
import type { GoogleOAuthClientSummary, ParsedGoogleOAuthFile } from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";

export function GoogleOAuthClientsSection({
  clients,
  onPickFile,
  onStageOrgCode,
  onSaveStaged,
  onCancelStaged,
  onRename,
  onDelete,
  onExportOrgCode,
}: {
  clients: GoogleOAuthClientSummary[];
  onPickFile(): Promise<ParsedGoogleOAuthFile | null>;
  onStageOrgCode(code: string): Promise<ParsedGoogleOAuthFile>;
  onSaveStaged(displayName: string): Promise<GoogleOAuthClientSummary>;
  onCancelStaged(): Promise<void>;
  onRename(clientId: string, displayName: string): Promise<GoogleOAuthClientSummary>;
  onDelete(clientId: string): Promise<void>;
  onExportOrgCode(clientId: string, orgName?: string): Promise<string>;
}) {
  const [staged, setStaged] = useState<ParsedGoogleOAuthFile | null>(null);
  const [stagedName, setStagedName] = useState("");
  const [importingOrgCode, setImportingOrgCode] = useState(false);
  const [orgCodeInput, setOrgCodeInput] = useState("");
  const [orgCodeRevealed, setOrgCodeRevealed] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [exportedFor, setExportedFor] = useState<{ clientId: string; code: string } | null>(null);
  const [exportRevealed, setExportRevealed] = useState(false);
  const [exportCopied, setExportCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const orgCodeFieldId = useId();
  const orgCodeHintId = useId();

  const handleImport = async () => {
    setError(null);
    setBusy(true);
    try {
      const parsed = await onPickFile();
      if (parsed) {
        setImportingOrgCode(false);
        setStaged(parsed);
        setStagedName(parsed.suggestedName);
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleStageOrgCode = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!orgCodeInput.trim()) return;
    setError(null);
    setBusy(true);
    try {
      const parsed = await onStageOrgCode(orgCodeInput);
      setImportingOrgCode(false);
      setOrgCodeInput("");
      setOrgCodeRevealed(false);
      setStaged(parsed);
      setStagedName(parsed.suggestedName);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveStaged = async (event: React.FormEvent) => {
    event.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await onSaveStaged(stagedName);
      setStaged(null);
      setStagedName("");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleCancelStaged = async () => {
    setError(null);
    setStaged(null);
    setStagedName("");
    try {
      await onCancelStaged();
    } catch {
      // Best-effort clear.
    }
  };

  const handleSaveRename = async (event: React.FormEvent, clientId: string) => {
    event.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await onRename(clientId, renameValue);
      setRenamingId(null);
      setRenameValue("");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (clientId: string) => {
    setError(null);
    setBusy(true);
    try {
      await onDelete(clientId);
      if (exportedFor?.clientId === clientId) {
        setExportedFor(null);
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleExport = async (clientId: string) => {
    setError(null);
    setBusy(true);
    try {
      const code = await onExportOrgCode(clientId);
      setExportedFor({ clientId, code });
      setExportRevealed(false);
      setExportCopied(false);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const copyExportedCode = () => {
    if (!exportedFor) return;
    void navigator.clipboard
      ?.writeText(exportedFor.code)
      .then(() => setExportCopied(true), () => setExportCopied(false));
  };

  return (
    <div className="oauth-clients-section">
      <div className="oauth-clients-header">
        <div>
          <h4>Google OAuth Clients</h4>
          <p className="settings-hint">
            Import Desktop app OAuth JSON files or <code>TSORG1-</code> organization join codes for
            Workspace teams. Credentials stay on this device only.
          </p>
        </div>
        <div className="oauth-clients-header-actions">
          <button
            type="button"
            className="btn btn-sm"
            disabled={busy}
            onClick={() => {
              setError(null);
              setImportingOrgCode((open) => !open);
            }}
          >
            Import Org Join Code…
          </button>
          <button type="button" className="btn btn-sm" disabled={busy} onClick={handleImport}>
            Import OAuth JSON…
          </button>
        </div>
      </div>

      {importingOrgCode && !staged ? (
        <form className="oauth-client-picker oauth-client-stage" onSubmit={handleStageOrgCode}>
          <div className="settings-field">
            <label htmlFor={orgCodeFieldId}>Organization Join Code</label>
            <div className="sync-join-code-row">
              <input
                id={orgCodeFieldId}
                type={orgCodeRevealed ? "text" : "password"}
                className="sync-join-code"
                placeholder="TSORG1-…"
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                value={orgCodeInput}
                disabled={busy}
                aria-describedby={orgCodeHintId}
                aria-invalid={error ? true : undefined}
                onChange={(event) => setOrgCodeInput(event.target.value)}
              />
              <button
                type="button"
                className="btn btn-sm"
                disabled={busy}
                onClick={() => setOrgCodeRevealed((current) => !current)}
              >
                {orgCodeRevealed ? "Hide" : "Show"}
              </button>
            </div>
            <span id={orgCodeHintId} className="settings-hint">
              Paste a TSORG1- code from your team administrator to import this organization’s OAuth client.
            </span>
          </div>
          <div className="oauth-client-picker-actions">
            <button type="submit" className="btn btn-primary btn-sm" disabled={busy || !orgCodeInput.trim()}>
              Continue
            </button>
            <button
              type="button"
              className="btn btn-sm"
              disabled={busy}
              onClick={() => {
                setError(null);
                setImportingOrgCode(false);
                setOrgCodeInput("");
                setOrgCodeRevealed(false);
              }}
            >
              Cancel
            </button>
          </div>
        </form>
      ) : null}

      {staged ? (
        <form className="oauth-client-picker oauth-client-stage" onSubmit={handleSaveStaged}>
          {staged.channelNotice ? (
            <p className="settings-hint" role="status">{staged.channelNotice}</p>
          ) : null}
          <p className="oauth-client-id-preview" title={staged.clientId}>
            Client ID: <code>{staged.clientId}</code>
          </p>
          <div className="oauth-client-name-field">
            <label htmlFor="oauth-client-import-name">OAuth Client Name</label>
            <input
              id="oauth-client-import-name"
              type="text"
              value={stagedName}
              maxLength={200}
              disabled={busy}
              onChange={(event) => setStagedName(event.target.value)}
            />
          </div>
          <div className="oauth-client-picker-actions">
            <button type="submit" className="btn btn-primary btn-sm" disabled={busy || !stagedName.trim()}>
              Save OAuth Client
            </button>
            <button type="button" className="btn btn-sm" disabled={busy} onClick={handleCancelStaged}>
              Cancel
            </button>
          </div>
        </form>
      ) : null}

      {clients.length === 0 ? (
        <p className="settings-hint">No Google OAuth client files imported on this device.</p>
      ) : (
        <ul className="oauth-clients-list">
          {clients.map((client) => {
            const inUse = client.mailAccounts.length > 0 || client.calendarAccounts.length > 0;
            const usageParts = [
              ...client.mailAccounts.map((email) => `${email} (Mail)`),
              ...client.calendarAccounts.map((email) => `${email} (Calendar)`),
            ];
            const showingExport = exportedFor?.clientId === client.clientId;
            return (
              <li className="oauth-client-row" key={client.clientId}>
                <div className="oauth-client-row-main">
                  {renamingId === client.clientId ? (
                    <form
                      className="oauth-client-rename-form"
                      onSubmit={(event) => handleSaveRename(event, client.clientId)}
                    >
                      <input
                        type="text"
                        aria-label={`Name for ${client.displayName}`}
                        value={renameValue}
                        maxLength={200}
                        disabled={busy}
                        onChange={(event) => setRenameValue(event.target.value)}
                      />
                      <button type="submit" className="btn btn-sm btn-primary" disabled={busy || !renameValue.trim()}>
                        Save
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={busy}
                        onClick={() => {
                          setRenamingId(null);
                          setRenameValue("");
                        }}
                      >
                        Cancel
                      </button>
                    </form>
                  ) : (
                    <div>
                      <div className="oauth-client-row-title">
                        <strong>{client.displayName}</strong>
                        {!client.secretAvailable ? (
                          <span className="oauth-client-missing-badge">
                            <CircleAlert size={ICON_SIZE.xs} />
                            Secret missing
                          </span>
                        ) : null}
                      </div>
                      <div className="oauth-client-row-meta" title={client.clientId}>
                        <code>{client.clientId}</code>
                      </div>
                      <div className="oauth-client-row-usage">
                        {usageParts.length > 0 ? `Used by: ${usageParts.join(", ")}` : "Not used by any account"}
                      </div>
                    </div>
                  )}
                </div>
                {renamingId !== client.clientId ? (
                  <div className="oauth-client-row-actions">
                    {!client.secretAvailable ? (
                      <button type="button" className="btn btn-sm btn-primary" disabled={busy} onClick={handleImport}>
                        Re-import JSON…
                      </button>
                    ) : null}
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy || !client.secretAvailable}
                      title={
                        client.secretAvailable
                          ? "Export a TSORG1- organization join code for teammates"
                          : "Re-import this OAuth JSON first to export an organization join code"
                      }
                      onClick={() => handleExport(client.clientId)}
                    >
                      Export Org Join Code…
                    </button>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => {
                        setRenamingId(client.clientId);
                        setRenameValue(client.displayName);
                      }}
                    >
                      Rename
                    </button>
                    <button
                      type="button"
                      className="btn btn-sm btn-danger"
                      disabled={busy || inUse}
                      title={inUse ? "Disconnect or change OAuth client on linked accounts first" : "Remove OAuth client"}
                      onClick={() => handleDelete(client.clientId)}
                    >
                      Remove
                    </button>
                  </div>
                ) : null}
                {showingExport ? (
                  <div className="oauth-org-code-panel" role="group" aria-label={`Organization join code for ${client.displayName}`}>
                    <div className="sync-join-code-row">
                      <input
                        type={exportRevealed ? "text" : "password"}
                        className="sync-join-code"
                        readOnly
                        aria-label="Organization Join Code"
                        value={exportedFor.code}
                        onFocus={(event) => event.target.select()}
                      />
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => setExportRevealed((current) => !current)}
                      >
                        {exportRevealed ? "Hide" : "Show"}
                      </button>
                    </div>
                    <p className="settings-hint">
                      Share this code with teammates in your organization so they can import this OAuth client without the raw JSON file.
                    </p>
                    <div className="oauth-client-picker-actions">
                      <button type="button" className="btn btn-sm btn-primary" onClick={copyExportedCode}>
                        {exportCopied ? "Copied" : "Copy"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => {
                          setExportedFor(null);
                          setExportRevealed(false);
                          setExportCopied(false);
                        }}
                      >
                        Done
                      </button>
                    </div>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </div>
  );
}
