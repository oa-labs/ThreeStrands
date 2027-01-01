import { openUrl } from "./openExternal";
import { useEffect, useId, useRef, useState } from "react";
import { mailClient } from "./data/client";
import type {
  Account,
  ImapCertificateProbe,
  ImapLabelStorage,
  ImapMailboxMapping,
  ImapMailboxRole,
  ImapSecurityMode,
  ImapSetupRequest,
} from "./domain";

/**
 * Minimal, functional IMAP account-setup form (Phase 2 Slice 2).
 *
 * This is the manual-setup path, which the design makes a first-class choice:
 * Proton Bridge and self-hosted servers cannot be autodiscovered from the email
 * domain, so the user can always enter host / port / security directly. The
 * flow is: optionally autodiscover from the email, then (for an untrusted
 * self-signed certificate) review and trust its SHA-256 fingerprint, then
 * "test and save", which only persists after both IMAP and SMTP tests pass.
 */

export const SECURITY_OPTIONS: { value: ImapSecurityMode; label: string }[] = [
  { value: "start_tls", label: "STARTTLS" },
  { value: "implicit_tls", label: "Implicit TLS" },
];

export function defaultPort(security: ImapSecurityMode, kind: "imap" | "smtp"): number {
  if (kind === "imap") return security === "implicit_tls" ? 993 : 143;
  return security === "implicit_tls" ? 465 : 587;
}

export type CertificateState = { endpoint: string; probe: ImapCertificateProbe; pin: string | null };
export const endpointKey = (host: string, port: number, security: ImapSecurityMode) =>
  JSON.stringify([host.trim(), port, security]);

export const GMAIL_APP_PASSWORD_HELP = "https://support.google.com/accounts/answer/185833";

type ImapPreset = {
  id: string;
  label: string;
  imapHost: string;
  imapPort: number;
  imapSecurity: ImapSecurityMode;
  smtpHost: string;
  smtpPort: number;
  smtpSecurity: ImapSecurityMode;
  hint: string;
};

const IMAP_PRESETS: readonly ImapPreset[] = [
  {
    id: "fastmail",
    label: "Fastmail",
    imapHost: "imap.fastmail.com",
    imapPort: 993,
    imapSecurity: "implicit_tls",
    smtpHost: "smtp.fastmail.com",
    smtpPort: 465,
    smtpSecurity: "implicit_tls",
    hint: "Fastmail requires an app password generated in Fastmail Settings → Privacy & Security → Integrations.",
  },
  {
    id: "icloud",
    label: "iCloud",
    imapHost: "imap.mail.me.com",
    imapPort: 993,
    imapSecurity: "implicit_tls",
    smtpHost: "smtp.mail.me.com",
    smtpPort: 587,
    smtpSecurity: "start_tls",
    hint: "iCloud Mail requires an Apple Account app-specific password from account.apple.com.",
  },
  {
    id: "proton-bridge",
    label: "Proton Mail Bridge",
    imapHost: "127.0.0.1",
    imapPort: 1143,
    imapSecurity: "start_tls",
    smtpHost: "127.0.0.1",
    smtpPort: 1025,
    smtpSecurity: "start_tls",
    hint: "Keep Proton Mail Bridge running locally, use the Bridge password, and check the local IMAP/SMTP certificates below.",
  },
];

