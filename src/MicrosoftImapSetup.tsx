import { useState } from "react";
import { mailClient } from "./data/client";
import type {
  Account,
  ImapLabelStorage,
  ImapMailboxMapping,
  ImapSecurityMode,
  MicrosoftImapConnectRequest,
} from "./domain";
import { errorMessage } from "./errors";
import {
  CertificateCheck,
  MailboxMappingReview,
  SECURITY_OPTIONS,
  defaultPort,
  endpointKey,
  type CertificateState,
} from "./ImapAccountSetup";
import { BUILT_IN_CHOICE, MicrosoftEntraClientSection, useMicrosoftEntraClients } from "./MicrosoftOAuthClientPicker";

export { MicrosoftEntraClientPicker, MicrosoftOAuthClientPicker } from "./MicrosoftOAuthClientPicker";

/** Parses a port string as an integer in 1..=65535, returning null when invalid. */
function parsePort(value: string): number | null {
  const trimmed = value.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const port = Number(trimmed);
  return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null;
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
