import { useId, useRef, useState } from "react";
import { AccountMark } from "./AccountMark";
import { formatDateTime } from "./dateFormatting";
import { GoogleSetupImportForm, type GoogleSetupImport } from "./GoogleSetupImport";
import type { GoogleOAuthClientSummary, ManagedOrgChannelSummary, OrganizationSummary, OrgSubscriptionSummary } from "./domain";
import { InlineConfirm } from "./InlineConfirm";
import { OrganizationCodeShare } from "./OrganizationCodeShare";
import { useSettingsOperation } from "./settingsOperations";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import type { TeamSetupDraft } from "./useTeamSetupDraft";

export function TeamSetupForm({ organization, clients, setup, setupImport }: {
  organization?: OrganizationSummary;
  clients: GoogleOAuthClientSummary[];
  setup: TeamSetupDraft;
  setupImport: GoogleSetupImport;
}) {
  const { draft, pending, error, errorKey, update, chooseLogo, close, save } = setup;
  const importTarget = `team-draft:${organization?.orgId ?? ""}`;
  const busy = setup.busy || setupImport.fileImportActive(importTarget);
  const newOrgNameId = useId();
  const newSourceKindId = useId();
  const sourceHintId = useId();
  const newHttpsUrlId = useId();
  const httpsHintId = useId();
  const newBearerId = useId();
  const newFolderId = useId();
  const newS3EndpointId = useId();
  const newS3RegionId = useId();
  const newS3BucketId = useId();
  const newS3PrefixId = useId();
  const newS3AccessId = useId();
  const newS3SecretId = useId();
  const logoHintId = useId();
  if (!draft) return null;
  const logoPreview = draft.logoPngBase64 ? `data:image/png;base64,${draft.logoPngBase64}` : organization?.logoDataUrl;

  return (
    <div className="org-team-setup">
      <form noValidate className="org-channel-create-form" aria-label={organization ? `Team updates for ${organization.orgName}` : "Set Up a New Team"} onSubmit={(event) => {
        event.preventDefault();
        if (!busy) save();
      }}>
        <p className="settings-hint">Teammates who use your join code receive the logo and any Google sign-in setups you publish.</p>
        {organization ? null : (
          <div className="oauth-client-name-field">
            <label htmlFor={newOrgNameId}>Organization Name</label>
            <input id={newOrgNameId} value={draft.orgName} autoFocus maxLength={80} disabled={busy}
              onChange={(event) => update({ orgName: event.target.value })} />
          </div>
        )}
        {chooseLogo ? (
          <div className="team-setup-logo" role="group" aria-label="Organization Logo">
            <div className="oauth-client-picker-actions">
              {logoPreview ? (
                <span className="account-card-avatar organization-avatar" role="img" aria-label="Organization logo preview">
                  <AccountMark name={organization?.orgName ?? draft.orgName} logo={logoPreview} />
                </span>
              ) : null}
              <button type="button" className="btn btn-sm" disabled={busy} aria-describedby={logoHintId} onClick={chooseLogo}>{logoPreview ? "Change Logo…" : "Choose Logo…"}</button>
              {draft.logoPngBase64 ? (
                <button type="button" className="btn btn-sm" disabled={busy} onClick={() => update({ logoPngBase64: undefined })}>
                  {organization?.logoDataUrl ? "Use Saved Logo" : "Clear Logo Selection"}
                </button>
              ) : null}
            </div>
            {pending === "logo" ? <p className="settings-hint" role="status">Waiting for the logo chooser…</p> : null}
            {errorKey === "logo" ? <p className="form-error" role="alert">{error}</p> : null}
            <p id={logoHintId} className="settings-hint">Optional PNG, up to 128 KB and 512 × 512 pixels. Share it by publishing a team update after saving this setup.</p>
          </div>
        ) : null}
        <div className="oauth-client-name-field">
          <label htmlFor={newSourceKindId}>Where Teammates Get Updates</label>
          <select
            id={newSourceKindId}
            aria-describedby={sourceHintId}
            autoFocus={Boolean(organization)}
            value={draft.sourceKind}
            disabled={busy}
            onChange={(event) => update({ sourceKind: event.target.value as "https" | "folder" | "s3" })}
          >
            <option value="https">HTTPS URL</option>
            <option value="folder">Shared Folder / Path</option>
            <option value="s3">S3 / R2 Bucket</option>
          </select>
          <p className="settings-hint" id={sourceHintId}>
            Choose a location your teammates can read. ThreeStrands can save updates to a shared folder.
            For HTTPS and S3, upload each prepared update file to that location.
          </p>
        </div>
        {draft.sourceKind === "https" ? (
          <>
            <div className="oauth-client-name-field">
              <label htmlFor={newHttpsUrlId}>Update File URL</label>
              <input
                id={newHttpsUrlId}
                aria-describedby={httpsHintId}
                type="url"
                value={draft.httpsUrl ?? ""}
                disabled={busy}
                placeholder="https://config.example.com/org-manifest.cbor"
                onChange={(event) => update({ httpsUrl: event.target.value })}
              />
              <p className="settings-hint" id={httpsHintId}>
                Enter the HTTPS address that will serve the update file directly. You can upload the file after saving team setup.
              </p>
            </div>
            <div className="oauth-client-name-field">
              <label htmlFor={newBearerId}>Read-Only Bearer Token (Optional)</label>
              <input
                id={newBearerId}
                type="password"
                value={draft.httpsBearerToken ?? ""}
                disabled={busy}
                onChange={(event) => update({ httpsBearerToken: event.target.value })}
              />
            </div>
          </>
        ) : null}
        {draft.sourceKind === "folder" ? (
          <div className="oauth-client-name-field">
            <label htmlFor={newFolderId}>Shared Folder or Update File Path</label>
            <input
              id={newFolderId}
              type="text"
              value={draft.folderPath ?? ""}
              disabled={busy}
              placeholder="/Volumes/Shared/ThreeStrandsOrg"
              onChange={(event) => update({ folderPath: event.target.value })}
            />
          </div>
        ) : null}
        {draft.sourceKind === "s3" ? (
          <>
            <div className="oauth-client-name-field">
              <label htmlFor={newS3EndpointId}>S3 Endpoint</label>
              <input
                id={newS3EndpointId}
                type="url"
                value={draft.s3Endpoint ?? ""}
                disabled={busy}
                placeholder="https://s3.us-east-1.amazonaws.com"
                onChange={(event) => update({ s3Endpoint: event.target.value })}
              />
            </div>
            <div className="oauth-client-name-field">
              <label htmlFor={newS3RegionId}>S3 Region</label>
              <input
                id={newS3RegionId}
                type="text"
                value={draft.s3Region ?? ""}
                disabled={busy}
                onChange={(event) => update({ s3Region: event.target.value })}
              />
            </div>
            <div className="oauth-client-name-field">
              <label htmlFor={newS3BucketId}>S3 Bucket</label>
              <input
                id={newS3BucketId}
                type="text"
                value={draft.s3Bucket ?? ""}
                disabled={busy}
                onChange={(event) => update({ s3Bucket: event.target.value })}
              />
            </div>
            <div className="oauth-client-name-field">
              <label htmlFor={newS3PrefixId}>Key Prefix (Optional)</label>
              <input
                id={newS3PrefixId}
                type="text"
                value={draft.s3Prefix ?? ""}
                disabled={busy}
                onChange={(event) => update({ s3Prefix: event.target.value })}
              />
            </div>
            <div className="oauth-client-name-field">
              <label htmlFor={newS3AccessId}>Read-Only Access Key ID</label>
              <input
                id={newS3AccessId}
                type="text"
                value={draft.s3AccessKeyId ?? ""}
                disabled={busy}
                onChange={(event) => update({ s3AccessKeyId: event.target.value })}
              />
            </div>
            <div className="oauth-client-name-field">
              <label htmlFor={newS3SecretId}>Read-Only Secret Access Key</label>
              <input
                id={newS3SecretId}
                type="password"
                value={draft.s3SecretAccessKey ?? ""}
                disabled={busy}
                onChange={(event) => update({ s3SecretAccessKey: event.target.value })}
              />
            </div>
          </>
        ) : null}
        <GoogleSetupsToShare
          clients={clients}
          selectedIds={draft.clientIds}
          onChange={(clientIds) => update({ clientIds })}
          busy={busy}
          setupImport={setupImport}
          importTarget={importTarget}
        />
        <label className="org-channel-checkbox">
          <input
            type="checkbox"
            checked={draft.encrypted}
            disabled={busy}
            onChange={(event) => update({ encrypted: event.target.checked })}
          />
          <span>Encrypt the update file</span>
        </label>
        <div className="oauth-client-picker-actions">
          <button type="submit" className="btn btn-primary btn-sm" disabled={busy || (!organization && !draft.orgName.trim())}>
            {pending === "save" ? "Saving Team Setup…" : "Save Team Setup"}
          </button>
          <button type="button" className="btn btn-sm" disabled={busy} onClick={close}>Cancel</button>
        </div>
        {pending === "save" ? <p className="settings-hint" role="status">Saving team setup on this device…</p> : null}
        {errorKey === "save" ? <p className="form-error" role="alert">{error}</p> : null}
      </form>
      <GoogleSetupImportForm source="file" setupImport={setupImport} target={importTarget} onSaved={(client) => {
        update({ clientIds: [...new Set([...draft.clientIds, client.clientId])] });
      }} />
    </div>
  );
}

