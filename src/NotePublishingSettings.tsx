import { useCallback, useEffect, useState, type FormEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { attachmentSharingClient, type SharedLinkSummary, type SharingStatus } from "./attachmentSharingClient";
import { copyTextWhenReady } from "./copyTextWhenReady";
import { formatDateTime } from "./dateFormatting";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { NOTES_CHANGED } from "./noteMutations";
import { notePublishingClient, type PublishingDestination, type PublishingSettings } from "./notePublishingClient";
import { formatAttachmentSize, formatShareLinkExpiry } from "./threadPresentation";
import { EMPTY_S3_CREDENTIALS, S3CredentialFields, s3CredentialsComplete, s3CredentialsFromDraft } from "./SyncConnectors";
import { Disclosure } from "./syncSettingsParts";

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

/**
 * How a Shared Links row ended, or when its stored copy goes. A copy deleted
 * after its expiry ran out is "Expired"; one removed while still live is
 * "Stopped". A row past its expiry but not yet cleaned up is also "Expired".
 */
function sharedLinkExpiryLabel(link: SharedLinkSummary): string {
  const storedUntil = Date.parse(link.storedUntil);
  if (link.deletedAt) return storedUntil <= Date.parse(link.deletedAt) ? "Expired" : "Stopped";
  return storedUntil <= Date.now() ? "Expired" : formatDateTime(new Date(link.storedUntil));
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
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const available = notePublishingClient.available();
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
      await loadSharing();
      setStatus(`Stopped sharing ${link.filename}.`);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setSharingBusy(false);
    }
  };

  return <section className="settings-section" aria-label="Note publishing">
    <h3>Publishing</h3>
    {settings && !editing ? <div className="settings-row">
      <p className="settings-hint note-publishing-folder">{settings.destination?.publicBaseUrl ?? "Publish individual notes to your own storage."}</p>
      <button type="button" className="btn" disabled={busy} onClick={() => {
        setDestination(settings.destination ?? EMPTY_DESTINATION);
        setCredentials(EMPTY_S3_CREDENTIALS);
        setConfirmDestinationKey(null);
        setError(null);
        setStatus(null);
        setEditing(true);
      }}>{settings.destination ? locked ? "Update Access Key" : "Edit Destination" : "Set Up Publishing"}</button>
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
      {showDestinationConfirm ? <InlineConfirm ariaLabel="Change publishing destination"
        title={`Changing the destination stops ${storedSharedLinkCount} shared ${storedSharedLinkCount === 1 ? "link" : "links"}.`}
        focusCancel cancelLabel="Cancel" onCancel={() => setConfirmDestinationKey(null)} disabled={busy}
        actions={[{ label: "Stop Sharing and Change", onClick: () => void performSave(true) }]}>
        Anyone with those links can no longer download the files. Their stored copies are deleted from the old destination before the new one is saved.
      </InlineConfirm> : null}
    </form> : null}
    {settings?.publications.length ? <ul className="note-publication-list" aria-label="Managed public notes">
      {settings.publications.map((page) => <li key={page.noteId}>
        <div className="settings-row">
          <span>{page.title}{page.publishedAt ? "" : " (upload unconfirmed)"}</span>
          {page.publishedAt ? <button type="button" className="btn" disabled={busy} aria-label={`Open Public Link for ${page.title}`}
            onClick={() => void openUrl(page.url).catch((reason) => setError(errorMessage(reason)))}>Open Public Link</button> : null}
          {confirmNoteId !== page.noteId ? <button type="button" className="btn" disabled={busy || editing} aria-label={`Unpublish ${page.title}`}
            onClick={() => setConfirmNoteId(page.noteId)}>Unpublish…</button> : null}
        </div>
        {confirmNoteId === page.noteId ? <InlineConfirm ariaLabel="Unpublish note" title={`Remove the public copy of “${page.title}”?`}
          focusCancel cancelLabel="Cancel" onCancel={() => setConfirmNoteId(null)} disabled={busy}
          actions={[{ label: "Unpublish", onClick: () => void unpublish(page.noteId) }]}>
          The page and included attachments will be removed from your publishing storage.
        </InlineConfirm> : null}
      </li>)}
    </ul> : null}
    {sharingStatus ? <p className="settings-hint">{sharingStatus.message ?? SHARING_STATUS_TEXT[sharingStatus.state]}</p> : null}
    {sharedLinks.length ? <ul className="note-publication-list" aria-label="Shared Links">
      {sharedLinks.map((link) => {
        const live = !link.deletedAt && Date.parse(link.storedUntil) > Date.now();
        return <li key={link.id}>
          <div className="settings-row">
            <span>{link.filename} · {formatAttachmentSize(link.size)} · {sharedLinkExpiryLabel(link)}</span>
            {live ? <button type="button" className="btn" disabled={sharingBusy} aria-label={`Copy Link for ${link.filename}`}
              onClick={() => void copySharedLink(link)}>Copy Link</button> : null}
            {!link.deletedAt && confirmStopId !== link.id ? <button type="button" className="btn" disabled={sharingBusy} aria-label={`Stop Sharing ${link.filename}`}
              onClick={() => setConfirmStopId(link.id)}>Stop Sharing</button> : null}
          </div>
          {confirmStopId === link.id ? <InlineConfirm ariaLabel="Stop sharing" title={`Stop sharing “${link.filename}”?`}
            focusCancel cancelLabel="Cancel" onCancel={() => setConfirmStopId(null)} disabled={sharingBusy}
            actions={[{ label: "Stop Sharing", onClick: () => void stopSharing(link) }]}>
            Anyone with a link to this file will no longer be able to download it. The stored copy is deleted from your storage.
          </InlineConfirm> : null}
        </li>;
      })}
    </ul> : null}
    {status ? <p role="status" className="settings-hint">{status}</p> : null}
    {error ? <p role="alert" className="form-error">{error}</p> : null}
  </section>;
}
