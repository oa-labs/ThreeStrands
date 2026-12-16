import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink } from "lucide-react";
import { AttachmentIcon } from "./AttachmentIcon";
import { attachmentSharingClient, type SharedLinkSummary, type SharingStatus } from "./attachmentSharingClient";
import { copyTextWhenReady } from "./copyTextWhenReady";
import { formatCompactDate, formatDateTime } from "./dateFormatting";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { InlineConfirm } from "./InlineConfirm";
import { NOTES_CHANGED } from "./noteMutations";
import { notePublishingClient, type NotePublication, type PublishingDestination, type PublishingSettings } from "./notePublishingClient";
import { formatAttachmentSize, formatShareLinkExpiry } from "./threadPresentation";
import { EMPTY_S3_CREDENTIALS, S3CredentialFields, s3CredentialsComplete, s3CredentialsFromDraft } from "./SyncConnectors";
import { Disclosure, formatTimeUntil } from "./syncSettingsParts";

const EMPTY_DESTINATION: PublishingDestination = {
  storage: { endpoint: "", region: "", bucket: "", prefix: "published-notes", pathStyle: false },
  publicBaseUrl: "",
};

const STORAGE_FIELDS = [
  ["endpoint", "S3 Endpoint URL", "https://s3.us-east-1.amazonaws.com"],
  ["region", "Region", "us-east-1"],
  ["bucket", "Bucket", "my-published-notes"],
  ["prefix", "Folder in the Bucket", "published-notes"],
] as const;

const SHARING_STATUS_TEXT: Record<SharingStatus["state"], string> = {
  ready: "Share links are ready: a shared file is uploaded to your storage, and every link stops working after 1, 3, or 7 days.",
  unchecked: "The first file you share runs a privacy check that the shared-files folder is not public.",
  unconfigured: "Set up an S3-compatible publishing destination to share files as links.",
  unsupported: "Share links need an S3-compatible publishing destination.",
  failed: "Share links are not ready: the privacy check failed.",
};

function withoutTrailingSlashes(value: string): string {
  return value.replace(/\/+$/, "");
}

function withoutBorderSlashes(value: string): string {
  return value.replace(/^\/+|\/+$/g, "");
}

/**
 * Whether the form's destination is the saved one. The backend compares
 * the validated destination, so trailing slashes the form cannot see
 * must not read as a change (which would ask about stopping shared
 * links for a save that changes nothing).
 */
function destinationsEqual(saved: PublishingDestination, candidate: PublishingDestination): boolean {
  return withoutTrailingSlashes(saved.publicBaseUrl) === withoutTrailingSlashes(candidate.publicBaseUrl)
    && withoutTrailingSlashes(saved.storage.endpoint) === withoutTrailingSlashes(candidate.storage.endpoint)
    && saved.storage.region === candidate.storage.region
    && saved.storage.bucket === candidate.storage.bucket
    && withoutBorderSlashes(saved.storage.prefix ?? "") === withoutBorderSlashes(candidate.storage.prefix ?? "")
    && Boolean(saved.storage.pathStyle) === Boolean(candidate.storage.pathStyle)
    && (saved.storage.label ?? null) === (candidate.storage.label ?? null);
}

/** Compact S3 target summary for the destination card (e.g. `my-bucket/published-notes · s3.us-east-1.amazonaws.com`). */
function formatStorageTarget(destination: PublishingDestination): string {
  const prefix = withoutBorderSlashes(destination.storage.prefix ?? "");
  const path = prefix ? `${destination.storage.bucket}/${prefix}` : destination.storage.bucket;
  try {
    const host = new URL(destination.storage.endpoint).host;
    return host ? `${path} · ${host}` : path;
  } catch {
    return path;
  }
}

