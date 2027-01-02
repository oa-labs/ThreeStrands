import { useCallback, useEffect, useId, useState } from "react";
import { mailClient } from "./data/client";
import type { MicrosoftOAuthClientSummary } from "./domain";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { SettingsCopyDetails } from "./SettingsCopyDetails";

/** Sentinel selection value for the built-in default Entra client. */
export const BUILT_IN_CHOICE = "__built_in__";

/**
 * Loads the saved Microsoft Entra clients plus whether this build carries a
 * built-in default client, and owns the current selection. On first load (or
 * after the selected client disappears), `initialClientId` wins when still
 * saved; otherwise it falls back to the built-in client, then the first saved client.
 */
export function useMicrosoftEntraClients(initialClientId?: string | null) {
  const [clients, setClients] = useState<MicrosoftOAuthClientSummary[]>([]);
  const [bundled, setBundled] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const [nextClients, status] = await Promise.all([
      mailClient.listMicrosoftOAuthClients(),
      mailClient.googleAuthStatus(),
    ]);
    const nextBundled = Boolean(status.bundledMicrosoft);
    setClients(nextClients);
    setBundled(nextBundled);
    setLoaded(true);
    setLoadError(null);
    setSelected((current) => {
      if (current !== null) {
        if (current === BUILT_IN_CHOICE && nextBundled) return current;
        if (current !== BUILT_IN_CHOICE && nextClients.some((client) => client.clientId === current)) return current;
      }
      if (initialClientId && nextClients.some((client) => client.clientId === initialClientId)) return initialClientId;
      return nextBundled ? BUILT_IN_CHOICE : nextClients[0]?.clientId ?? BUILT_IN_CHOICE;
    });
  }, [initialClientId]);

  useEffect(() => {
    void refresh().catch((reason) => {
      setLoadError(errorMessage(reason));
      setLoaded(true);
    });
  }, [refresh]);

  const add = useCallback(async (clientId: string, tenantId: string, displayName: string) => {
    const saved = await mailClient.saveMicrosoftOAuthClient(clientId, tenantId, displayName);
    await refresh();
    setSelected(saved.clientId);
  }, [refresh]);

  const rename = useCallback(async (clientId: string, displayName: string) => {
    await mailClient.renameMicrosoftOAuthClient(clientId, displayName);
    await refresh();
  }, [refresh]);

  const remove = useCallback(async (clientId: string) => {
    await mailClient.deleteMicrosoftOAuthClient(clientId);
    await refresh();
  }, [refresh]);

  const effectiveSelected = selected ?? BUILT_IN_CHOICE;
  const hasSelection = effectiveSelected === BUILT_IN_CHOICE
    ? bundled
    : clients.some((client) => client.clientId === effectiveSelected);

  return { clients, bundled, loaded, loadError, selected: effectiveSelected, setSelected, hasSelection, add, rename, remove };
}

