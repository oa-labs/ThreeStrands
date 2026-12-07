import { useEffect, useState, type FormEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { NOTES_CHANGED } from "./noteMutations";
import { notePublishingClient, type PublishingSettings, type S3PublishingDestination } from "./notePublishingClient";
import { EMPTY_S3_CREDENTIALS, S3CredentialFields, s3CredentialsComplete, s3CredentialsFromDraft } from "./SyncConnectors";
import { Disclosure } from "./syncSettingsParts";

const FILEBASE_GATEWAY = "https://ipfs.filebase.io";
const EMPTY_DESTINATION: S3PublishingDestination = {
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
  const [provider, setProvider] = useState<"s3" | "filebase">("s3");
  const [gateway, setGateway] = useState(FILEBASE_GATEWAY);
  const [token, setToken] = useState("");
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
      }
    }, (reason) => { if (active) setError(errorMessage(reason)); });
    return () => { active = false; };
  }, [available]);
  if (!available) return null;

  const locked = Boolean(settings?.publications.length);
  const filebase = provider === "filebase";
  const configuredFilebase = settings?.destination?.provider === "filebase";
  const ready = filebase ? gateway.trim() && token.trim() : STORAGE_FIELDS.every(([key]) => destination.storage[key].trim()) &&
    destination.publicBaseUrl.trim() && s3CredentialsComplete(credentials);
  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const saved = await notePublishingClient.saveDestination(
        filebase ? { provider: "filebase", publicBaseUrl: gateway } : destination,
        filebase ? { token: token.trim() } : s3CredentialsFromDraft(credentials),
      );
      setSettings(saved);
      setEditing(false);
      setCredentials(EMPTY_S3_CREDENTIALS);
      setToken("");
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
      window.dispatchEvent(new CustomEvent(NOTES_CHANGED, { detail: noteId }));
      setSettings((value) => value && { ...value, publications: value.publications.filter((page) => page.noteId !== noteId) });
      setConfirmNoteId(null);
      setStatus(configuredFilebase
        ? "The IPNS link is withdrawn. Copies held by other IPFS nodes may remain available."
        : "Public copy removed from storage. Cached copies may take time to expire.");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  return <section className="settings-section" aria-label="Note publishing">
    <h3>Publishing</h3>
    {settings && !editing ? <div className="settings-row">
      <p className="settings-hint note-publishing-folder">{configuredFilebase ? `Filebase with IPNS · ${settings.destination?.publicBaseUrl}` : settings.destination?.publicBaseUrl ?? "Publish individual notes to your own storage."}</p>
      <button type="button" className="btn" disabled={busy} onClick={() => {
        const saved = settings.destination;
        setProvider(saved?.provider === "filebase" ? "filebase" : "s3");
        setGateway(saved?.provider === "filebase" ? saved.publicBaseUrl : FILEBASE_GATEWAY);
        setDestination(saved && saved.provider !== "filebase" ? saved : EMPTY_DESTINATION);
        setToken("");
        setCredentials(EMPTY_S3_CREDENTIALS);
        setError(null);
        setStatus(null);
        setEditing(true);
      }}>{settings.destination ? locked ? configuredFilebase ? "Update Filebase Token" : "Update Access Key" : "Edit Destination" : "Set Up Publishing"}</button>
    </div> : null}
    {editing ? <form className="note-publishing-settings-form" onSubmit={(event) => void save(event)}>
      {locked ? <p className="settings-hint">Unpublish all managed pages to change the destination.</p> : <label className="settings-field">
        <span>Publishing Provider</span>
        <select value={provider} disabled={busy} onChange={(event) => setProvider(event.target.value === "filebase" ? "filebase" : "s3")}>
          <option value="s3">S3-Compatible Storage</option>
          <option value="filebase">Filebase with IPNS</option>
        </select>
      </label>}
      {!locked && !filebase ? <>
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
      {filebase ? <>
        {!locked ? <>
          <p className="settings-hint">Use a dedicated Filebase IPFS bucket for public notes and generate a token for that bucket.</p>
          <label className="settings-field">
            <span>Public IPFS Gateway</span>
            <input type="url" required spellCheck={false} disabled={busy} value={gateway} onChange={(event) => setGateway(event.target.value)} />
          </label>
          <p className="settings-hint">Use the Filebase gateway or a public HTTPS gateway that serves IPNS links.</p>
        </> : null}
        <label className="settings-field">
          <span>Filebase Bucket Token</span>
          <input type="password" required autoComplete="off" disabled={busy} value={token} onChange={(event) => setToken(event.target.value)} />
        </label>
      </> : <S3CredentialFields value={credentials} disabled={busy} onChange={setCredentials} />}
      <p className="settings-hint">Publishing credentials are saved in this device’s credential store.</p>
      <div className="settings-row">
        <button type="button" className="btn" disabled={busy} onClick={() => { setEditing(false); setCredentials(EMPTY_S3_CREDENTIALS); setToken(""); setError(null); }}>Cancel</button>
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
          {configuredFilebase
            ? "ThreeStrands will withdraw the IPNS link and unpin its copies. Other IPFS nodes can keep and serve earlier copies."
            : "The page and included attachments will be removed from your publishing storage."}
        </InlineConfirm> : null}
      </li>)}
    </ul> : null}
    {status ? <p role="status" className="settings-hint">{status}</p> : null}
    {error ? <p role="alert" className="form-error">{error}</p> : null}
  </section>;
}
