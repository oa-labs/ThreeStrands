import { CircleAlert } from "lucide-react";
import { useId, useRef, useState, type ReactNode } from "react";
import type { GoogleOAuthClientSummary } from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { InlineConfirm } from "./InlineConfirm";
import { OrganizationCodeShare } from "./OrganizationCodeShare";
import { SettingsCopyDetails } from "./SettingsCopyDetails";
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
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [removalError, setRemovalError] = useState<string | null>(null);
  const removeButton = useRef<HTMLButtonElement>(null);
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
    setRemovalError(null);
    setBusy(true);
    try {
      await remove(clientId);
      setRemovingId(null);
      if (exportedFor?.id === clientId) {
        setExportedFor(null);
      }
    } catch (reason) {
      setRemovalError(errorMessage(reason));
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
            const renaming = renamingId === client.clientId;
            const confirmingRemoval = !inUse && removingId === client.clientId;
            const removalHintId = `${importHintId}-in-use-${client.clientId}`;
            return (
              <li className="oauth-client-row google-setup-card" key={client.clientId}>
                <div className="oauth-client-row-main">
                  {renaming ? (
                    <form
                      className="oauth-client-rename-form"
                      onSubmit={(event) => { void handleSaveRename(event, client.clientId); }}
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
                    </div>
                  )}
                </div>
                {!renaming ? (
                  <div className="google-setup-controls">
                    <div className="oauth-client-row-actions">
                      {!client.secretAvailable ? (
                        <button type="button" className="btn btn-sm btn-primary" disabled={unavailable} onClick={onImport}>
                          Re-import Setup File…
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className={client.secretAvailable ? "btn btn-sm btn-primary" : "btn btn-sm"}
                        disabled={busy || !client.secretAvailable}
                        title={
                          client.secretAvailable
                            ? "Share this setup as a join code or QR code"
                            : "Re-import the setup file before sharing a join code"
                        }
                        onClick={() => { void handleExportClient(client); }}
                      >
                        {sharingId === client.clientId ? "Preparing Join Code…" : "Share Google Setup…"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        disabled={busy}
                        onClick={() => {
                          setRemovingId(null);
                          setRenamingId(client.clientId);
                          setRenameValue(client.displayName);
                        }}
                      >
                        Rename
                      </button>
                      <button
                        type="button"
                        className="btn-link google-setup-remove"
                        disabled={busy}
                        aria-disabled={inUse || undefined}
                        aria-describedby={inUse ? removalHintId : undefined}
                        aria-expanded={inUse ? undefined : confirmingRemoval}
                        onClick={(event) => {
                          if (inUse) return;
                          removeButton.current = event.currentTarget;
                          setRemovalError(null);
                          setRemovingId(client.clientId);
                        }}
                      >
                        {inUse ? "Remove" : "Remove…"}
                      </button>
                    </div>
                    {inUse ? (
                      <p id={removalHintId} className="oauth-client-removal-hint settings-hint">
                        To remove, change the accounts’ Google sign-in setup or disconnect them.
                      </p>
                    ) : null}
                  </div>
                ) : null}
                {confirmingRemoval && !renaming ? (
                  <InlineConfirm ariaLabel="Confirm removing Google setup" title={`Remove ${client.displayName} from this device?`}
                    stacked focusCancel cancelLabel="Cancel" disabled={busy} onCancel={() => {
                      setRemovingId(null);
                      setRemovalError(null);
                      removeButton.current?.focus();
                    }}
                    actions={[{ label: "Remove Setup", className: "btn btn-danger", onClick: () => void handleDelete(client.clientId) }]}>
                    To add it again, use the setup file or a join code.
                    {removalError ? <p className="form-error" role="alert">{removalError}</p> : null}
                  </InlineConfirm>
                ) : null}
                {!renaming ? <SettingsCopyDetails label="Client ID" value={client.clientId} /> : null}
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
