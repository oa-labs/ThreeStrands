import { useCallback, useEffect, useId, useState } from "react";
import { mailClient } from "./data/client";
import type {
  Account,
  ImapLabelStorage,
  ImapMailboxMapping,
  ImapSecurityMode,
  MicrosoftImapConnectRequest,
  MicrosoftOAuthClientSummary,
} from "./domain";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import {
  CertificateCheck,
  MailboxMappingReview,
  SECURITY_OPTIONS,
  defaultPort,
  endpointKey,
  type CertificateState,
} from "./ImapAccountSetup";
import { SettingsCopyDetails } from "./SettingsCopyDetails";

/** Sentinel selection value for the built-in default Entra client. */
const BUILT_IN_CHOICE = "__built_in__";

/** Parses a port string as an integer in 1..=65535, returning null when invalid. */
function parsePort(value: string): number | null {
  const trimmed = value.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const port = Number(trimmed);
  return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null;
}

/**
 * Loads the saved Microsoft Entra clients plus whether this build carries a
 * built-in default client, and owns the current selection. On first load (or
 * after the selected client disappears), `initialClientId` wins when still
 * saved; otherwise it falls back to the built-in client, then the first saved client.
 */
function useMicrosoftEntraClients(initialClientId?: string | null) {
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

function MicrosoftEntraClientSection({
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
                {client.mailAccounts.length > 0 ? (
                  <p className="settings-hint">Used by {client.mailAccounts.join(", ")}</p>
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
export function MicrosoftEntraClientPicker({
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

function labelStorageFor(account: Account): ImapLabelStorage {
  if (account.labelModel === "imapKeywords") return "keywords";
  if (account.labelModel === "imapLabelFolders") return "folders";
  return "none";
}

function isMicrosoftProtocolGuidanceError(error: string | null): boolean {
  if (!error) return false;
  return error.includes("Manage email apps")
    || error.includes("Set-CASMailbox")
    || error.includes("535 5.7.139");
}

/**
 * Sets up an Outlook.com / Microsoft 365 IMAP account with Microsoft OAuth:
 * pick the Entra client (built-in or a saved organization client), sign in
 * in the browser, then review the mailbox mapping like IMAP setup. The
 * servers default to Outlook.com / Microsoft 365 and can be overridden
 * under "Custom Server Settings", including certificate probe/pin checks.
 */
export function MicrosoftImapSetup({
  onConnected,
  onCancel,
  initialEmail,
  initialClientId,
}: {
  onConnected(account: Account): void | Promise<void>;
  onCancel?(): void;
  /** Sets up an account already listed from another device: sign in as this address. */
  initialEmail?: string;
  /** Preselects the account's existing Entra client when setting up from another device. */
  initialClientId?: string | null;
}) {
  const { clients, bundled, loaded, loadError, selected, setSelected, hasSelection, add, rename, remove } =
    useMicrosoftEntraClients(initialClientId);
  const [imapHost, setImapHost] = useState("outlook.office365.com");
  const [imapPortInput, setImapPortInput] = useState("993");
  const [imapSecurity, setImapSecurity] = useState<ImapSecurityMode>("implicit_tls");
  const [smtpHost, setSmtpHost] = useState("smtp.office365.com");
  const [smtpPortInput, setSmtpPortInput] = useState("587");
  const [smtpSecurity, setSmtpSecurity] = useState<ImapSecurityMode>("start_tls");
  const [imapCertificate, setImapCertificate] = useState<CertificateState | null>(null);
  const [smtpCertificate, setSmtpCertificate] = useState<CertificateState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [savedAccount, setSavedAccount] = useState<Account | null>(null);
  const [mapping, setMapping] = useState<ImapMailboxMapping | null>(null);

  const imapPort = parsePort(imapPortInput);
  const smtpPort = parsePort(smtpPortInput);
  const portError = imapPort === null
    ? "IMAP port must be a whole number between 1 and 65535."
    : smtpPort === null
      ? "SMTP port must be a whole number between 1 and 65535."
      : null;

  const imapEndpoint = endpointKey(imapHost, imapPort ?? 0, imapSecurity);
  const smtpEndpoint = endpointKey(smtpHost, smtpPort ?? 0, smtpSecurity);
  const imapTrust = imapCertificate?.endpoint === imapEndpoint ? imapCertificate : null;
  const smtpTrust = smtpCertificate?.endpoint === smtpEndpoint ? smtpCertificate : null;
  const untrustedPending = [imapTrust, smtpTrust].some(
    (trust) => trust && !trust.probe.trustedByPlatform && !trust.pin,
  );

  async function probeCertificate(kind: "imap" | "smtp") {
    const port = kind === "imap" ? imapPort : smtpPort;
    if (port === null) {
      setError(`${kind.toUpperCase()} port must be a whole number between 1 and 65535.`);
      setStatus(null);
      return;
    }
    setError(null);
    setStatus(`Checking the ${kind.toUpperCase()} server's certificate…`);
    setBusy(true);
    const setCertificate = kind === "imap" ? setImapCertificate : setSmtpCertificate;
    setCertificate(null);
    try {
      const probe = kind === "imap"
        ? await mailClient.probeImapCertificate(imapHost.trim(), port, imapSecurity)
        : await mailClient.probeSmtpCertificate(smtpHost.trim(), port, smtpSecurity);
      setCertificate({ endpoint: kind === "imap" ? imapEndpoint : smtpEndpoint, probe, pin: null });
      setStatus(probe.trustedByPlatform
        ? `${kind.toUpperCase()} certificate is trusted by your system.`
        : `Review the ${kind.toUpperCase()} certificate fingerprint below.`);
    } catch (reason) {
      setError(errorMessage(reason));
      setStatus(null);
    } finally {
      setBusy(false);
    }
  }

  async function connect() {
    if (imapPort === null || smtpPort === null) {
      setError(portError);
      setStatus(null);
      return;
    }
    setError(null);
    setStatus("Waiting for Microsoft sign-in…");
    setBusy(true);
    const request: MicrosoftImapConnectRequest = {
      ...(selected !== BUILT_IN_CHOICE ? { oauthClientId: selected } : {}),
      ...(initialEmail ? { expectedEmail: initialEmail } : {}),
      imapHost: imapHost.trim(),
      imapPort,
      imapSecurity,
      smtpHost: smtpHost.trim(),
      smtpPort,
      smtpSecurity,
      imapPinnedFingerprint: imapTrust?.pin ?? null,
      smtpPinnedFingerprint: smtpTrust?.pin ?? null,
    };
    try {
      const account = await mailClient.connectMicrosoftImapAccount(request);
      setSavedAccount(account);
      setStatus("Account saved. Discovering mailboxes…");
      try {
        const discovered = await mailClient.discoverImapMailboxes(account.email);
        setMapping(discovered);
        setStatus("Review the mailbox mapping below, then confirm.");
      } catch (discoveryError) {
        setMapping({ proposals: [], selectable: [], labelContainers: [] });
        setError(`Saved, but mailbox discovery failed: ${errorMessage(discoveryError)}. You can skip mapping for now.`);
        setStatus(null);
      }
    } catch (reason) {
      setError(errorMessage(reason));
      setStatus(null);
    } finally {
      setBusy(false);
    }
  }

  if (savedAccount && mapping) {
    return (
      <MailboxMappingReview
        email={savedAccount.email}
        labelStorage={labelStorageFor(savedAccount)}
        labelContainer=""
        mapping={mapping}
        busy={busy}
        error={error}
        status={status}
        onConfirm={(commit) => {
          void (async () => {
            setError(null);
            setStatus("Saving the mailbox mapping…");
            setBusy(true);
            try {
              await mailClient.commitImapMailboxMapping(commit);
              await mailClient.finishImapAccountSetup(savedAccount.email);
              setStatus("Account connected. Syncing mail…");
              await onConnected(savedAccount);
            } catch (reason) {
              setError(errorMessage(reason));
              setStatus(null);
            } finally {
              setBusy(false);
            }
          })();
        }}
        onSkip={() => {
          void (async () => {
            setError(null);
            setStatus("Connecting your account…");
            setBusy(true);
            try {
              await mailClient.finishImapAccountSetup(savedAccount.email);
              await onConnected(savedAccount);
            } catch (reason) {
              setError(errorMessage(reason));
              setStatus(null);
            } finally {
              setBusy(false);
            }
          })();
        }}
      />
    );
  }

  return (
    <div className="imap-setup" data-shortcut-scope="modal">
      <h2>{initialEmail ? "Set Up Outlook.com / Microsoft 365 Account" : "Add an Outlook.com / Microsoft 365 Account"}</h2>
      <p>Sign in with Microsoft to connect your mailbox. ThreeStrands never sees your password.</p>
      <fieldset className="imap-setup-fields" disabled={busy}>
        <MicrosoftEntraClientSection
          clients={clients}
          bundled={bundled}
          loaded={loaded}
          loadError={loadError}
          selected={selected}
          onSelectedChange={setSelected}
          disabled={busy}
          onAdd={add}
          onRename={rename}
          onDelete={remove}
        />
        <details className="settings-disclosure imap-server-disclosure">
          <summary>Custom Server Settings</summary>
          <div className="settings-disclosure-body">
            <fieldset className="imap-server-settings">
              <legend>Incoming Mail (IMAP)</legend>
              <label className="settings-field settings-field-row">
                <span>Host</span>
                <input value={imapHost} onChange={(event) => setImapHost(event.target.value)} required />
              </label>
              <label className="settings-field settings-field-row">
                <span>Port</span>
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={imapPortInput}
                  onChange={(event) => setImapPortInput(event.target.value)}
                  required
                />
              </label>
              <label className="settings-field settings-field-row">
                <span>Security</span>
                <select
                  value={imapSecurity}
                  onChange={(event) => {
                    const next = event.target.value as ImapSecurityMode;
                    setImapSecurity(next);
                    setImapPortInput(String(defaultPort(next, "imap")));
                  }}
                >
                  {SECURITY_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>{option.label}</option>
                  ))}
                </select>
              </label>
            </fieldset>
            <CertificateCheck
              kind="IMAP"
              host={imapHost}
              certificate={imapTrust}
              onProbe={() => void probeCertificate("imap")}
              onTrust={() => { if (imapTrust) setImapCertificate({ ...imapTrust, pin: imapTrust.probe.certificate.sha256Fingerprint }); }}
            />
            <fieldset className="imap-server-settings">
              <legend>Outgoing Mail (SMTP)</legend>
              <label className="settings-field settings-field-row">
                <span>Host</span>
                <input value={smtpHost} onChange={(event) => setSmtpHost(event.target.value)} required />
              </label>
              <label className="settings-field settings-field-row">
                <span>Port</span>
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={smtpPortInput}
                  onChange={(event) => setSmtpPortInput(event.target.value)}
                  required
                />
              </label>
              <label className="settings-field settings-field-row">
                <span>Security</span>
                <select
                  value={smtpSecurity}
                  onChange={(event) => {
                    const next = event.target.value as ImapSecurityMode;
                    setSmtpSecurity(next);
                    setSmtpPortInput(String(defaultPort(next, "smtp")));
                  }}
                >
                  {SECURITY_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>{option.label}</option>
                  ))}
                </select>
              </label>
            </fieldset>
            <CertificateCheck
              kind="SMTP"
              host={smtpHost}
              certificate={smtpTrust}
              onProbe={() => void probeCertificate("smtp")}
              onTrust={() => { if (smtpTrust) setSmtpCertificate({ ...smtpTrust, pin: smtpTrust.probe.certificate.sha256Fingerprint }); }}
            />
          </div>
        </details>
        {portError ? <p className="imap-setup-error" role="alert">{portError}</p> : null}
        <div className="imap-setup-actions settings-field-detail">
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || !loaded || !hasSelection || untrustedPending || !imapHost.trim() || !smtpHost.trim() || portError !== null}
            onClick={() => void connect()}
          >
            Connect with Microsoft
          </button>
          {onCancel ? <button type="button" className="btn" onClick={onCancel}>Cancel</button> : null}
        </div>
      </fieldset>
      {status ? <p className="imap-setup-status">{status}</p> : null}
      {error ? (
        <p className="imap-setup-error" role="alert">{error}</p>
      ) : null}
      {isMicrosoftProtocolGuidanceError(error) ? (
        <details className="settings-disclosure" open>
          <summary>How to enable IMAP and Authenticated SMTP in Microsoft 365</summary>
          <div className="settings-disclosure-body">
            <p>
              In <strong>Microsoft 365 admin center</strong>, open{" "}
              <strong>Users → Active users → [user] → Mail → Manage email apps</strong>{" "}
              and enable both <strong>IMAP</strong> and <strong>Authenticated SMTP</strong>.
            </p>
            <p>Or run in Exchange Online PowerShell:</p>
            <pre>
              <code>{`Set-CASMailbox -Identity ${initialEmail ?? "<user@domain>"} -ImapEnabled $true\nSet-CASMailbox -Identity ${initialEmail ?? "<user@domain>"} -SmtpClientAuthenticationDisabled $false`}</code>
            </pre>
            <p className="settings-hint">
              Microsoft 365 <strong>Security Defaults</strong> disables Authenticated SMTP
              tenant-wide. Organization Conditional Access policies or admin consent for{" "}
              <code>IMAP.AccessAsUser.All</code> and <code>SMTP.Send</code> may also be required.
            </p>
          </div>
        </details>
      ) : null}
    </div>
  );
}
