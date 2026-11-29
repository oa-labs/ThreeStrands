import { CircleAlert } from "lucide-react";
import { useState } from "react";
import type { GoogleOAuthClientSummary, ParsedGoogleOAuthFile } from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";

export function GoogleOAuthClientsSection({
  clients,
  onPickFile,
  onSaveStaged,
  onCancelStaged,
  onRename,
  onDelete,
}: {
  clients: GoogleOAuthClientSummary[];
  onPickFile(): Promise<ParsedGoogleOAuthFile | null>;
  onSaveStaged(displayName: string): Promise<GoogleOAuthClientSummary>;
  onCancelStaged(): Promise<void>;
  onRename(clientId: string, displayName: string): Promise<GoogleOAuthClientSummary>;
  onDelete(clientId: string): Promise<void>;
}) {
  const [staged, setStaged] = useState<ParsedGoogleOAuthFile | null>(null);
  const [stagedName, setStagedName] = useState("");
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleImport = async () => {
    setError(null);
    setBusy(true);
    try {
      const parsed = await onPickFile();
      if (parsed) {
        setStaged(parsed);
        setStagedName(parsed.suggestedName);
      }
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
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="oauth-clients-section">
      <div className="oauth-clients-header">
        <div>
          <h4>Google OAuth Clients</h4>
          <p className="settings-hint">
            Import Desktop app OAuth JSON files from Google Cloud Console for Workspace
            organizations. Credentials stay on this device only.
          </p>
        </div>
        <button type="button" className="btn btn-sm" disabled={busy} onClick={handleImport}>
          Import OAuth JSON…
        </button>
      </div>

      {staged ? (
        <form className="oauth-client-picker oauth-client-stage" onSubmit={handleSaveStaged}>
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
              </li>
            );
          })}
        </ul>
      )}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </div>
  );
}