export function OrganizationSubscription({ subscription, settings }: {
  subscription: OrgSubscriptionSummary;
  settings: Pick<GoogleOAuthClientsState, "pollSubscription" | "unsubscribe">;
}) {
  const { busy, pending, error, errorKey, runFor, setError } = useSettingsOperation();
  const [updatedRevision, setUpdatedRevision] = useState<number | null>(null);
  const [confirmingStop, setConfirmingStop] = useState(false);
  const stopButton = useRef<HTMLButtonElement>(null);
  const { orgId, lastRevision, lastPolledAt, lastError, sourceSummary } = subscription;
  const { pollSubscription, unsubscribe } = settings;
  const lastCheckedAt = lastError ? null : lastPolledAt;
  const checkError = errorKey === "check" ? error : lastError;
  let status = "Waiting for the first team update";
  if (lastRevision > 0) status = lastCheckedAt ? "Up to date" : "Team updates enabled";
  if (updatedRevision === lastRevision) status = "Team update applied";
  if (checkError) status = "Update check failed";
  if (pending === "check") status = "Checking for updates…";

  return (
    <div className="organization-updates" role="group" aria-label="Team updates from this organization">
      <div className="organization-update-status">
        <div role="status" aria-label="Team update status">{status}</div>
        <div className="oauth-client-row-usage">
          {lastCheckedAt && (
            <>Last checked <time dateTime={lastCheckedAt}>{formatDateTime(new Date(lastCheckedAt))}</time></>
          )}
          {lastCheckedAt && lastRevision > 0 ? " · " : null}
          {lastRevision > 0 ? `Version ${lastRevision}` : null}
        </div>
      </div>
      {pending !== "check" && checkError ? (
        <p className="organization-update-message form-error" role="alert">{checkError}</p>
      ) : null}
      <div className="oauth-client-row-actions">
        {pollSubscription ? (
          <button type="button" className="btn btn-primary btn-sm" disabled={busy || confirmingStop} onClick={() => {
            setUpdatedRevision(null);
            runFor("check", async () => {
              const result = await pollSubscription(orgId);
              if (result.lastRevision > lastRevision) setUpdatedRevision(result.lastRevision);
            });
          }}>
            Check for Updates
          </button>
        ) : null}
        {unsubscribe ? (
          <button ref={stopButton} type="button" className="btn-link organization-update-stop" aria-expanded={confirmingStop}
            disabled={busy} onClick={() => setConfirmingStop(true)}>
            Stop Team Updates…
          </button>
        ) : null}
      </div>
      {confirmingStop && unsubscribe ? (
        <InlineConfirm ariaLabel="Confirm stopping team updates" title="Stop team updates on this device?" stacked
          focusCancel cancelLabel="Cancel" disabled={busy} onCancel={() => {
            setConfirmingStop(false);
            if (errorKey === "stop") setError(null);
            stopButton.current?.focus();
          }}
          actions={[{ label: "Stop Team Updates", className: "btn btn-danger", onClick: () => runFor("stop", async () => {
            await unsubscribe(orgId);
            setConfirmingStop(false);
          }) }]}>
          You’ll need a team join code to receive updates again.
          {errorKey === "stop" && <p className="form-error" role="alert">{error}</p>}
        </InlineConfirm>
      ) : null}
      <SubscriptionUpdateSource key={sourceSummary} summary={sourceSummary} />
    </div>
  );
}

