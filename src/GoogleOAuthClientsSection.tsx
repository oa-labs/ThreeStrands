import { CircleAlert } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import type { GoogleOAuthClientSummary } from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { OrganizationCodeShare } from "./OrganizationCodeShare";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";

export function GoogleOAuthClientsSection({ settings, importBusy, onImport, importForm }: {
  settings: GoogleOAuthClientsState;
  importBusy: boolean;
  onImport(): void;
  importForm: ReactNode;
}) {
  const importHintId = useId();
  const { clients, rename, remove, exportOrgCode } = settings;
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [exportedFor, setExportedFor] = useState<{ id: string; code: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sharingId, setSharingId] = useState<string | null>(null);
  const [failedShare, setFailedShare] = useState<{ id: string; message: string } | null>(null);
  const unavailable = busy || importBusy;

  const handleSaveRename = async (event: React.FormEvent, clientId: string) => {
    event.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await rename(clientId, renameValue);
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
      await remove(clientId);
      if (exportedFor?.id === clientId) {
        setExportedFor(null);
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleExportClient = async (client: GoogleOAuthClientSummary) => {
    setError(null);
    setFailedShare(null);
    setSharingId(client.clientId);
    setBusy(true);
    try {
      const code = await exportOrgCode(client.clientId);
      setExportedFor({ id: client.clientId, code });
    } catch (reason) {
      setFailedShare({ id: client.clientId, message: errorMessage(reason) });
    } finally {
      setBusy(false);
      setSharingId(null);
    }
  };

  return (
    <section className="oauth-clients-section" aria-label="Google Workspace Setup">
      <div className="oauth-clients-header">
        <h3>Google Workspace Setup</h3>
        <button type="button" className="btn btn-sm" disabled={unavailable} aria-describedby={importHintId} onClick={onImport}>
          Import Google Setup File…
        </button>
      </div>
      <p id={importHintId} className="settings-hint">
        Import the desktop app JSON file from Google Cloud or the file your administrator gave you. It makes your
        organization’s sign-in setup available when you connect Gmail or Google Calendar on this device.
        To share a saved setup with teammates, select it while setting up a team or under Prepare Update on its card.
      </p>
      {importForm}
      {clients.length === 0 ? (
        <p className="settings-hint">No Google Workspace setups saved on this device.</p>
      ) : (
        <ul className="oauth-clients-list">
          {clients.map((client) => {
            const inUse = client.mailAccounts.length > 0 || client.calendarAccounts.length > 0;
            const usageParts = [
              ...client.mailAccounts.map((email) => `${email} (Mail)`),
              ...client.calendarAccounts.map((email) => `${email} (Calendar)`),
            ];
            const teams = settings.managedChannels?.filter((team) => team.clientIds.includes(client.clientId)) ?? [];
            const showingExport = exportedFor?.id === client.clientId;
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
                            Setup file needed
                          </span>
                        ) : null}
                      </div>
                      <div className="oauth-client-row-usage">
                        {usageParts.length > 0 ? `Used by ${usageParts.join(", ")}` : "Not used by any account"}
                      </div>
                      {teams.length > 0 ? (
                        <div className="oauth-client-row-usage">Selected for {teams.map((team) => team.orgName).join(", ")}</div>
                      ) : null}
                      <details className="oauth-client-row-meta">
                        <summary tabIndex={0}>Client ID</summary>
                        <code>{client.clientId}</code>
                      </details>
                    </div>
                  )}
                </div>
                {renamingId !== client.clientId ? (
                  <div className="oauth-client-row-actions">
                    {!client.secretAvailable ? (
                      <button type="button" className="btn btn-sm btn-primary" disabled={unavailable} onClick={onImport}>
                        Re-import Setup File…
                      </button>
                    ) : null}
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy || !client.secretAvailable}
                      title={
                        client.secretAvailable
                          ? "Share this setup as a join code or QR code"
                          : "Re-import the setup file before sharing a join code"
                      }
                      onClick={() => handleExportClient(client)}
                    >
                      {sharingId === client.clientId ? "Preparing Join Code…" : "Share Google Setup…"}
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
                      aria-describedby={inUse ? `google-setup-in-use-${client.clientId}` : undefined}
                      onClick={() => handleDelete(client.clientId)}
                    >
                      Remove
                    </button>
                  </div>
                ) : null}
                {inUse && renamingId !== client.clientId ? (
                  <p id={`google-setup-in-use-${client.clientId}`} className="oauth-client-removal-hint settings-hint">
                    To remove this setup, disconnect the accounts using it or change their Google sign-in setup.
                  </p>
                ) : null}
                {sharingId === client.clientId ? (
                  <p className="organization-update-message settings-hint" role="status">Preparing a join code for {client.displayName}…</p>
                ) : null}
                {failedShare?.id === client.clientId ? (
                  <p className="organization-update-message form-error" role="alert">Could not prepare the join code. {failedShare.message}</p>
                ) : null}
                {showingExport
                  ? <OrganizationCodeShare
                      code={exportedFor.code}
                      label={client.displayName}
                      hint="Share this code or QR code privately with teammates so they can use this Google sign-in setup."
                      onDone={() => setExportedFor(null)}
                    />
                  : null}
              </li>
            );
          })}
        </ul>
      )}

      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </section>
  );
}
