import { useId, useState } from "react";
import { AccountMark } from "./AccountMark";
import type { GoogleOAuthClientSummary, ManagedOrgChannelSummary, OrganizationSummary, OrgSubscriptionSummary } from "./domain";
import { OrganizationCodeShare } from "./OrganizationCodeShare";
import { useSettingsOperation } from "./settingsOperations";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";

export function TeamSetupForm({ organization, clients, onPickLogo, onSave, onClose }: {
  organization?: OrganizationSummary;
  clients: GoogleOAuthClientSummary[];
  onPickLogo?: GoogleOAuthClientsState["pickOrganizationLogo"];
  onSave: NonNullable<GoogleOAuthClientsState["createManagedChannel"]>;
  onClose(): void;
}) {
  const { busy, error, run } = useSettingsOperation();
  const [logo, setLogo] = useState<string | null>(null);
  const [newOrgName, setNewOrgName] = useState("");
  const [newSourceKind, setNewSourceKind] = useState<"https" | "folder" | "s3">("https");
  const [newHttpsUrl, setNewHttpsUrl] = useState("");
  const [newBearerToken, setNewBearerToken] = useState("");
  const [newFolderPath, setNewFolderPath] = useState("");
  const [newS3Endpoint, setNewS3Endpoint] = useState("");
  const [newS3Region, setNewS3Region] = useState("auto");
  const [newS3Bucket, setNewS3Bucket] = useState("");
  const [newS3Prefix, setNewS3Prefix] = useState("");
  const [newS3AccessKeyId, setNewS3AccessKeyId] = useState("");
  const [newS3SecretAccessKey, setNewS3SecretAccessKey] = useState("");
  const [newEncrypted, setNewEncrypted] = useState(true);
  const [selectedClientIds, setSelectedClientIds] = useState<string[]>([]);
  const newOrgNameId = useId();
  const newSourceKindId = useId();
  const sourceHintId = useId();
  const newHttpsUrlId = useId();
  const newBearerId = useId();
  const newFolderId = useId();
  const newS3EndpointId = useId();
  const newS3RegionId = useId();
  const newS3BucketId = useId();
  const newS3PrefixId = useId();
  const newS3AccessId = useId();
  const newS3SecretId = useId();
  const logoHintId = useId();
  const logoPreview = logo ? `data:image/png;base64,${logo}` : organization?.logoDataUrl;

  return (
    <form className="org-channel-create-form" aria-label={organization ? `Team updates for ${organization.orgName}` : "Set Up a New Team"} onSubmit={(event) => {
      event.preventDefault();
      if (!organization && !newOrgName.trim()) return;
      run(async () => {
        await onSave({
          orgId: organization?.orgId,
          orgName: organization ? "" : newOrgName,
          logoPngBase64: logo ?? undefined,
          clientIds: selectedClientIds,
          encrypted: newEncrypted,
          sourceKind: newSourceKind,
          httpsUrl: newSourceKind === "https" ? newHttpsUrl : undefined,
          httpsBearerToken: newSourceKind === "https" && newBearerToken.trim() ? newBearerToken : undefined,
          folderPath: newSourceKind === "folder" ? newFolderPath : undefined,
          s3Endpoint: newSourceKind === "s3" ? newS3Endpoint : undefined,
          s3Region: newSourceKind === "s3" ? newS3Region : undefined,
          s3Bucket: newSourceKind === "s3" ? newS3Bucket : undefined,
          s3Prefix: newSourceKind === "s3" ? newS3Prefix : undefined,
          s3AccessKeyId: newSourceKind === "s3" ? newS3AccessKeyId : undefined,
          s3SecretAccessKey: newSourceKind === "s3" ? newS3SecretAccessKey : undefined,
        });
        onClose();
      });
    }}>
      <p className="settings-hint">Teammates who use your join code receive the logo and any Google sign-in setups you publish.</p>
      {organization ? null : (
        <div className="oauth-client-name-field">
          <label htmlFor={newOrgNameId}>Organization Name</label>
          <input id={newOrgNameId} value={newOrgName} autoFocus maxLength={80} disabled={busy}
            onChange={(event) => setNewOrgName(event.target.value)} />
        </div>
      )}
      {onPickLogo ? (
        <div className="team-setup-logo" role="group" aria-label="Organization Logo">
          <div className="oauth-client-picker-actions">
            {logoPreview ? (
              <span className="account-card-avatar organization-avatar" role="img" aria-label="Organization logo preview">
                <AccountMark name={organization?.orgName ?? newOrgName} logo={logoPreview} />
              </span>
            ) : null}
            <button type="button" className="btn btn-sm" disabled={busy} aria-describedby={logoHintId} onClick={() => run(async () => {
              const picked = await onPickLogo();
              if (picked) setLogo(picked);
            })}>{logoPreview ? "Change Logo…" : "Choose Logo…"}</button>
            {logo ? (
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => setLogo(null)}>
                {organization?.logoDataUrl ? "Use Saved Logo" : "Clear Logo Selection"}
              </button>
            ) : null}
          </div>
          <p id={logoHintId} className="settings-hint">Optional PNG, up to 128 KB and 512 × 512 pixels. Share it by publishing a team update after saving this setup.</p>
        </div>
      ) : null}
      <div className="oauth-client-name-field">
        <label htmlFor={newSourceKindId}>Where Teammates Get Updates</label>
        <select
          id={newSourceKindId}
          aria-describedby={sourceHintId}
          autoFocus={Boolean(organization)}
          value={newSourceKind}
          disabled={busy}
          onChange={(event) => setNewSourceKind(event.target.value as "https" | "folder" | "s3")}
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
      {newSourceKind === "https" ? (
        <>
          <div className="oauth-client-name-field">
            <label htmlFor={newHttpsUrlId}>Update File URL</label>
            <input
              id={newHttpsUrlId}
              type="url"
              value={newHttpsUrl}
              disabled={busy}
              placeholder="https://config.example.com/org-manifest.cbor"
              onChange={(event) => setNewHttpsUrl(event.target.value)}
            />
          </div>
          <div className="oauth-client-name-field">
            <label htmlFor={newBearerId}>Read-Only Bearer Token (Optional)</label>
            <input
              id={newBearerId}
              type="password"
              value={newBearerToken}
              disabled={busy}
              onChange={(event) => setNewBearerToken(event.target.value)}
            />
          </div>
        </>
      ) : null}
      {newSourceKind === "folder" ? (
        <div className="oauth-client-name-field">
          <label htmlFor={newFolderId}>Shared Folder or Update File Path</label>
          <input
            id={newFolderId}
            type="text"
            value={newFolderPath}
            disabled={busy}
            placeholder="/Volumes/Shared/ThreeStrandsOrg"
            onChange={(event) => setNewFolderPath(event.target.value)}
          />
        </div>
      ) : null}
      {newSourceKind === "s3" ? (
        <>
          <div className="oauth-client-name-field">
            <label htmlFor={newS3EndpointId}>S3 Endpoint</label>
            <input
              id={newS3EndpointId}
              type="url"
              value={newS3Endpoint}
              disabled={busy}
              placeholder="https://s3.us-east-1.amazonaws.com"
              onChange={(event) => setNewS3Endpoint(event.target.value)}
            />
          </div>
          <div className="oauth-client-name-field">
            <label htmlFor={newS3RegionId}>S3 Region</label>
            <input
              id={newS3RegionId}
              type="text"
              value={newS3Region}
              disabled={busy}
              onChange={(event) => setNewS3Region(event.target.value)}
            />
          </div>
          <div className="oauth-client-name-field">
            <label htmlFor={newS3BucketId}>S3 Bucket</label>
            <input
              id={newS3BucketId}
              type="text"
              value={newS3Bucket}
              disabled={busy}
              onChange={(event) => setNewS3Bucket(event.target.value)}
            />
          </div>
          <div className="oauth-client-name-field">
            <label htmlFor={newS3PrefixId}>Key Prefix (Optional)</label>
            <input
              id={newS3PrefixId}
              type="text"
              value={newS3Prefix}
              disabled={busy}
              onChange={(event) => setNewS3Prefix(event.target.value)}
            />
          </div>
          <div className="oauth-client-name-field">
            <label htmlFor={newS3AccessId}>Read-Only Access Key ID</label>
            <input
              id={newS3AccessId}
              type="text"
              value={newS3AccessKeyId}
              disabled={busy}
              onChange={(event) => setNewS3AccessKeyId(event.target.value)}
            />
          </div>
          <div className="oauth-client-name-field">
            <label htmlFor={newS3SecretId}>Read-Only Secret Access Key</label>
            <input
              id={newS3SecretId}
              type="password"
              value={newS3SecretAccessKey}
              disabled={busy}
              onChange={(event) => setNewS3SecretAccessKey(event.target.value)}
            />
          </div>
        </>
      ) : null}
      <GoogleSetupsToShare
        clients={clients}
        selectedIds={selectedClientIds}
        onChange={setSelectedClientIds}
        busy={busy}
      />
      <label className="org-channel-checkbox">
        <input
          type="checkbox"
          checked={newEncrypted}
          disabled={busy}
          onChange={(event) => setNewEncrypted(event.target.checked)}
        />
        <span>Encrypt the update file</span>
      </label>
      <div className="oauth-client-picker-actions">
        <button type="submit" className="btn btn-primary btn-sm" disabled={busy || (!organization && !newOrgName.trim())}>
          Save Team Setup
        </button>
        <button type="button" className="btn btn-sm" disabled={busy} onClick={onClose}>Cancel</button>
      </div>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </form>
  );
}

