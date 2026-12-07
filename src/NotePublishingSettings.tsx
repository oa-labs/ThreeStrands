import { useEffect, useState, type FormEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { notePublishingClient, type PublishingDestination, type PublishingSettings } from "./notePublishingClient";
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

export function NotePublishingSettings() {
  const [settings, setSettings] = useState<PublishingSettings | null>(null);
  const [destination, setDestination] = useState(EMPTY_DESTINATION);
  const [credentials, setCredentials] = useState(EMPTY_S3_CREDENTIALS);
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [confirmNoteId, setConfirmNoteId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const available = notePublishingClient.available();
  useEffect(() => {
    if (!available) return;
    let active = true;
    void notePublishingClient.settings().then((value) => {
      if (active) {
        setSettings(value);
        setDestination(value.destination ?? EMPTY_DESTINATION);
      }
    }, (reason) => { if (active) setError(errorMessage(reason)); });
    return () => { active = false; };
  }, [available]);
  if (!available) return null;

  const locked = Boolean(settings?.publications.length);
  const ready = STORAGE_FIELDS.every(([key]) => destination.storage[key].trim()) &&
    destination.publicBaseUrl.trim() && s3CredentialsComplete(credentials);
  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const saved = await notePublishingClient.saveDestination(destination, s3CredentialsFromDraft(credentials));
      setSettings(saved);
      setEditing(false);
      setCredentials(EMPTY_S3_CREDENTIALS);
      setStatus("Publishing destination saved.");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const unpublish = async (noteId: string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      await notePublishingClient.unpublish(noteId);
      setSettings((value) => value && { ...value, publications: value.publications.filter((page) => page.noteId !== noteId) });
      setConfirmNoteId(null);
      setStatus("Public copy removed from storage. Cached copies may take time to expire.");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  return <section className="settings-section" aria-label="Note publishing">
    <h3>Publishing</h3>
    {settings && !editing ? <div className="settings-row">
      <p className="settings-hint note-publishing-folder">{settings.destination?.publicBaseUrl ?? "Publish individual notes to your own S3-compatible storage."}</p>
      <button type="button" className="btn" disabled={busy} onClick={() => {
        setDestination(settings.destination ?? EMPTY_DESTINATION);
        setCredentials(EMPTY_S3_CREDENTIALS);
        setError(null);
        setStatus(null);
        setEditing(true);
      }}>{settings.destination ? locked ? "Update Access Key" : "Edit Destination" : "Set Up Publishing"}</button>
    </div> : null}
    {editing ? <form className="note-publishing-settings-form" onSubmit={(event) => void save(event)}>
      {locked ? <p className="settings-hint">Unpublish all managed pages to change the destination.</p> : <>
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
      </>}
      <S3CredentialFields value={credentials} disabled={busy} onChange={setCredentials} />
      <p className="settings-hint">The access key is saved in this device’s credential store.</p>
      <div className="settings-row">
        <button type="button" className="btn" disabled={busy} onClick={() => { setEditing(false); setCredentials(EMPTY_S3_CREDENTIALS); setError(null); }}>Cancel</button>
        <button type="submit" className="btn btn-primary" disabled={busy || !ready}>Save Publishing Destination</button>
      </div>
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
    {status ? <p role="status" className="settings-hint">{status}</p> : null}
    {error ? <p role="alert" className="form-error">{error}</p> : null}
  </section>;
}