export function ImapAccountSetup({ onConnected, onCancel, initialEmail, gmailAppPassword = false }: {
  onConnected: (account: Account) => void | Promise<void>;
  onCancel?(): void;
  gmailAppPassword?: boolean;
  /** Sets up an account already listed from another device: the address is
   * fixed, and the server settings are entered for this device. */
  initialEmail?: string;
}) {
  const hintId = useId();
  const emailInput = useRef<HTMLInputElement>(null);
  useEffect(() => { emailInput.current?.focus(); }, []);
  const [email, setEmail] = useState(initialEmail ?? "");
  const [password, setPassword] = useState("");
  const [imapHost, setImapHost] = useState(gmailAppPassword ? "imap.gmail.com" : "");
  const [imapPort, setImapPort] = useState(gmailAppPassword ? 993 : 143);
  const [imapSecurity, setImapSecurity] = useState<ImapSecurityMode>(gmailAppPassword ? "implicit_tls" : "start_tls");
  const [imapUsername, setImapUsername] = useState("");
  const [smtpHost, setSmtpHost] = useState(gmailAppPassword ? "smtp.gmail.com" : "");
  const [smtpPort, setSmtpPort] = useState(587);
  const [smtpSecurity, setSmtpSecurity] = useState<ImapSecurityMode>("start_tls");
  const [smtpUsername, setSmtpUsername] = useState("");
  const [labelStorage, setLabelStorage] = useState<ImapLabelStorage>("folders");
  const [labelContainer, setLabelContainer] = useState("");
  const [imapCertificate, setImapCertificate] = useState<CertificateState | null>(null);
  const [smtpCertificate, setSmtpCertificate] = useState<CertificateState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  // After test-and-save succeeds, discovery runs and the flow moves to the
  // mapping review step: the account is saved but we hold it here until the
  // user confirms (or skips) the special-use mapping.
  const [savedAccount, setSavedAccount] = useState<Account | null>(null);
  const [mapping, setMapping] = useState<ImapMailboxMapping | null>(null);
  const [serverSettingsOpen, setServerSettingsOpen] = useState(false);
  const connectionPassword = gmailAppPassword ? password.replace(/\s/g, "") : password;
  const missingServerSettings = !gmailAppPassword && (!imapHost.trim() || !smtpHost.trim());

  function applyPreset(preset: ImapPreset) {
    setError(null);
    setImapHost(preset.imapHost);
    setImapPort(preset.imapPort);
    setImapSecurity(preset.imapSecurity);
    setSmtpHost(preset.smtpHost);
    setSmtpPort(preset.smtpPort);
    setSmtpSecurity(preset.smtpSecurity);
    setImapCertificate(null);
    setSmtpCertificate(null);
    setServerSettingsOpen(true);
    setStatus(preset.hint);
  }
  const imapEndpoint = endpointKey(imapHost, imapPort, imapSecurity);
  const smtpEndpoint = endpointKey(smtpHost, smtpPort, smtpSecurity);
  // A trust decision belongs to exactly the endpoint that was probed. Editing
  // any endpoint field immediately makes its old certificate and pin unusable.
  const imapTrust = imapCertificate?.endpoint === imapEndpoint ? imapCertificate : null;
  const smtpTrust = smtpCertificate?.endpoint === smtpEndpoint ? smtpCertificate : null;

  async function runDiscovery() {
    setError(null);
    setStatus("Searching for your mail provider…");
    setBusy(true);
    setImapCertificate(null);
    setSmtpCertificate(null);
    try {
      const result = await mailClient.discoverImapSettings(email.trim());
      if (result) {
        setImapHost(result.imap.host);
        setImapPort(result.imap.port);
        setImapSecurity(result.imap.security);
        setImapUsername(result.imap.username);
        setSmtpHost(result.smtp.host);
        setSmtpPort(result.smtp.port);
        setSmtpSecurity(result.smtp.security);
        setSmtpUsername(result.smtp.username);
        setStatus(`Found settings for ${result.imap.host} and ${result.smtp.host}. Enter your password and click Test and Save, or open Server Settings to review.`);
      } else {
        setServerSettingsOpen(true);
        setStatus("No settings found automatically — enter them manually below.");
      }
    } catch (e) {
      setServerSettingsOpen(true);
      setError(String(e));
      setStatus(null);
    } finally {
      setBusy(false);
    }
  }

  async function probeCertificate(kind: "imap" | "smtp") {
    setError(null);
    setStatus(`Checking the ${kind.toUpperCase()} server's certificate…`);
    setBusy(true);
    const setCertificate = kind === "imap" ? setImapCertificate : setSmtpCertificate;
    setCertificate(null);
    try {
      const probe = kind === "imap"
        ? await mailClient.probeImapCertificate(imapHost.trim(), imapPort, imapSecurity)
        : await mailClient.probeSmtpCertificate(smtpHost.trim(), smtpPort, smtpSecurity);
      setCertificate({ endpoint: kind === "imap" ? imapEndpoint : smtpEndpoint, probe, pin: null });
      setStatus(probe.trustedByPlatform
        ? `${kind.toUpperCase()} certificate is trusted by your system.`
        : `Review the ${kind.toUpperCase()} certificate fingerprint below.`);
    } catch (e) {
      setError(String(e));
      setStatus(null);
    } finally {
      setBusy(false);
    }
  }

  async function testAndSave() {
    setError(null);
    setStatus("Testing the connection…");
    setBusy(true);
    const request: ImapSetupRequest = {
      email: email.trim(),
      imapHost: imapHost.trim(), imapPort, imapSecurity,
      imapUsername: imapUsername.trim() || email.trim(),
      imapPassword: connectionPassword,
      smtpHost: smtpHost.trim(), smtpPort, smtpSecurity,
      smtpUsername: smtpUsername.trim() || imapUsername.trim() || email.trim(),
      smtpPassword: null,
      imapPinnedFingerprint: imapTrust?.pin ?? null,
      smtpPinnedFingerprint: smtpTrust?.pin ?? null,
      labelStorage,
      labelContainer: labelStorage === "folders" ? labelContainer || null : null,
    };
    try {
      const account = await mailClient.testAndSaveImapAccount(request);
      setSavedAccount(account);
      setPassword("");
      // Account is saved; now discover its mailboxes and present the special-
      // use mapping for confirmation. A discovery failure does not undo the
      // save — the user can still finish with the (empty) proposed mapping.
      setStatus("Account saved. Discovering mailboxes…");
      try {
        const discovered = await mailClient.discoverImapMailboxes(account.email);
        if (canAutoConfirmMapping(discovered, gmailAppPassword)) {
          try {
            await mailClient.commitImapMailboxMapping(
              buildAutoConfirmCommit(account.email, discovered, labelStorage, labelContainer),
            );
            await mailClient.finishImapAccountSetup(account.email);
            setStatus("Account connected. Syncing mail…");
            await onConnected(account);
            return;
          } catch (confirmError) {
            setMapping(discovered);
            setError(String(confirmError));
            setStatus(null);
            return;
          }
        }
        setMapping(discovered);
        setStatus("Review the mailbox mapping below, then confirm.");
      } catch (discoveryError) {
        setMapping({ proposals: [], selectable: [], labelContainers: [] });
        setError(`Saved, but mailbox discovery failed: ${String(discoveryError)}. You can skip mapping for now.`);
        setStatus(null);
      }
    } catch (e) {
      setError(String(e));
      setStatus(null);
    } finally {
      setBusy(false);
    }
  }

  return (
    savedAccount && mapping ? (
      <MailboxMappingReview
        email={savedAccount.email}
        labelStorage={labelStorage}
        labelContainer={labelContainer}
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
            } catch (e) {
              setError(String(e));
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
            } catch (e) {
              setError(String(e));
              setStatus(null);
            } finally {
              setBusy(false);
            }
          })();
        }}
      />
    ) : (
    <form
      className="imap-setup"
      data-shortcut-scope="modal"
      onSubmit={(event) => {
        event.preventDefault();
        void testAndSave();
      }}
    >
      <h2>{gmailAppPassword ? "Gmail with an App Password" : initialEmail ? "Set Up IMAP Account" : "Add an IMAP Account"}</h2>
      {gmailAppPassword ? (
        <div id={`${hintId}-app-password`} className="imap-app-password-guide">
          <p className="settings-hint">ThreeStrands connects directly to Gmail.</p>
          <ol className="imap-setup-steps">
            <li>Turn on 2-Step Verification in your Google Account.</li>
            <li>
              Create a 16-character App Password using{" "}
              <a href={GMAIL_APP_PASSWORD_HELP} onClick={(event) => {
                event.preventDefault();
                void openUrl(GMAIL_APP_PASSWORD_HELP).catch((reason) => setError(String(reason)));
              }}>Google’s app password instructions</a>.
            </li>
            <li>Enter your Gmail address and paste the password below.</li>
          </ol>
        </div>
      ) : (
        <>
          <p>Connect your server and choose which mailboxes to sync.</p>
          <p className="settings-hint">
            Outlook.com and most Microsoft 365 accounts block password IMAP sign-in and aren’t supported yet.
          </p>
        </>
      )}
      <fieldset className="imap-setup-fields" disabled={busy}>
        <label className="settings-field settings-field-row">
          <span>Email Address</span>
          <input
            ref={emailInput}
            type="email"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
            readOnly={initialEmail !== undefined}
            autoComplete="email"
            required
          />
        </label>
        {!gmailAppPassword && (
          <div className="account-provider-picker settings-field-offset" role="group" aria-label="Quick presets">
            <button type="button" className="btn" onClick={() => void runDiscovery()} disabled={busy || !email.trim()}>
              Find Settings Automatically
            </button>
            {IMAP_PRESETS.map((preset) => (
              <button
                key={preset.id}
                type="button"
                className="btn btn-sm"
                disabled={busy}
                onClick={() => applyPreset(preset)}
              >
                {preset.label}
              </button>
            ))}
          </div>
        )}

        <label className="settings-field settings-field-row">
          <span>{gmailAppPassword ? "App Password" : "Password"}</span>
          <input
            type="password"
            aria-describedby={gmailAppPassword ? `${hintId}-app-password` : undefined}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete="current-password"
            required
          />
        </label>

        {!gmailAppPassword && (
          <details
            className="settings-disclosure imap-server-disclosure"
            open={serverSettingsOpen}
            onToggle={(event) => setServerSettingsOpen(event.currentTarget.open)}
          >
            <summary>Server Settings</summary>
            <div className="settings-disclosure-body">
              <fieldset className="imap-server-settings">
                <legend>Incoming Mail (IMAP)</legend>
                <label className="settings-field settings-field-row">
                  <span>Host</span>
                  <input value={imapHost} onChange={(e) => setImapHost(e.target.value)} required />
                </label>
                <label className="settings-field settings-field-row">
                  <span>Port</span>
                  <input
                    type="number"
                    value={imapPort}
                    onChange={(e) => setImapPort(Number(e.target.value))}
                    required
                  />
                </label>
                <label className="settings-field settings-field-row">
                  <span>Security</span>
                  <select
                    value={imapSecurity}
                    onChange={(e) => {
                      const next = e.target.value as ImapSecurityMode;
                      setImapSecurity(next);
                      setImapPort(defaultPort(next, "imap"));
                    }}
                  >
                    {SECURITY_OPTIONS.map((option) => (
                      <option key={option.value} value={option.value}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="settings-field settings-field-row">
                  <span>Username</span>
                  <input value={imapUsername} aria-describedby={`${hintId}-imap-username`} onChange={(e) => setImapUsername(e.target.value)} />
                </label>
                <p id={`${hintId}-imap-username`} className="settings-hint settings-field-detail">Defaults to your email address.</p>
              </fieldset>

              <CertificateCheck kind="IMAP" host={imapHost} certificate={imapTrust}
                onProbe={() => void probeCertificate("imap")}
                onTrust={() => { if (imapTrust) setImapCertificate({ ...imapTrust, pin: imapTrust.probe.certificate.sha256Fingerprint }); }} />

              <fieldset className="imap-server-settings">
                <legend>Outgoing Mail (SMTP)</legend>
                <label className="settings-field settings-field-row">
                  <span>Host</span>
                  <input value={smtpHost} onChange={(e) => setSmtpHost(e.target.value)} required />
                </label>
                <label className="settings-field settings-field-row">
                  <span>Port</span>
                  <input
                    type="number"
                    value={smtpPort}
                    onChange={(e) => setSmtpPort(Number(e.target.value))}
                    required
                  />
                </label>
                <label className="settings-field settings-field-row">
                  <span>Security</span>
                  <select
                    value={smtpSecurity}
                    onChange={(e) => {
                      const next = e.target.value as ImapSecurityMode;
                      setSmtpSecurity(next);
                      setSmtpPort(defaultPort(next, "smtp"));
                    }}
                  >
                    {SECURITY_OPTIONS.map((option) => (
                      <option key={option.value} value={option.value}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="settings-field settings-field-row">
                  <span>Username</span>
                  <input value={smtpUsername} aria-describedby={`${hintId}-smtp-username`} onChange={(e) => setSmtpUsername(e.target.value)} />
                </label>
                <p id={`${hintId}-smtp-username`} className="settings-hint settings-field-detail">Defaults to your IMAP username.</p>
              </fieldset>

              <CertificateCheck kind="SMTP" host={smtpHost} certificate={smtpTrust}
                onProbe={() => void probeCertificate("smtp")}
                onTrust={() => { if (smtpTrust) setSmtpCertificate({ ...smtpTrust, pin: smtpTrust.probe.certificate.sha256Fingerprint }); }} />

              <fieldset className="imap-server-settings">
                <legend>Labels</legend>
                <label className="settings-field settings-field-row">
                  <span>Label Storage</span>
                  <select
                    value={labelStorage}
                    aria-describedby={`${hintId}-label-storage`}
                    onChange={(e) => setLabelStorage(e.target.value as ImapLabelStorage)}
                  >
                    <option value="folders">Label folders (under a container)</option>
                    <option value="keywords">IMAP keywords</option>
                    <option value="none">No user labels</option>
                  </select>
                </label>
                <p id={`${hintId}-label-storage`} className="settings-hint settings-field-detail">
                  Choose how your mail server stores labels. Most servers use folders.
                </p>
                {labelStorage === "folders" && (
                  <label className="settings-field settings-field-row">
                    <span>Container Mailbox</span>
                    <input value={labelContainer} placeholder="e.g. Labels" onChange={(e) => setLabelContainer(e.target.value)} />
                  </label>
                )}
              </fieldset>
            </div>
          </details>
        )}

        {missingServerSettings && (
          <p className="settings-hint settings-field-detail">
            Click Find Settings Automatically, pick a preset above, or open Server Settings to enter your server details.
          </p>
        )}

        <div className="imap-setup-actions settings-field-detail">
          <button
            type="submit"
            className="btn btn-primary"
            disabled={
              busy ||
              !email.trim() ||
              !imapHost.trim() ||
              !smtpHost.trim() ||
              !connectionPassword ||
              // A self-signed server must be trusted before we send the password.
              [imapTrust, smtpTrust].some((trust) => trust && !trust.probe.trustedByPlatform && !trust.pin)
            }
          >
            Test and Save
          </button>
          {onCancel && <button type="button" className="btn" onClick={onCancel}>Cancel</button>}
        </div>

      </fieldset>

      {status && <p className="imap-setup-status">{status}</p>}
      {error && (
        <p className="imap-setup-error" role="alert">
          {error}
        </p>
      )}
    </form>
    )
  );
}

export function CertificateCheck({ kind, host, certificate, onProbe, onTrust }: {
  kind: "IMAP" | "SMTP";
  host: string;
  certificate: CertificateState | null;
  onProbe(): void;
  onTrust(): void;
}) {
  const probe = certificate?.probe;
  return <section className="imap-certificate settings-field-detail" aria-label={`${kind} Certificate`}>
    <button type="button" className="btn" onClick={onProbe} disabled={!host.trim()}>
      Check {kind} Certificate
    </button>
    {probe && !probe.trustedByPlatform && <div className="imap-cert-trust">
      <h4>Review the {kind} Server's Certificate</h4>
      <p>Compare this fingerprint with the one your server reports before trusting it.</p>
      <dl>
        <dt>Server</dt><dd>{host}</dd>
        <dt>Subject</dt><dd>{probe.certificate.subject}</dd>
        <dt>Issuer</dt><dd>{probe.certificate.issuer}</dd>
        <dt>SHA-256 Fingerprint</dt><dd><code>{probe.certificate.sha256Fingerprint}</code></dd>
      </dl>
      <button type="button" className="btn" onClick={onTrust}
        disabled={certificate?.pin === probe.certificate.sha256Fingerprint}>
        {certificate?.pin === probe.certificate.sha256Fingerprint
          ? `${kind} Certificate Trusted` : `Trust This ${kind} Certificate for This Server`}
      </button>
    </div>}
  </section>;
}

const ROLE_LABELS: Record<ImapMailboxRole, string> = {
  sent: "Sent",
  archive: "Archive",
  drafts: "Drafts",
  trash: "Trash",
  junk: "Junk / Spam",
  all: "All Mail",
};
const ROLE_ORDER: ImapMailboxRole[] = ["sent", "archive", "drafts", "trash", "junk", "all"];

/** True when server discovery unambiguously identified every core folder. */
export function canAutoConfirmMapping(mapping: ImapMailboxMapping, gmailAppPassword: boolean): boolean {
  if (mapping.proposals.length === 0) return false;
  if (mapping.proposals.some((proposal) => proposal.source !== "special_use")) return false;
  if (gmailAppPassword && mapping.labelArchive === true) return true;
  const roles = new Set(mapping.proposals.map((proposal) => proposal.role));
  const hasArchive = mapping.labelArchive === true || roles.has("archive");
  return hasArchive && (["sent", "drafts", "trash", "junk"] as const).every((role) => roles.has(role));
}

function buildAutoConfirmCommit(
  email: string,
  mapping: ImapMailboxMapping,
  labelStorage: ImapLabelStorage,
  labelContainer: string,
) {
  const proposalFor = (role: ImapMailboxRole) =>
    mapping.proposals.find((proposal) => proposal.role === role);
  const labelArchive = mapping.labelArchive === true;
  const mailboxOverrides: Record<string, string> = {};
  for (const role of ROLE_ORDER) {
    if (role === "archive") continue;
    const value = proposalFor(role)?.mailbox;
    if (value) mailboxOverrides[role] = value;
  }
  return {
    email,
    archive: labelArchive ? null : proposalFor("archive")?.mailbox ?? null,
    createArchive: null,
    mailboxOverrides,
    labelContainer: labelStorage === "folders" ? labelContainer || null : null,
  };
}

/**
 * The discovery → review-mapping → confirm step (Phase 2 Slice 3).
 *
 * Shows each system role's proposed mailbox and whether it came from a
 * certain special-use attribute or a name GUESS the user should check, lets
 * the user override any role from the selectable-mailbox list, and offers
 * "Create a new Archive mailbox" when no Archive was found (the design's
 * default when nothing matches). Confirm persists the mapping; Skip finishes
 * setup without writing one (the account is already saved).
 */
export function MailboxMappingReview({
  email,
  labelStorage,
  labelContainer,
  mapping,
  busy,
  error,
  status,
  onConfirm,
  onSkip,
}: {
  email: string;
  labelStorage: ImapLabelStorage;
  labelContainer: string;
  mapping: ImapMailboxMapping;
  busy: boolean;
  error: string | null;
  status: string | null;
  onConfirm(commit: {
    email: string;
    archive: string | null;
    createArchive: string | null;
    mailboxOverrides: Record<string, string>;
    labelContainer: string | null;
  }): void;
  onSkip(): void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => { heading.current?.focus(); }, []);
  const proposalFor = (role: ImapMailboxRole) =>
    mapping.proposals.find((proposal) => proposal.role === role);
  // Per-role selected mailbox, seeded from the proposal; "" means not mapped.
  const [choices, setChoices] = useState<Record<string, string>>(() =>
    Object.fromEntries(ROLE_ORDER.map((role) => [role, proposalFor(role)?.mailbox ?? ""])),
  );
  // Archive-specific: when no Archive mailbox exists, offer to create one.
  const labelArchive = mapping.labelArchive === true;
  const [createArchive, setCreateArchive] = useState(() => !labelArchive && !proposalFor("archive"));
  const [newArchiveName, setNewArchiveName] = useState("Archive");
  const [chosenContainer, setChosenContainer] = useState(labelContainer);

  const selectableNames = mapping.selectable.map((mailbox) => mailbox.name);

  function confirm() {
    const mailboxOverrides: Record<string, string> = {};
    for (const role of ROLE_ORDER) {
      // Archive is carried in the dedicated `archive` field, not the overrides.
      if (role === "archive") continue;
      const value = choices[role];
      if (value) mailboxOverrides[role] = value;
    }
    const archiveChoice = choices.archive || null;
    onConfirm({
      email,
      archive: labelArchive || createArchive ? null : archiveChoice,
      createArchive: !labelArchive && createArchive ? newArchiveName || "Archive" : null,
      mailboxOverrides,
      labelContainer: labelStorage === "folders" ? chosenContainer || null : null,
    });
  }

  return (
    <section className="imap-mailbox-mapping" aria-label="Mailbox Mapping" data-shortcut-scope="modal">
      <h2 ref={heading} tabIndex={-1}>Map Your Mailboxes</h2>
      <p>
        Confirm which folders to use for your system mailboxes. Anything marked
        “best guess” is worth a quick check.
      </p>
      <dl>
        {ROLE_ORDER.filter((role) => !labelArchive || role !== "archive").map((role) => {
          const proposal = proposalFor(role);
          const isArchive = role === "archive";
          return (
            <div key={role} className="imap-mapping-row">
              <dt>{ROLE_LABELS[role]}</dt>
              <dd>
                <select
                  aria-label={`${ROLE_LABELS[role]} Mailbox`}
                  value={choices[role] ?? ""}
                  disabled={busy || (isArchive && createArchive)}
                  onChange={(e) => setChoices((prev) => ({ ...prev, [role]: e.target.value }))}
                >
                  <option value="">{isArchive ? "Choose a mailbox" : "Not mapped"}</option>
                  {selectableNames.map((name) => (
                    <option key={name} value={name}>
                      {name}
                    </option>
                  ))}
                </select>
                {proposal && (
                  <span className="imap-mapping-source">
                    {proposal.source === "special_use" ? "matched automatically" : "best guess — please check"}
                  </span>
                )}
                {role === "drafts" && !choices.drafts && (
                  <span className="imap-mapping-source">Without a Drafts mailbox, drafts stay on this computer.</span>
                )}
                {isArchive && (
                  <label className="imap-mapping-create">
                    <input
                      type="checkbox"
                      checked={createArchive}
                      disabled={busy}
                      onChange={(e) => setCreateArchive(e.target.checked)}
                    />
                    Create a New Archive Mailbox
                  </label>
                )}
                {isArchive && createArchive && (
                  <input
                    aria-label="New Archive Mailbox Name"
                    value={newArchiveName}
                    disabled={busy}
                    onChange={(e) => setNewArchiveName(e.target.value)}
                  />
                )}
              </dd>
            </div>
          );
        })}
      </dl>
      {labelStorage === "folders" && (
        <label className="settings-field settings-field-row">
          <span>Label Container Mailbox</span>
          <select value={chosenContainer} disabled={busy}
            onChange={(event) => setChosenContainer(event.target.value)}>
            <option value="">No label container</option>
            {chosenContainer && !mapping.labelContainers.some((mailbox) => mailbox.name === chosenContainer) && (
              <option value={chosenContainer}>{chosenContainer}</option>
            )}
            {mapping.labelContainers.map((mailbox) => (
              <option key={mailbox.name} value={mailbox.name}>{mailbox.name}</option>
            ))}
          </select>
        </label>
      )}
      {labelArchive && <p>Archiving keeps your mail and its other labels.</p>}
      <div className="imap-mapping-actions">
        <button type="button" className="btn btn-primary" onClick={confirm}
          disabled={busy || (!labelArchive && !createArchive && !choices.archive)}>
          Confirm Mapping
        </button>
        <button type="button" className="btn" onClick={() => void onSkip()} disabled={busy}>
          Skip for Now
        </button>
      </div>
      {status && <p className="imap-setup-status">{status}</p>}
      {error && (
        <p className="imap-setup-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