export function OrganizationSubscription({ subscription, settings }: {
  subscription: OrgSubscriptionSummary;
  settings: GoogleOAuthClientsState;
}) {
  const { busy, error, run } = useSettingsOperation();
  const { orgId, lastRevision, lastError, sourceSummary } = subscription;
  const { pollSubscription, unsubscribe } = settings;
  return (
    <div className="organization-updates" role="group" aria-label="Team updates from this organization">
      <div className="oauth-client-row-main">
        <div className="oauth-client-row-usage">
          {lastRevision > 0 ? `Team update version ${lastRevision}` : "Waiting for the first team update"}
          {lastError ? ` · Update failed: ${lastError}` : ""}
        </div>
        <details className="oauth-client-row-meta"><summary>Update Source</summary><code>{sourceSummary}</code></details>
      </div>
      <div className="oauth-client-row-actions">
        {pollSubscription ? (
          <button type="button" className="btn btn-sm" disabled={busy} onClick={() => run(() => pollSubscription(orgId))}>
            Check for Updates
          </button>
        ) : null}
        {unsubscribe ? (
          <button type="button" className="btn btn-sm btn-danger" disabled={busy} onClick={() => run(() => unsubscribe(orgId))}>
            Stop Team Updates
          </button>
        ) : null}
      </div>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </div>
  );
}