export function MicrosoftEntraClientSection({
  clients,
  bundled,
  loaded,
  loadError,
  selected,
  onSelectedChange,
  disabled,
  onAdd,
  onRename,
  onDelete,
}: {
  clients: MicrosoftOAuthClientSummary[];
  bundled: boolean;
  loaded: boolean;
  loadError: string | null;
  selected: string;
  onSelectedChange(selected: string): void;
  disabled: boolean;
  onAdd(clientId: string, tenantId: string, displayName: string): Promise<void>;
  onRename(clientId: string, displayName: string): Promise<void>;
  onDelete(clientId: string): Promise<void>;
}) {
  const groupName = useId();
  const newClientIdId = useId();
  const newTenantIdId = useId();
  const newDisplayNameId = useId();
  const [adding, setAdding] = useState(false);
  const [newClientId, setNewClientId] = useState("");
  const [newTenantId, setNewTenantId] = useState("common");
  const [newDisplayName, setNewDisplayName] = useState("");
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [removalError, setRemovalError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState(false);
  const unavailable = disabled || busyAction;
  const needsSetup = loaded && !bundled && clients.length === 0;

  const handleAdd = async () => {
    setActionError(null);
    setBusyAction(true);
    try {
      await onAdd(newClientId, newTenantId, newDisplayName);
      setAdding(false);
      setNewClientId("");
      setNewTenantId("common");
      setNewDisplayName("");
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusyAction(false);
    }
  };

  const handleRename = async (clientId: string) => {
    setActionError(null);
    setBusyAction(true);
    try {
      await onRename(clientId, renameValue);
      setRenamingId(null);
      setRenameValue("");
    } catch (reason) {
      setActionError(errorMessage(reason));
    } finally {
      setBusyAction(false);
    }
  };

  const handleDelete = async (clientId: string) => {
    setRemovalError(null);
    setBusyAction(true);
    try {
      await onDelete(clientId);
      setRemovingId(null);
    } catch (reason) {
      setRemovalError(errorMessage(reason));
    } finally {
      setBusyAction(false);
    }
  };

  return (
    <div>
      {!loaded && !loadError ? <p className="settings-hint" role="status">Loading Microsoft Entra clients…</p> : null}
      {loadError ? <p className="form-error" role="alert">{loadError}</p> : null}
      {needsSetup ? (
        <p className="settings-hint">
          No Microsoft sign-in is configured on this device yet. Add your organization&apos;s Microsoft Entra
          client below, then sign in with your Microsoft account.
        </p>
      ) : null}
      {loaded && (bundled || clients.length > 0) ? (
        <fieldset className="oauth-client-choices">
          <legend>Microsoft Entra Client</legend>
          {bundled ? (
            <label className="oauth-client-choice">
              <input
                type="radio"
                name={groupName}
                value={BUILT_IN_CHOICE}
                checked={selected === BUILT_IN_CHOICE}
                disabled={unavailable}
                onChange={() => onSelectedChange(BUILT_IN_CHOICE)}
              />
              <span>
                <strong>Built-in Microsoft Sign-In</strong>
                <small>ThreeStrands&apos; default Microsoft Entra client</small>
              </span>
            </label>
          ) : null}
          {clients.map((client) => {
            const renaming = renamingId === client.clientId;
            const confirmingRemoval = removingId === client.clientId;
            const calendarAccounts = client.calendarAccounts ?? [];
            const usage = client.mailAccounts.length > 0 && calendarAccounts.length > 0
              ? [...client.mailAccounts.map((email) => `${email} (Mail)`), ...calendarAccounts.map((email) => `${email} (Calendar)`)].join(", ")
              : client.mailAccounts.length > 0
                ? client.mailAccounts.join(", ")
                : calendarAccounts.length > 0
                  ? calendarAccounts.map((email) => `${email} (Calendar)`).join(", ")
                  : "";
            return (
              <div key={client.clientId}>
                <label className="oauth-client-choice">
                  <input
                    type="radio"
                    name={groupName}
                    value={client.clientId}
                    checked={selected === client.clientId}
                    disabled={unavailable || renaming}
                    onChange={() => onSelectedChange(client.clientId)}
                  />
                  <span>
                    <strong>{client.displayName}</strong>
                    <small>{`Tenant ${client.tenantId}`}</small>
                  </span>
                </label>
                {usage ? (
                  <p className="settings-hint">Used by {usage}</p>
                ) : null}
                {!renaming && !confirmingRemoval ? (
                  <div className="oauth-client-row-actions">
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost"
                      disabled={unavailable}
                      onClick={() => {
                        setActionError(null);
                        setRemovingId(null);
                        setRenamingId(client.clientId);
                        setRenameValue(client.displayName);
                      }}
                    >
                      Rename
                    </button>
                    <button
                      type="button"
                      className="btn-link"
                      disabled={unavailable}
                      onClick={() => {
                        setRemovalError(null);
                        setRenamingId(null);
                        setRemovingId(client.clientId);
                      }}
                    >
                      Remove…
                    </button>
                  </div>
                ) : null}
                {renaming ? (
                  <div className="oauth-client-rename-form">
                    <input
                      type="text"
                      aria-label={`Name for ${client.displayName}`}
                      value={renameValue}
                      maxLength={200}
                      disabled={unavailable}
                      onChange={(event) => setRenameValue(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" && renameValue.trim()) {
                          event.preventDefault();
                          void handleRename(client.clientId);
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      disabled={unavailable || !renameValue.trim()}
                      onClick={() => void handleRename(client.clientId)}
                    >
                      Save
                    </button>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={unavailable}
                      onClick={() => {
                        setRenamingId(null);
                        setRenameValue("");
                      }}
                    >
                      Cancel
                    </button>
                  </div>
                ) : null}
                {confirmingRemoval && !renaming ? (
                  <InlineConfirm
                    ariaLabel="Confirm removing Microsoft Entra client"
                    title={`Remove ${client.displayName} from this device?`}
                    stacked
                    focusCancel
                    cancelLabel="Cancel"
                    disabled={busyAction}
                    onCancel={() => {
                      setRemovingId(null);
                      setRemovalError(null);
                    }}
                    actions={[{
                      label: "Remove Client",
                      className: "btn btn-danger",
                      onClick: () => void handleDelete(client.clientId),
                    }]}
                  >
                    Accounts signed in with this client will need a different Microsoft Entra client to reconnect.
                    {removalError ? <p className="form-error" role="alert">{removalError}</p> : null}
                  </InlineConfirm>
                ) : null}
                {!renaming ? <SettingsCopyDetails label="Client ID" value={client.clientId} /> : null}
              </div>
            );
          })}
        </fieldset>
      ) : null}
      {actionError ? <p className="form-error" role="alert">{actionError}</p> : null}
      {adding ? (
        <div className="oauth-client-name-field">
          <label htmlFor={newClientIdId}>Client ID</label>
          <input
            id={newClientIdId}
            type="text"
            value={newClientId}
            disabled={unavailable}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            onChange={(event) => setNewClientId(event.target.value)}
          />
          <label htmlFor={newTenantIdId}>Tenant ID</label>
          <input
            id={newTenantIdId}
            type="text"
            value={newTenantId}
            disabled={unavailable}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            onChange={(event) => setNewTenantId(event.target.value)}
          />
          <label htmlFor={newDisplayNameId}>Display Name</label>
          <input
            id={newDisplayNameId}
            type="text"
            value={newDisplayName}
            maxLength={200}
            disabled={unavailable}
            placeholder="My Organization"
            onChange={(event) => setNewDisplayName(event.target.value)}
          />
          <p className="settings-hint">
            Use the client ID and tenant ID from your administrator&apos;s Microsoft Entra app registration.
            Leave the tenant as “common” unless your organization uses a specific tenant.
          </p>
          <div className="oauth-client-picker-actions">
            <button
              type="button"
              className="btn btn-primary"
              disabled={unavailable || !newClientId.trim() || !newDisplayName.trim()}
              onClick={() => void handleAdd()}
            >
              Save Client
            </button>
            <button
              type="button"
              className="btn"
              disabled={unavailable}
              onClick={() => {
                setAdding(false);
                setNewClientId("");
                setNewTenantId("common");
                setNewDisplayName("");
              }}
            >
              Cancel
            </button>
          </div>
        </div>
      ) : (
        <button
          type="button"
          className="btn"
          disabled={unavailable}
          onClick={() => {
            setActionError(null);
            setAdding(true);
          }}
        >
          Add Microsoft Entra Client…
        </button>
      )}
    </div>
  );
}

/**
 * Chooses the Microsoft Entra client an existing account reconnects with:
 * the built-in default or a saved organization client, with the same
 * add/rename/remove management as setup. Submitting reports the chosen
 * client ID, or `""` to explicitly switch back to the built-in default.
 */
export function MicrosoftOAuthClientPicker({
  initialClientId,
  submitLabel,
  busy = false,
  onSubmit,
  onCancel,
}: {
  initialClientId?: string | null;
  submitLabel: string;
  busy?: boolean;
  onSubmit(oauthClientId?: string): Promise<void>;
  onCancel(): void;
}) {
  const { clients, bundled, loaded, loadError, selected, setSelected, hasSelection, add, rename, remove } =
    useMicrosoftEntraClients(initialClientId);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const unavailable = busy || submitting;

  const handleSubmit = async () => {
    setError(null);
    setSubmitting(true);
    try {
      await onSubmit(selected === BUILT_IN_CHOICE ? "" : selected);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="oauth-client-picker" data-shortcut-scope="modal">
      <MicrosoftEntraClientSection
        clients={clients}
        bundled={bundled}
        loaded={loaded}
        loadError={loadError}
        selected={selected}
        onSelectedChange={setSelected}
        disabled={unavailable}
        onAdd={add}
        onRename={rename}
        onDelete={remove}
      />
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="oauth-client-picker-actions">
        <button
          type="button"
          className="btn btn-primary"
          disabled={unavailable || !hasSelection}
          onClick={() => void handleSubmit()}
        >
          {submitLabel}
        </button>
        <button type="button" className="btn" disabled={unavailable} onClick={onCancel}>
          Cancel
        </button>
      </div>
    </div>
  );
}

export { MicrosoftOAuthClientPicker as MicrosoftEntraClientPicker };