/** Public URL path and optional publish date for a managed public note. */
function formatPublicationMeta(page: NotePublication): string {
  const displayUrl = page.url.replace(/^https?:\/\//, "");
  if (!page.publishedAt) return displayUrl;
  const parsed = Date.parse(page.publishedAt);
  if (!Number.isFinite(parsed)) return displayUrl;
  return `${displayUrl} · Published ${formatCompactDate(new Date(parsed))}`;
}

type SharedLinkLifecycle = "live" | "expired-stored" | "expired" | "stopped";

/**
 * How a Shared Links row stands. A copy deleted after its expiry ran out is
 * "expired"; one removed while still live is "stopped". A row past its expiry
 * but not yet cleaned up is "expired-stored" so it remains stoppable.
 */
function sharedLinkLifecycle(link: SharedLinkSummary, now: number): SharedLinkLifecycle {
  const storedUntil = Date.parse(link.storedUntil);
  if (link.deletedAt) return storedUntil <= Date.parse(link.deletedAt) ? "expired" : "stopped";
  return storedUntil <= now ? "expired-stored" : "live";
}

function formatSharedLinkMeta(link: SharedLinkSummary, lifecycle: SharedLinkLifecycle, now: number): string {
  const size = formatAttachmentSize(link.size);
  if (lifecycle === "live") {
    const until = formatTimeUntil(link.storedUntil, now);
    const exact = formatDateTime(new Date(link.storedUntil));
    return until === "now" ? `${size} · Expires ${exact}` : `${size} · Expires ${until} · ${exact}`;
  }
  if (lifecycle === "expired-stored") {
    return `${size} · Stored copy awaiting cleanup`;
  }
  const verb = lifecycle === "expired" ? "Expired" : "Stopped";
  const timestamp = link.deletedAt ? Date.parse(link.deletedAt) : Number.NaN;
  return Number.isFinite(timestamp)
    ? `${size} · ${verb} ${formatDateTime(new Date(timestamp))}`
    : `${size} · ${verb}`;
}

function sharingStatusBadge(state: SharingStatus["state"]): { label: string; modifier: string } | null {
  switch (state) {
    case "ready": return { label: "Ready", modifier: "ready" };
    case "unchecked": return { label: "Check pending", modifier: "neutral" };
    case "failed": return { label: "Check failed", modifier: "error" };
    default: return null;
  }
}

export function NotePublishingSettings() {
  const [settings, setSettings] = useState<PublishingSettings | null>(null);
  const [destination, setDestination] = useState(EMPTY_DESTINATION);
  const [credentials, setCredentials] = useState(EMPTY_S3_CREDENTIALS);
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [confirmNoteId, setConfirmNoteId] = useState<string | null>(null);
  const [sharingStatus, setSharingStatus] = useState<SharingStatus | null>(null);
  const [sharedLinks, setSharedLinks] = useState<SharedLinkSummary[]>([]);
  const [confirmStopId, setConfirmStopId] = useState<string | null>(null);
  const [confirmDestinationKey, setConfirmDestinationKey] = useState<string | null>(null);
  const [sharingBusy, setSharingBusy] = useState(false);
  const [copiedLinkId, setCopiedLinkId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);
  const available = notePublishingClient.available();
  useEffect(() => () => {
    if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
  }, []);
  useEffect(() => {
    if (!available) return;
    let active = true;
    void notePublishingClient.settings().then((value) => {
      if (active) {
        setSettings(value);
      }
    }, (reason) => { if (active) setError(errorMessage(reason)); });
    return () => { active = false; };
  }, [available]);
  const loadSharing = useCallback(async () => {
    const [nextStatus, links] = await Promise.all([
      attachmentSharingClient.status(),
      attachmentSharingClient.list(),
    ]);
    setSharingStatus(nextStatus);
    setSharedLinks(links);
  }, []);
  useEffect(() => {
    if (!available) return;
    let active = true;
    void loadSharing().catch((reason) => { if (active) setError(errorMessage(reason)); });
    return () => { active = false; };
  }, [available, loadSharing]);
  if (!available) return null;

  const locked = Boolean(settings?.publications.length);
  const ready = STORAGE_FIELDS.every(([key]) => destination.storage[key].trim()) &&
    destination.publicBaseUrl.trim() && s3CredentialsComplete(credentials);
  const candidateDestination: PublishingDestination = destination;
  const candidateDestinationKey = JSON.stringify(candidateDestination);
  const savedDestination = settings?.destination ?? null;
  const destinationChanged = savedDestination !== null && !destinationsEqual(savedDestination, candidateDestination);
  // Stored copies are the rows not yet deleted, matching the backend:
  // an expired copy awaiting cleanup still blocks a destination change.
  const storedSharedLinkCount = sharedLinks.filter((link) => !link.deletedAt).length;
  const showDestinationConfirm = destinationChanged && storedSharedLinkCount > 0
    && confirmDestinationKey === candidateDestinationKey;
  const performSave = async (stopSharedLinks: boolean) => {
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const saved = await notePublishingClient.saveDestination(
        candidateDestination,
        s3CredentialsFromDraft(credentials),
        stopSharedLinks,
      );
      setSettings(saved);
      setEditing(false);
      setConfirmDestinationKey(null);
      setCredentials(EMPTY_S3_CREDENTIALS);
      setStatus("Publishing destination saved.");
      await loadSharing().catch((reason) => setError(errorMessage(reason)));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || busy) return;
    if (destinationChanged && storedSharedLinkCount > 0 && !showDestinationConfirm) {
      setConfirmDestinationKey(candidateDestinationKey);
      setError(null);
      setStatus(null);
      return;
    }
    await performSave(showDestinationConfirm);
  };

  const unpublish = async (noteId: string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      await notePublishingClient.unpublish(noteId);
      window.dispatchEvent(new CustomEvent(NOTES_CHANGED, { detail: noteId }));
      setSettings((value) => value && { ...value, publications: value.publications.filter((page) => page.noteId !== noteId) });
      setConfirmNoteId(null);
      setStatus("Public copy removed from storage. Cached copies may take time to expire.");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const copySharedLink = async (link: SharedLinkSummary) => {
    if (sharingBusy) return;
    setSharingBusy(true);
    setError(null);
    setStatus(null);
    try {
      const reissued = attachmentSharingClient.reissue(link.id, null);
      const copied = copyTextWhenReady(reissued.then((value) => value.url));
      copied.catch(() => undefined);
      const issued = await reissued;
      await copied;
      setCopiedLinkId(link.id);
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedLinkId((current) => current === link.id ? null : current);
        copyTimerRef.current = null;
      }, 2500);
      setStatus(`Link copied · expires ${formatShareLinkExpiry(issued.linkExpiresAt)}`);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setSharingBusy(false);
    }
  };

  const stopSharing = async (link: SharedLinkSummary) => {
    if (sharingBusy) return;
    setSharingBusy(true);
    setError(null);
    setStatus(null);
    try {
      await attachmentSharingClient.stop(link.id);
      setConfirmStopId(null);
      setCopiedLinkId((current) => current === link.id ? null : current);
      await loadSharing();
      setStatus(`Stopped sharing ${link.filename}.`);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setSharingBusy(false);
    }
  };

  const now = Date.now();
  const activeSharedLinks = sharedLinks.filter((link) => !link.deletedAt);
  const pastSharedLinks = sharedLinks.filter((link) => Boolean(link.deletedAt));
  const statusBadge = sharingStatus ? sharingStatusBadge(sharingStatus.state) : null;

  const renderSharedLinkRow = (link: SharedLinkSummary) => {
    const lifecycle = sharedLinkLifecycle(link, now);
    const live = lifecycle === "live";
    const inactive = lifecycle === "expired" || lifecycle === "stopped";
    const copied = copiedLinkId === link.id;
    return <li key={link.id} className={`note-publishing-item${inactive ? " note-publishing-item--inactive" : ""}`}>
      <div className="note-publishing-item-row">
        <span className="note-publishing-file-icon" aria-hidden="true">
          <AttachmentIcon filename={link.filename} size="sm" />
        </span>
        <div className="note-publishing-item-main">
          <div className="note-publishing-item-title">
            <strong className="note-publishing-filename" title={link.filename}>{link.filename}</strong>
            {lifecycle === "expired-stored" ? <span className="note-publishing-badge note-publishing-badge--warning">Expired</span> : null}
            {lifecycle === "expired" ? <span className="note-publishing-badge note-publishing-badge--neutral">Expired</span> : null}
            {lifecycle === "stopped" ? <span className="note-publishing-badge note-publishing-badge--neutral">Stopped</span> : null}
          </div>
          <span className="note-publishing-item-meta">{formatSharedLinkMeta(link, lifecycle, now)}</span>
        </div>
        {!link.deletedAt ? <div className="note-publishing-item-actions">
          {live ? <button type="button" className={`btn btn-sm${copied ? " note-publishing-copied" : ""}`} disabled={sharingBusy}
            aria-label={`Copy Link for ${link.filename}`} onClick={() => void copySharedLink(link)}>
            {copied ? <><Check size={ICON_SIZE.sm} aria-hidden="true" />Copied</> : <><Copy size={ICON_SIZE.sm} aria-hidden="true" />Copy Link</>}
          </button> : null}
          {confirmStopId !== link.id ? <button type="button" className="btn btn-sm btn-danger" disabled={sharingBusy}
            aria-label={`Stop Sharing ${link.filename}`} onClick={() => setConfirmStopId(link.id)}>Stop Sharing</button> : null}
        </div> : null}
      </div>
      {confirmStopId === link.id ? <InlineConfirm ariaLabel="Stop sharing" stacked title={`Stop sharing “${link.filename}”?`}
        focusCancel cancelLabel="Cancel" onCancel={() => setConfirmStopId(null)} disabled={sharingBusy}
        actions={[{ label: "Stop Sharing", className: "btn-danger", onClick: () => void stopSharing(link) }]}>
        Anyone with a link to this file will no longer be able to download it. The stored copy is deleted from your storage.
      </InlineConfirm> : null}
    </li>;
  };

  return <section className="settings-section note-publishing" aria-label="Note publishing">
    <h3>Publishing</h3>
    {settings && !editing ? <div className="note-publishing-card">
      <div className="note-publishing-card-row">
        <div className="note-publishing-item-main">
          {settings.destination ? <>
            <strong className="note-publishing-folder">{settings.destination.publicBaseUrl}</strong>
            <span className="note-publishing-item-meta">{formatStorageTarget(settings.destination)}</span>
          </> : <>
            <strong className="note-publishing-folder">No publishing destination</strong>
            <span className="note-publishing-item-meta">Publish individual notes to your own storage.</span>
          </>}
        </div>
        <div className="note-publishing-item-actions">
          <button type="button" className="btn btn-sm" disabled={busy} onClick={() => {
            setDestination(settings.destination ?? EMPTY_DESTINATION);
            setCredentials(EMPTY_S3_CREDENTIALS);
            setConfirmDestinationKey(null);
            setError(null);
            setStatus(null);
            setEditing(true);
          }}>{settings.destination ? locked ? "Update Access Key" : "Edit Destination" : "Set Up Publishing"}</button>
        </div>
      </div>
    </div> : null}
    {editing ? <form className="note-publishing-settings-form" onSubmit={(event) => void save(event)}>
      {locked ? <p className="settings-hint">Unpublish all managed pages to change the destination.</p> : null}
      {!locked ? <>
        <p className="settings-hint">Use a dedicated publishing folder and an access key that can write and delete objects only in that folder.</p>
        {STORAGE_FIELDS.map(([key, label, placeholder]) => <label className="settings-field" key={key}>
          <span>{label}</span>
          <input type={key === "endpoint" ? "url" : "text"} required spellCheck={false} disabled={busy} placeholder={placeholder}
            value={destination.storage[key]} onChange={(event) => {
              const value = event.target.value;
              setDestination((current) => ({ ...current, storage: { ...current.storage, [key]: value } }));
            }} />
        </label>)}
        <label className="settings-field">
          <span>Public Folder URL</span>
          <input type="url" required spellCheck={false} disabled={busy} placeholder="https://notes.example.com/published-notes"
            aria-describedby="note-publishing-public-url-hint" value={destination.publicBaseUrl}
            onChange={(event) => setDestination({ ...destination, publicBaseUrl: event.target.value })} />
        </label>
        <p id="note-publishing-public-url-hint" className="settings-hint">The HTTPS address that serves this folder. Use your configured CloudFront URL or custom domain. A file called page.html in the folder should open at this address followed by /page.html.</p>
        <Disclosure summary="Advanced">
          <label className="settings-checkbox">
            <input type="checkbox" checked={destination.storage.pathStyle} disabled={busy}
              onChange={(event) => setDestination({ ...destination, storage: { ...destination.storage, pathStyle: event.target.checked } })} />
            <span>Use path-style addressing</span>
          </label>
        </Disclosure>
      </> : null}
      <S3CredentialFields value={credentials} disabled={busy} onChange={setCredentials} />
      <p className="settings-hint">Publishing credentials are saved in this device’s credential store.</p>
      <div className="settings-row">
        <button type="button" className="btn" disabled={busy} onClick={() => { setEditing(false); setConfirmDestinationKey(null); setCredentials(EMPTY_S3_CREDENTIALS); setError(null); }}>Cancel</button>
        <button type="submit" className="btn btn-primary" disabled={busy || !ready}>Save Publishing Destination</button>
      </div>
      {showDestinationConfirm ? <InlineConfirm ariaLabel="Change publishing destination" stacked
        title={`Changing the destination stops ${storedSharedLinkCount} shared ${storedSharedLinkCount === 1 ? "link" : "links"}.`}
        focusCancel cancelLabel="Cancel" onCancel={() => setConfirmDestinationKey(null)} disabled={busy}
        actions={[{ label: "Stop Sharing and Change", className: "btn-danger", onClick: () => void performSave(true) }]}>
        Anyone with those links can no longer download the files. Their stored copies are deleted from the old destination before the new one is saved.
      </InlineConfirm> : null}
    </form> : null}
    {settings?.publications.length ? <div className="note-publishing-group">
      <div className="note-publishing-group-header">
        <h4>Published Notes <span className="note-publishing-count">{settings.publications.length}</span></h4>
      </div>
      <ul className="note-publication-list" aria-label="Managed public notes">
        {settings.publications.map((page) => <li key={page.noteId} className="note-publishing-item">
          <div className="note-publishing-item-row">
            <div className="note-publishing-item-main">
              <div className="note-publishing-item-title">
                <strong className="note-publishing-filename" title={page.title}>{page.title}</strong>
                {page.publishedAt ? null : <span className="note-publishing-badge note-publishing-badge--warning">Upload unconfirmed</span>}
              </div>
              <span className="note-publishing-item-meta">{formatPublicationMeta(page)}</span>
            </div>
            <div className="note-publishing-item-actions">
              {page.publishedAt ? <button type="button" className="btn btn-sm" disabled={busy} aria-label={`Open Public Link for ${page.title}`}
                onClick={() => void openUrl(page.url).catch((reason) => setError(errorMessage(reason)))}>
                <ExternalLink size={ICON_SIZE.sm} aria-hidden="true" />Open Link
              </button> : null}
              {confirmNoteId !== page.noteId ? <button type="button" className="btn btn-sm btn-danger" disabled={busy || editing} aria-label={`Unpublish ${page.title}`}
                onClick={() => setConfirmNoteId(page.noteId)}>Unpublish</button> : null}
            </div>
          </div>
          {confirmNoteId === page.noteId ? <InlineConfirm ariaLabel="Unpublish note" stacked title={`Remove the public copy of “${page.title}”?`}
            focusCancel cancelLabel="Cancel" onCancel={() => setConfirmNoteId(null)} disabled={busy}
            actions={[{ label: "Unpublish", className: "btn-danger", onClick: () => void unpublish(page.noteId) }]}>
            The page and included attachments will be removed from your publishing storage.
          </InlineConfirm> : null}
        </li>)}
      </ul>
    </div> : null}
    {sharingStatus || sharedLinks.length ? <div className="note-publishing-group">
      <div className="note-publishing-group-header">
        <h4>Shared File Links{activeSharedLinks.length > 0 ? <> <span className="note-publishing-count">{activeSharedLinks.length}</span></> : null}</h4>
        {statusBadge ? <span className={`note-publishing-badge note-publishing-badge--${statusBadge.modifier}`}>{statusBadge.label}</span> : null}
      </div>
      {sharingStatus ? (
        sharingStatus.state === "failed"
          ? <p className="note-publishing-notice note-publishing-notice--error">{sharingStatus.message ?? SHARING_STATUS_TEXT.failed}</p>
          : sharingStatus.state === "unsupported"
            ? <p className="note-publishing-notice">{sharingStatus.message ?? SHARING_STATUS_TEXT.unsupported}</p>
            : <p className="settings-hint">{sharingStatus.message ?? SHARING_STATUS_TEXT[sharingStatus.state]}</p>
      ) : null}
      {activeSharedLinks.length ? <ul className="note-publication-list" aria-label="Shared Links">
        {activeSharedLinks.map(renderSharedLinkRow)}
      </ul> : null}
      {pastSharedLinks.length ? <Disclosure summary={`Past links (${pastSharedLinks.length})`} className="note-publishing-past">
        <ul className="note-publication-list" aria-label="Past shared links">
          {pastSharedLinks.map(renderSharedLinkRow)}
        </ul>
      </Disclosure> : null}
    </div> : null}
    {status ? <p role="status" className="settings-hint">{status}</p> : null}
    {error ? <p role="alert" className="form-error">{error}</p> : null}
  </section>;
}
