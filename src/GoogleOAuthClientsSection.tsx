import { CircleAlert } from "lucide-react";
import { useId, useState } from "react";
import type {
  CreateManagedOrgChannelRequest,
  GoogleOAuthClientSummary,
  ManagedOrgChannelSummary,
  OrganizationSummary,
  OrgSubscriptionSummary,
  ParsedGoogleOAuthFile,
  PublishOrgManifestResult,
} from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { QrCodeSvg } from "./QrCodeSvg";

export function GoogleOAuthClientsSection({
  clients,
  organizations = [],
  subscriptions = [],
  managedChannels = [],
  onPickFile,
  onStageOrgCode,
  onSaveStaged,
  onCancelStaged,
  onRename,
  onDelete,
  onExportOrgCode,
  onPollSubscription,
  onUnsubscribe,
  onCreateManagedChannel,
  onPublishManagedChannel,
  onExportManagedJoinCode,
  onDeleteManagedChannel,
}: {
  clients: GoogleOAuthClientSummary[];
  organizations?: OrganizationSummary[];
  subscriptions?: OrgSubscriptionSummary[];
  managedChannels?: ManagedOrgChannelSummary[];
  onPickFile(): Promise<ParsedGoogleOAuthFile | null>;
  onStageOrgCode(code: string): Promise<ParsedGoogleOAuthFile>;
  onSaveStaged(displayName: string): Promise<GoogleOAuthClientSummary | null>;
  onCancelStaged(): Promise<void>;
  onRename(clientId: string, displayName: string): Promise<GoogleOAuthClientSummary>;
  onDelete(clientId: string): Promise<void>;
  onExportOrgCode(clientId: string, orgName?: string): Promise<string>;
  onPollSubscription?(orgId: string): Promise<OrgSubscriptionSummary>;
  onUnsubscribe?(orgId: string): Promise<void>;
  onCreateManagedChannel?(request: CreateManagedOrgChannelRequest): Promise<ManagedOrgChannelSummary>;
  onPublishManagedChannel?(
    orgId: string,
    clientIds?: string[],
    rotateSigningKey?: boolean,
  ): Promise<PublishOrgManifestResult>;
  onExportManagedJoinCode?(orgId: string, includeInlineOAuth: boolean): Promise<string>;
  onDeleteManagedChannel?(orgId: string): Promise<void>;
}) {
  const [staged, setStaged] = useState<ParsedGoogleOAuthFile | null>(null);
  const [stagedName, setStagedName] = useState("");
  const [importingOrgCode, setImportingOrgCode] = useState(false);
  const [orgCodeInput, setOrgCodeInput] = useState("");
  const [orgCodeRevealed, setOrgCodeRevealed] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [exportedFor, setExportedFor] = useState<{ kind: "client" | "channel"; id: string; label: string; code: string } | null>(null);
  const [exportRevealed, setExportRevealed] = useState(false);
  const [exportCopied, setExportCopied] = useState(false);
  const [includeInlineOAuth, setIncludeInlineOAuth] = useState(true);

  const [creatingChannel, setCreatingChannel] = useState(false);
  const [newOrgId, setNewOrgId] = useState("");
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
  const [publishingClientIds, setPublishingClientIds] = useState<string[]>([]);
  const [publishingOrgId, setPublishingOrgId] = useState<string | null>(null);
  const [rotateSigningKey, setRotateSigningKey] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const orgCodeFieldId = useId();
  const orgCodeHintId = useId();
  const newOrgIdField = useId();
  const newOrgNameId = useId();
  const newSourceKindId = useId();
  const newHttpsUrlId = useId();
  const newBearerId = useId();
  const newFolderId = useId();
  const newS3EndpointId = useId();
  const newS3RegionId = useId();
  const newS3BucketId = useId();
  const newS3PrefixId = useId();
  const newS3AccessId = useId();
  const newS3SecretId = useId();

  const localOrganizations = organizations.filter((org) => !org.managesUpdates && !org.receivesUpdates);

  const handleImport = async () => {
    setError(null);
    setStatusMessage(null);
    setBusy(true);
    try {
      const parsed = await onPickFile();
      if (parsed) {
        setImportingOrgCode(false);
        setCreatingChannel(false);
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
    setStatusMessage(null);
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
    setStatusMessage(null);
    setBusy(true);
    try {
      await onSaveStaged(stagedName);
      if (staged?.isLiveChannel) setStatusMessage("Team updates are on. Choose which mail accounts to link above.");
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
      if (exportedFor?.kind === "client" && exportedFor.id === clientId) {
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
    setBusy(true);
    try {
      const code = await onExportOrgCode(client.clientId);
      setExportedFor({ kind: "client", id: client.clientId, label: client.displayName, code });
      setExportRevealed(false);
      setExportCopied(false);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleCreateChannel = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!onCreateManagedChannel) return;
    setError(null);
    setStatusMessage(null);
    setBusy(true);
    try {
      await onCreateManagedChannel({
        orgId: newOrgId || undefined,
        orgName: newOrgName,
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
      setCreatingChannel(false);
      setNewOrgId("");
      setNewOrgName("");
      setNewHttpsUrl("");
      setNewBearerToken("");
      setNewFolderPath("");
      setNewS3Endpoint("");
      setNewS3Bucket("");
      setNewS3Prefix("");
      setNewS3AccessKeyId("");
      setNewS3SecretAccessKey("");
      setSelectedClientIds([]);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handlePublishChannel = async (channel: ManagedOrgChannelSummary) => {
    if (!onPublishManagedChannel) return;
    setError(null);
    setStatusMessage(null);
    setBusy(true);
    try {
      const result = await onPublishManagedChannel(channel.orgId, publishingClientIds, rotateSigningKey);
      setPublishingOrgId(null);
      setRotateSigningKey(false);
      setStatusMessage(
        channel.sourceKind === "folder"
          ? `Update saved to ${result.outputPath}.`
          : `Update file saved to ${result.outputPath}. Upload it to the location configured for your team.`,
      );
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleExportChannelCode = async (
    channel: ManagedOrgChannelSummary,
    inlineOAuth: boolean,
  ) => {
    if (!onExportManagedJoinCode) return;
    setError(null);
    setBusy(true);
    try {
      const code = await onExportManagedJoinCode(channel.orgId, inlineOAuth);
      setExportedFor({ kind: "channel", id: channel.orgId, label: channel.orgName, code });
      if (channel.clientIds.length > 0) setIncludeInlineOAuth(inlineOAuth);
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

  const renderExportPanel = (
    code: string,
    label: string,
    hint: string,
    extraControls?: React.ReactNode,
  ) => (
    <div className="oauth-org-code-panel" role="group" aria-label={`Organization join code for ${label}`}>
      <QrCodeSvg value={code} label={`QR code for ${label}`} />
      <div className="sync-join-code-row">
        <input
          type={exportRevealed ? "text" : "password"}
          className="sync-join-code"
          readOnly
          aria-label="Organization Join Code"
          value={code}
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
      {extraControls}
      <p className="settings-hint">{hint}</p>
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
  );

  return (
    <div className="oauth-clients-section">
      <div className="oauth-clients-header">
        <div>
          <h4>Join Codes and Team Updates</h4>
          <p className="settings-hint">
            Use your administrator’s join code to receive team updates. Import a Google setup file
            to connect work Gmail or Google Calendar. Sign-in credentials are stored on this device.
          </p>
        </div>
        <div className="oauth-clients-header-actions">
          {onCreateManagedChannel ? (
            <button
              type="button"
              className="btn btn-sm"
              disabled={busy}
              onClick={() => {
                setError(null);
                setStatusMessage(null);
                setImportingOrgCode(false);
                setCreatingChannel(!creatingChannel);
              }}
            >
              Set Up Team Updates…
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-sm"
            disabled={busy}
            onClick={() => {
              setError(null);
              setStatusMessage(null);
              setCreatingChannel(false);
              setImportingOrgCode((open) => !open);
            }}
          >
            Use a Join Code…
          </button>
          <button type="button" className="btn btn-sm" disabled={busy} onClick={handleImport}>
            Import Setup File…
          </button>
        </div>
      </div>

      {statusMessage ? (
        <p className="settings-hint" role="status">{statusMessage}</p>
      ) : null}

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
              Paste the organization join code your administrator shared.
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

      {creatingChannel && !staged && onCreateManagedChannel ? (
        <form className="org-channel-create-form" onSubmit={handleCreateChannel}>
          <p className="settings-hint">
            Share an organization logo and, if needed, Google sign-in updates. After teammates
            use your join code, ThreeStrands will check for updates you publish.
          </p>
          {localOrganizations.length > 0 ? (
            <div className="oauth-client-name-field">
              <label htmlFor={newOrgIdField}>Organization</label>
              <select id={newOrgIdField} value={newOrgId} disabled={busy} onChange={(event) => setNewOrgId(event.target.value)}>
                <option value="">Add a new organization</option>
                {localOrganizations.map((org) => <option key={org.orgId} value={org.orgId}>{org.orgName}</option>)}
              </select>
            </div>
          ) : null}
          {!newOrgId ? <div className="oauth-client-name-field">
            <label htmlFor={newOrgNameId}>Organization Name</label>
            <input
              id={newOrgNameId}
              type="text"
              value={newOrgName}
              maxLength={80}
              disabled={busy}
              placeholder="Acme Corp"
              onChange={(event) => setNewOrgName(event.target.value)}
            />
          </div> : null}
          <div className="oauth-client-name-field">
            <label htmlFor={newSourceKindId}>Where Teammates Get Updates</label>
            <select
              id={newSourceKindId}
              value={newSourceKind}
              disabled={busy}
              onChange={(event) => setNewSourceKind(event.target.value as "https" | "folder" | "s3")}
            >
              <option value="https">HTTPS URL</option>
              <option value="folder">Shared Folder / Path</option>
              <option value="s3">S3 / R2 Bucket</option>
            </select>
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
            <button
              type="submit"
              className="btn btn-primary btn-sm"
              disabled={busy || (!newOrgId && !newOrgName.trim())}
            >
              Save Team Setup
            </button>
            <button
              type="button"
              className="btn btn-sm"
              disabled={busy}
              onClick={() => {
                setError(null);
                setCreatingChannel(false);
              }}
            >
              Cancel
            </button>
          </div>
        </form>
      ) : null}

      {staged ? (
        <form className="oauth-client-picker oauth-client-stage" onSubmit={handleSaveStaged}>
          {staged.isLiveChannel ? (
            <p className="settings-hint">
              ThreeStrands will check for team updates from your organization.
            </p>
          ) : null}
          {staged.sourceSummary ? (
            <p className="settings-hint" role="status">
              Update location <code>{staged.sourceSummary}</code>
            </p>
          ) : null}
          {staged.channelNotice ? (
            <p className="settings-hint" role="status">{staged.channelNotice}</p>
          ) : null}
          {staged.hasInlineOAuth !== false && staged.clientId ? (
            <p className="oauth-client-id-preview" title={staged.clientId}>
              Client ID: <code>{staged.clientId}</code>
            </p>
          ) : null}
          <div className="oauth-client-name-field">
            <label htmlFor="oauth-client-import-name">
              {staged.isLiveChannel ? "Organization Name" : "Setup Name"}
            </label>
            <input
              id="oauth-client-import-name"
              type="text"
              value={stagedName}
              maxLength={staged.isLiveChannel ? 80 : 200}
              disabled={busy}
              onChange={(event) => setStagedName(event.target.value)}
            />
          </div>
          <div className="oauth-client-picker-actions">
            <button type="submit" className="btn btn-primary btn-sm" disabled={busy || !stagedName.trim()}>
              {staged.isLiveChannel ? "Enable Team Updates" : "Save Setup"}
            </button>
            <button type="button" className="btn btn-sm" disabled={busy} onClick={handleCancelStaged}>
              Cancel
            </button>
          </div>
        </form>
      ) : null}

      <div className="org-channels-subsection">
        <h5>Google Workspace Setup</h5>
      </div>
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
            const showingExport = exportedFor?.kind === "client" && exportedFor.id === client.clientId;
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
                      <button type="button" className="btn btn-sm btn-primary" disabled={busy} onClick={handleImport}>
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
                      Share Join Code…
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
                      title={inUse ? "Disconnect linked accounts or change their Google setup first" : "Remove Google setup"}
                      onClick={() => handleDelete(client.clientId)}
                    >
                      Remove
                    </button>
                  </div>
                ) : null}
                {showingExport
                  ? renderExportPanel(
                      exportedFor.code,
                      client.displayName,
                      "Share this code or QR code privately with teammates so they can use this Google setup.",
                    )
                  : null}
              </li>
            );
          })}
        </ul>
      )}

      {subscriptions.length > 0 ? (
        <div className="org-channels-subsection">
          <h5>Updates From Your Organization</h5>
          <ul className="oauth-clients-list">
            {subscriptions.map((sub) => (
              <li className="oauth-client-row" key={sub.orgId}>
                <div className="oauth-client-row-main">
                  <div className="oauth-client-row-title">
                    <strong>{sub.orgName}</strong>
                  </div>
                  <div className="oauth-client-row-meta">
                    <code>{sub.sourceSummary}</code>
                  </div>
                  <div className="oauth-client-row-usage">
                    {`Update version ${sub.lastRevision}`}
                    {sub.lastError ? ` · Error: ${sub.lastError}` : ""}
                  </div>
                </div>
                <div className="oauth-client-row-actions">
                  {onPollSubscription ? (
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={async () => {
                        setError(null);
                        setBusy(true);
                        try {
                          await onPollSubscription(sub.orgId);
                        } catch (reason) {
                          setError(errorMessage(reason));
                        } finally {
                          setBusy(false);
                        }
                      }}
                    >
                      Check for Updates
                    </button>
                  ) : null}
                  {onUnsubscribe ? (
                    <button
                      type="button"
                      className="btn btn-sm btn-danger"
                      disabled={busy}
                      onClick={async () => {
                        setError(null);
                        setBusy(true);
                        try {
                          await onUnsubscribe(sub.orgId);
                        } catch (reason) {
                          setError(errorMessage(reason));
                        } finally {
                          setBusy(false);
                        }
                      }}
                    >
                      Stop Team Updates
                    </button>
                  ) : null}
                </div>
              </li>
            ))}
          </ul>
        </div>
      ) : null}

      {managedChannels.length > 0 ? (
        <div className="org-channels-subsection">
          <h5>Team Setups You Manage</h5>
          <ul className="oauth-clients-list">
            {managedChannels.map((channel) => {
              const showingExport = exportedFor?.kind === "channel" && exportedFor.id === channel.orgId;
              const showingPublish = publishingOrgId === channel.orgId;
              const needsFirstUpdate = channel.publishedRevision === 0 && channel.clientIds.length === 0;
              return (
                <li className="oauth-client-row" key={channel.orgId}>
                  <div className="oauth-client-row-main">
                    <div className="oauth-client-row-title">
                      <strong>{channel.orgName}</strong>
                    </div>
                    <div className="oauth-client-row-meta">
                      <code>{channel.sourceSummary}</code>
                    </div>
                    <div className="oauth-client-row-usage">
                      {`Published version ${channel.publishedRevision} · Google setups (${channel.clientIds.length})`}
                      {channel.hasReadKey ? " · Encrypted" : " · Signed, unencrypted"}
                    </div>
                  </div>
                  <div className="oauth-client-row-actions">
                    {onPublishManagedChannel ? (
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={busy}
                        onClick={() => {
                          setError(null);
                          setRotateSigningKey(false);
                          setPublishingClientIds(channel.clientIds.filter((id) => clients.some((client) => client.clientId === id)));
                          setPublishingOrgId((current) =>
                            current === channel.orgId ? null : channel.orgId,
                          );
                        }}
                      >
                        Prepare Update…
                      </button>
                    ) : null}
                    {onExportManagedJoinCode ? (
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={busy || needsFirstUpdate}
                        title={needsFirstUpdate ? "Save the first team update before sharing its join code." : undefined}
                        onClick={() => handleExportChannelCode(channel, channel.clientIds.length > 0 && includeInlineOAuth)}
                      >
                        Share Team Join Code…
                      </button>
                    ) : null}
                    {onDeleteManagedChannel ? (
                      <button
                        type="button"
                        className="btn btn-sm btn-danger"
                        disabled={busy}
                        onClick={async () => {
                          setError(null);
                          setBusy(true);
                          try {
                            await onDeleteManagedChannel(channel.orgId);
                            if (exportedFor?.kind === "channel" && exportedFor.id === channel.orgId) {
                              setExportedFor(null);
                            }
                          } catch (reason) {
                            setError(errorMessage(reason));
                          } finally {
                            setBusy(false);
                          }
                        }}
                      >
                        Delete
                      </button>
                    ) : null}
                  </div>
                  {showingPublish && onPublishManagedChannel ? (
                    <div className="oauth-org-code-panel" role="group" aria-label={`Prepare update for ${channel.orgName}`}>
                      <GoogleSetupsToShare clients={clients} selectedIds={publishingClientIds}
                        onChange={setPublishingClientIds} busy={busy} />
                      <label className="org-channel-checkbox">
                        <input
                          type="checkbox"
                          checked={rotateSigningKey}
                          disabled={busy}
                          onChange={(event) => setRotateSigningKey(event.target.checked)}
                        />
                        <span>Rotate the signing key with this update</span>
                      </label>
                      <div className="oauth-client-picker-actions">
                        <button
                          type="button"
                          className="btn btn-sm btn-primary"
                          disabled={busy}
                          onClick={() => handlePublishChannel(channel)}
                        >
                          {channel.sourceKind === "folder" ? "Save to Shared Folder" : "Save Update File…"}
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={busy}
                          onClick={() => setPublishingOrgId(null)}
                        >
                          Cancel
                        </button>
                      </div>
                    </div>
                  ) : null}
                  {showingExport
                    ? renderExportPanel(
                        exportedFor.code,
                        channel.orgName,
                        "Share this code or QR code privately with teammates so they can receive updates from your organization.",
                        channel.clientIds.length > 0 ? <label className="org-channel-checkbox">
                          <input
                            type="checkbox"
                            checked={includeInlineOAuth}
                            disabled={busy}
                            onChange={(event) =>
                              void handleExportChannelCode(channel, event.target.checked)
                            }
                          />
                          <span>Include the current Google sign-in setup in this code</span>
                        </label> : undefined,
                      )
                    : null}
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}

      {error ? <p className="form-error" role="alert">{error}</p> : null}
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