export function ManagedTeamUpdates({ channel, settings }: {
  channel: ManagedOrgChannelSummary;
  settings: GoogleOAuthClientsState;
}) {
  const { busy, error, run, setError } = useSettingsOperation();
  const [status, setStatus] = useState<string | null>(null);
  const [publishingClientIds, setPublishingClientIds] = useState<string[] | null>(null);
  const [rotateSigningKey, setRotateSigningKey] = useState(false);
  const [shared, setShared] = useState<{ code: string; includeGoogle: boolean } | null>(null);
  const [includeGoogle, setIncludeGoogle] = useState(true);
  const { orgId, orgName, sourceKind, sourceSummary, publishedRevision, clientIds, hasReadKey } = channel;
  const { clients, publishManagedChannel, exportManagedJoinCode, deleteManagedChannel } = settings;
  const needsFirstUpdate = publishedRevision === 0 && clientIds.length === 0;

  function share(include: boolean) {
    if (!exportManagedJoinCode) return;
    run(async () => {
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
          {` · Google setups (${clientIds.length}) · ${hasReadKey ? "Encrypted" : "Signed, unencrypted"}`}
        </div>
        <details className="oauth-client-row-meta"><summary>Update Source</summary><code>{sourceSummary}</code></details>
      </div>
      <div className="oauth-client-row-actions">
        {publishManagedChannel ? (
          <button type="button" className="btn btn-sm" aria-expanded={publishingClientIds !== null} disabled={busy} onClick={() => {
            setError(null);
            setRotateSigningKey(false);
            setPublishingClientIds(publishingClientIds ? null : clientIds.filter((id) => clients.some((client) => client.clientId === id)));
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
      {status ? <p className="organization-update-message settings-hint" role="status">{status}</p> : null}
      {error ? <p className="organization-update-message form-error" role="alert">{error}</p> : null}
      {publishingClientIds && publishManagedChannel ? (
        <div className="oauth-org-code-panel" role="group" aria-label={`Prepare update for ${orgName}`}>
          <GoogleSetupsToShare clients={clients} selectedIds={publishingClientIds} onChange={setPublishingClientIds} busy={busy} />
          <label className="org-channel-checkbox">
            <input type="checkbox" checked={rotateSigningKey} disabled={busy} onChange={(event) => setRotateSigningKey(event.target.checked)} />
            <span>Rotate the signing key with this update</span>
          </label>
          <div className="oauth-client-picker-actions">
            <button type="button" className="btn btn-sm btn-primary" disabled={busy} onClick={() => {
              setStatus(null);
              run(async () => {
                const result = await publishManagedChannel(orgId, publishingClientIds, rotateSigningKey);
                setPublishingClientIds(null);
                setStatus(sourceKind === "folder"
                  ? `Update saved to ${result.outputPath}.`
                  : `Update file saved to ${result.outputPath}. Upload it to the location configured for your team.`);
              });
            }}>{sourceKind === "folder" ? "Save to Shared Folder" : "Save Update File…"}</button>
            <button type="button" className="btn btn-sm" disabled={busy} onClick={() => setPublishingClientIds(null)}>Cancel</button>
          </div>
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
              <span>Include the current Google sign-in setup in this code</span>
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
}: {
  clients: GoogleOAuthClientSummary[];
  selectedIds: string[];
  onChange(ids: string[]): void;
  busy: boolean;
}) {
  const visibleClients = clients.filter((client) => client.secretAvailable || selectedIds.includes(client.clientId));
  if (visibleClients.length === 0) return null;
  return (
    <fieldset className="oauth-client-choices">
      <legend>Google Sign-in Setups to Share (optional)</legend>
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
    </fieldset>
  );
}
