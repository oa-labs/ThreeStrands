import { useMemo, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Modal } from "./AppChrome";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { renderInactivePublishingPreview, renderPublishedNoteBody } from "./notePublishing";
import { notePublishingClient, type PublishingPreview } from "./notePublishingClient";
import { formatAttachmentSize } from "./threadPresentation";

export function PublishNoteDialog({ preview, onClose, onOpenSettings }: {
  preview: PublishingPreview;
  onClose(): void;
  onOpenSettings?(): void;
}) {
  const { note, destination, attachments, maxAttachmentBytes, maxAttachments } = preview;
  const filebase = destination?.provider === "filebase";
  const bodyHtml = useMemo(() => renderPublishedNoteBody(note.body), [note.body]);
  const inactivePreview = useMemo(() => renderInactivePublishingPreview(bodyHtml), [bodyHtml]);
  const [selected, setSelected] = useState<string[]>([]);
  const [publication, setPublication] = useState(preview.publication);
  const [confirmRemoval, setConfirmRemoval] = useState(false);
  const [removed, setRemoved] = useState(false);
  const [busy, setBusy] = useState<"publishing" | "unpublishing" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const closeButton = useRef<HTMLButtonElement>(null);
  const title = note.dailyDate ?? note.authoredTitle ?? note.title;
  const bytes = attachments.filter((file) => selected.includes(file.id)).reduce((total, file) => total + file.size, 0);
  const withinLimits = bytes <= maxAttachmentBytes && selected.length <= maxAttachments;
  const published = Boolean(publication?.publishedAt);
  const publish = async () => {
    if (!destination || busy || !withinLimits) return;
    setBusy("publishing");
    setError(null);
    setCopied(false);
    setRemoved(false);
    try {
      setPublication(await notePublishingClient.publish({
        noteId: note.id, expectedUpdatedAt: note.updatedAt, destination, bodyHtml, attachmentIds: selected,
      }));
    } catch (reason) {
      setError(errorMessage(reason));
      // A failed response can still leave a page to retry or remove.
      try {
        setPublication((await notePublishingClient.preview(note.id)).publication);
      } catch {
        // Keep the last known publication and the original upload error.
      }
    } finally {
      setBusy(null);
    }
  };
  const unpublish = async () => {
    if (busy) return;
    setBusy("unpublishing");
    setError(null);
    try {
      await notePublishingClient.unpublish(note.id);
      setPublication(null);
      setConfirmRemoval(false);
      setCopied(false);
      setRemoved(true);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  };

  return <Modal title="Publish Note" initialFocusRef={closeButton} dismissible={!busy} onClose={onClose}>
    <div className="modal-form">
      <p className="context-status">{destination
        ? <>Anyone with the link can read this copy. Changes to the note stay private until you publish again.</>
        : <>Set up a publishing destination in Settings → Notes.</>}</p>
      {filebase ? <p className="context-status">IPFS copies can stay available on other nodes after you unpublish. Updates and removals can take time to reach gateways.</p> : null}
      <section className="note-publishing-preview" aria-label="Public note preview">
        <h2>{title}</h2>
        <div dangerouslySetInnerHTML={{ __html: inactivePreview }} />
      </section>
      {destination && attachments.length > 0 ? <fieldset className="note-publishing-attachments" disabled={Boolean(busy)}>
        <legend>Include attachments</legend>
        {attachments.map((file) => <label className="modal-form-check" key={file.id}>
          <input type="checkbox" checked={selected.includes(file.id)} disabled={!file.available} onChange={(event) => {
            const checked = event.target.checked;
            setSelected((current) => checked ? [...current, file.id] : current.filter((id) => id !== file.id));
          }} />
          <span>{file.name} · {file.available ? formatAttachmentSize(file.size) : "Unavailable on this device"}</span>
        </label>)}
        <p className="context-status">Only selected files are included. Up to {maxAttachments} attachments totaling {formatAttachmentSize(maxAttachmentBytes)}.</p>
        {!withinLimits ? <p className="form-error" role="alert">Choose fewer or smaller attachments.</p> : null}
      </fieldset> : null}
      {publication && published ? <>
        <label>Public Link <input readOnly value={publication.url} onFocus={(event) => event.currentTarget.select()} /></label>
        <div className="modal-form-actions">
          <button type="button" className="btn" disabled={Boolean(busy)} onClick={() => {
            void navigator.clipboard.writeText(publication.url).then(() => { setCopied(true); setError(null); }, (reason) => setError(errorMessage(reason)));
          }}>Copy Public Link</button>
          <button type="button" className="btn" disabled={Boolean(busy)} onClick={() => void openUrl(publication.url).catch((reason) => setError(errorMessage(reason)))}>Open Public Link</button>
        </div>
      </> : null}
      {publication && !published ? <p className="context-status">The first upload was unconfirmed. You can retry it or remove the public copy.</p> : null}
      {copied ? <p role="status" className="context-status">Public link copied.</p> : null}
      {removed ? <p role="status" className="context-status">{filebase
        ? "The IPNS link is withdrawn. Copies held by other IPFS nodes may remain available."
        : "Public copy removed from storage. Cached copies may take time to expire."}</p> : null}
      {busy ? <p role="status" className="context-status">{busy === "publishing" ? "Publishing…" : "Unpublishing…"}</p> : null}
      {error ? <p role="alert" className="form-error">{error}</p> : null}
      {confirmRemoval ? <InlineConfirm ariaLabel="Unpublish note" title="Remove this public copy?" focusCancel
        cancelLabel="Cancel" onCancel={() => setConfirmRemoval(false)} disabled={Boolean(busy)}
        actions={[{ label: "Unpublish", onClick: () => void unpublish() }]}>
        {filebase
          ? "ThreeStrands will withdraw the IPNS link and unpin its copies. Other IPFS nodes can keep and serve earlier copies."
          : "The page and included attachments will be removed from your publishing storage."}
      </InlineConfirm> : null}
      <div className="modal-form-actions">
        <button type="button" className="btn" ref={closeButton} disabled={Boolean(busy)} onClick={onClose}>Close</button>
        {publication && !confirmRemoval ? <button type="button" className="btn" disabled={Boolean(busy)} onClick={() => setConfirmRemoval(true)}>Unpublish…</button> : null}
        {destination ? <button type="button" className="btn btn-primary" disabled={Boolean(busy) || !withinLimits || confirmRemoval}
          onClick={() => void publish()}>{published ? "Update Published Copy" : "Publish"}</button>
          : onOpenSettings ? <button type="button" className="btn btn-primary" onClick={() => { onClose(); onOpenSettings(); }}>Open Notes Settings</button> : null}
      </div>
    </div>
  </Modal>;
}