function SubscriptionUpdateSource({ summary }: { summary: string }) {
  const [copyFeedback, setCopyFeedback] = useState("");
  const source = summary.replace(/^HTTPS · (?=https:\/\/)/i, "");
  return (
    <details className="oauth-client-row-meta organization-update-source">
      <summary>Update Source</summary>
      <div className="organization-update-source-row">
        <code>{source}</code>
        <button type="button" className="btn btn-sm" onClick={async () => {
          try {
            await navigator.clipboard.writeText(source);
            setCopyFeedback("Source copied.");
          } catch {
            setCopyFeedback("Couldn’t copy the source.");
          }
        }}>Copy Source</button>
      </div>
      <div role="status">{copyFeedback}</div>
    </details>
  );
}

export function ManagedTeamUpdates({ channel, settings, setupImport }: {
  channel: ManagedOrgChannelSummary;
  settings: GoogleOAuthClientsState;
  setupImport: GoogleSetupImport;
}) {
  const { busy: operating, pending, error, run, runFor, setError } = useSettingsOperation();
  const [status, setStatus] = useState<string | null>(null);
  const [publishingClientIds, setPublishingClientIds] = useState<string[] | null>(null);
  const [rotateSigningKey, setRotateSigningKey] = useState(false);
  const [shared, setShared] = useState<{ code: string; includeGoogle: boolean } | null>(null);
  const [includeGoogle, setIncludeGoogle] = useState(true);
  const { orgId, orgName, sourceKind, sourceSummary, publishedRevision, clientIds, hasReadKey } = channel;
  const { clients, publishManagedChannel, exportManagedJoinCode, deleteManagedChannel } = settings;
  const busy = operating || setupImport.fileImportActive(orgId);
  const needsFirstUpdate = publishedRevision === 0 && clientIds.length === 0;
  const teamSetups = clientIds.map((id) => clients.find((client) => client.clientId === id));
  const setupNames = teamSetups.map((client) => client?.displayName ?? "Setup unavailable on this device");

  function share(include: boolean) {
    if (!exportManagedJoinCode) return;
    setStatus(null);
    runFor("share", async () => {
      const code = await exportManagedJoinCode(orgId, include);
      setShared({ code, includeGoogle: include });
      if (clientIds.length > 0) setIncludeGoogle(include);
    });
  }

  return (
    <div className="organization-updates" role="group" aria-label="Team updates you manage">
      <div className="oauth-client-row-main">
        <div className="oauth-client-row-usage">
          {publishedRevision > 0 ? `Published version ${publishedRevision}` : "No updates published yet"}
          {` · ${hasReadKey ? "Encrypted" : "Signed, unencrypted"}`}
        </div>
        <div className="oauth-client-row-usage">
          <strong>Google sign-in for this team</strong>
          {setupNames.length > 0 ? ` · ${setupNames.join(", ")}` : " · None selected"}
        </div>
        <details className="oauth-client-row-meta"><summary>Update Source</summary><code>{sourceSummary}</code></details>
      </div>
      <div className="oauth-client-row-actions">
        {publishManagedChannel ? (
          <button type="button" className="btn btn-sm" aria-expanded={publishingClientIds !== null} disabled={busy} onClick={() => {
            setError(null);
            setRotateSigningKey(false);
            setPublishingClientIds(publishingClientIds ? null : clientIds);
          }}>Prepare Update…</button>
        ) : null}
        {exportManagedJoinCode ? (
          <button type="button" className="btn btn-sm" disabled={busy || needsFirstUpdate}
            title={needsFirstUpdate ? "Save the first team update before sharing its join code." : undefined}
            onClick={() => share(clientIds.length > 0 && includeGoogle)}>Share Team Join Code…</button>
        ) : null}
        {deleteManagedChannel ? (
          <button type="button" className="btn btn-sm btn-danger" disabled={busy} onClick={() => run(async () => {
            await deleteManagedChannel(orgId);
            setShared(null);
            setPublishingClientIds(null);
            setStatus(null);
          })}>Delete Team Setup</button>
        ) : null}
      </div>
      {pending === "share" ? (
        <p className="organization-update-message settings-hint" role="status">Preparing the team join code…</p>
      ) : null}
      {status ? <p className="organization-update-message settings-hint" role="status">{status}</p> : null}
      {error ? <p className="organization-update-message form-error" role="alert">{error}</p> : null}
      {publishingClientIds && publishManagedChannel ? (
        <div className="oauth-org-code-panel" role="group" aria-label={`Prepare update for ${orgName}`}>
          <GoogleSetupsToShare clients={clients} selectedIds={publishingClientIds} onChange={setPublishingClientIds}
            busy={busy} setupImport={setupImport} importTarget={orgId} />
          <GoogleSetupImportForm source="file" setupImport={setupImport} target={orgId} onSaved={(client) => {
            setPublishingClientIds((ids) => ids && [...new Set([...ids, client.clientId])]);
          }} />
          <label className="org-channel-checkbox">
            <input type="checkbox" checked={rotateSigningKey} disabled={busy} onChange={(event) => setRotateSigningKey(event.target.checked)} />
            <span>Rotate the signing key with this update</span>
          </label>
          <div className="oauth-client-picker-actions">
            <button type="button" className="btn btn-sm btn-primary" disabled={busy} onClick={() => {
              setStatus(null);
              runFor("publish", async () => {
                const result = await publishManagedChannel(orgId, publishingClientIds, rotateSigningKey);
                setPublishingClientIds(null);
                setShared(null);
                setStatus(sourceKind === "folder"
                  ? `Update saved to ${result.outputPath}.`
                  : `Update file saved to ${result.outputPath}. Upload it to the location configured for your team.`);
              });
            }}>{sourceKind === "folder" ? "Save to Shared Folder" : "Save Update File…"}</button>
            <button type="button" className="btn btn-sm" disabled={busy} onClick={() => setPublishingClientIds(null)}>Cancel</button>
          </div>
          {pending === "publish" ? <p className="settings-hint" role="status">Preparing the update file…</p> : null}
        </div>
      ) : null}
      {shared ? (
        <OrganizationCodeShare
          code={shared.code}
          label={orgName}
          hint="Share this code or QR code privately with teammates so they can receive updates from your organization."
          onDone={() => setShared(null)}
        >
          {clientIds.length > 0 ? (
            <label className="org-channel-checkbox">
              <input type="checkbox" checked={shared.includeGoogle} disabled={busy} onChange={(event) => share(event.target.checked)} />
              <span>Include {teamSetups[0]?.displayName ?? "the first Google sign-in setup"} in this code</span>
            </label>
          ) : null}
        </OrganizationCodeShare>
      ) : null}
    </div>
  );
}

function GoogleSetupsToShare({
  clients,
  selectedIds,
  onChange,
  busy,
  setupImport,
  importTarget,
}: {
  clients: GoogleOAuthClientSummary[];
  selectedIds: string[];
  onChange(ids: string[]): void;
  busy: boolean;
  setupImport: GoogleSetupImport;
  importTarget: string;
}) {
  const visibleClients = clients.filter((client) => client.secretAvailable || selectedIds.includes(client.clientId));
  const missingIds = selectedIds.filter((id) => !clients.some((client) => client.clientId === id));
  return (
    <fieldset className="oauth-client-choices">
      <legend>Google Sign-in Setups to Share (optional)</legend>
      <p className="settings-hint">Choose a saved setup or import the Google Cloud desktop app JSON for this team.</p>
      {visibleClients.map((client) => (
        <label className="org-channel-checkbox" key={client.clientId}>
          <input type="checkbox" checked={selectedIds.includes(client.clientId)} disabled={busy}
            onChange={(event) => onChange(event.target.checked
              ? [...selectedIds, client.clientId]
              : selectedIds.filter((id) => id !== client.clientId))}
          />
          <span>{client.displayName}{client.secretAvailable ? "" : " (setup file needed)"}</span>
        </label>
      ))}
      {missingIds.map((id) => (
        <label className="org-channel-checkbox" key={id}>
          <input type="checkbox" checked disabled={busy} onChange={() => onChange(selectedIds.filter((selected) => selected !== id))} />
          <span>{id} (setup file needed)</span>
        </label>
      ))}
      <button type="button" className="btn btn-sm"
        disabled={busy || setupImport.busy || setupImport.flow?.step === "review"}
        onClick={() => setupImport.pickFile(importTarget)}>
        Import Google Setup for This Team…
      </button>
    </fieldset>
  );
}
