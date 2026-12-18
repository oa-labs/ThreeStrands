import { Copy } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { submitOnModEnter } from "./submitOnModEnter";
import { Modal } from "./AppChrome";
import { EmailBadgeField } from "./ContactAddressField";
import { mailClient } from "./data/client";
import type {
  DraftHandoff, DraftHandoffRequest, FollowThroughItem, MeetingContext, ScheduleEvent,
} from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import {
  followUpBody, followUpRecipients, readFollowUpHandoff, rememberFollowUpHandoff,
} from "./meetingFollowThrough";
import { meetingEventReference } from "./meetingNoteEntry";
import type { MailAccountChoice } from "./meetingPrep";

const newId = () => crypto.randomUUID();

const HANDOFF_STATE: Record<Exclude<DraftHandoff["state"], "open">, string> = {
  outbox: "The follow-up for this meeting is in Outbox.",
  sent: "The follow-up for this meeting was sent.",
  missing: "The follow-up draft for this meeting is no longer in Drafts. It was discarded, or sent or deleted on another device.",
};

/**
 * Draft Follow-up: reviews the sending account, recipients, subject, and
 * body, then opens or resumes one durable draft in the composer. Nothing is
 * sent or queued; the user sends from the composer. Without a mail account
 * the text can only be copied.
 */
export function MeetingFollowUpDialog({ event, context, items, mailAccounts, ownAddresses, onClose, onOpen }: {
  event: ScheduleEvent;
  context: MeetingContext;
  /** The reviewed decisions and actions the body starts from. */
  items: readonly FollowThroughItem[];
  mailAccounts: readonly MailAccountChoice[];
  ownAddresses: readonly string[];
  onClose(): void;
  /** Saves the open composer, then opens or resumes the handoff's draft. */
  onOpen(request: DraftHandoffRequest): Promise<DraftHandoff>;
}) {
  const reference = meetingEventReference(event)!;
  const [handoffId, setHandoffId] = useState(() => readFollowUpHandoff(reference));
  const [existing, setExisting] = useState<DraftHandoff | null | "checking">(handoffId ? "checking" : null);
  const matching = mailAccounts.find((account) => account.email.toLowerCase() === event.accountId.toLowerCase());
  const [account, setAccount] = useState(matching?.email ?? "");
  const [to, setTo] = useState(() => followUpRecipients(context, ownAddresses));
  const [replyTo, setReplyTo] = useState("");
  const [subject, setSubject] = useState(`Follow-up: ${event.title}`);
  const [body, setBody] = useState(() => followUpBody(event.title, items));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const first = useRef<HTMLSelectElement>(null);
  const subjectRef = useRef<HTMLInputElement>(null);
  const openRef = useRef<HTMLButtonElement>(null);
  const conversations = context.conversations.items.filter((item) => item.related);
  const conversation = conversations.find((item) => item.threadId === replyTo);

  useEffect(() => {
    if (!handoffId) return;
    let live = true;
    // Query the handoff before anything else, so a lost response is never retried blindly.
    mailClient.draftHandoffStatus(handoffId).then(
      (status) => { if (live) setExisting(status); },
      (reason) => { if (live) { setExisting(null); setError(errorMessage(reason)); } },
    );
    return () => { live = false; };
  }, [handoffId]);

  const open = async (id: string) => {
    setBusy(true); setError(null);
    try {
      let mode: DraftHandoffRequest["mode"] = "new", sourceId: string | null = null, from = account;
      if (conversation) {
        const detail = await mailClient.getThread(conversation.threadId);
        const latest = detail.messages.at(-1);
        if (!latest) throw new Error("That conversation has no messages on this device.");
        mode = "replyAll"; sourceId = latest.id; from = conversation.accountId;
      }
      // Remember the handoff before asking, so reopening after a lost response resumes it.
      rememberFollowUpHandoff(reference, id);
      const result = await onOpen({ handoffId: id, account: from, mode, sourceId, to: to.join(", "), cc: "", subject, body });
      if (result.state === "open") onClose();
      else { setExisting(result); setBusy(false); }
    } catch (reason) {
      setError(errorMessage(reason));
      setBusy(false);
    }
  };
  const copy = async () => {
    try { await navigator.clipboard.writeText(`${subject}\n\n${body}`); setCopied(true); }
    catch (reason) { setError(errorMessage(reason)); }
  };
  const startNew = () => { rememberFollowUpHandoff(reference, null); setHandoffId(null); setExisting(null); };

  if (existing === "checking") return <Modal title="Draft Follow-up" onClose={onClose}><p className="modal-form-hint" role="status">Checking for an earlier follow-up…</p></Modal>;
  if (existing && handoffId) {
    return <Modal title="Draft Follow-up" initialFocusRef={openRef} onClose={onClose}>
      <div className="modal-form">
        <p className="modal-form-hint" role="status">{existing.state === "open" ? "A follow-up draft for this meeting is in Drafts." : HANDOFF_STATE[existing.state]}</p>
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">
          <button type="button" className="btn" onClick={onClose} disabled={busy}>Cancel</button>
          {existing.state === "open"
            ? <><button type="button" className="btn" onClick={startNew} disabled={busy}>New Draft</button><button ref={openRef} type="button" className="btn btn-primary" disabled={busy} onClick={() => void open(handoffId)}>Open Draft</button></>
            : <button ref={openRef} type="button" className="btn btn-primary" onClick={startNew}>New Draft</button>}
        </div>
      </div>
    </Modal>;
  }

  const canDraft = mailAccounts.length > 0;
  return <Modal title="Draft Follow-up" className="follow-through-modal" backdropClassName="follow-through-backdrop" initialFocusRef={canDraft ? first : subjectRef} onClose={onClose}>
    <form className="modal-form" onKeyDown={submitOnModEnter} onSubmit={(submitted) => { submitted.preventDefault(); if (canDraft && !busy) void open(handoffId ?? newId()); }}>
      <p className="modal-form-hint">Opens a draft in the composer for you to finish and send. Nothing is sent until you send it.</p>
      {canDraft ? <>
        <label>Reply To
          <select ref={first} value={replyTo} disabled={busy} onChange={(change) => setReplyTo(change.target.value)}>
            <option value="">New message</option>
            {conversations.map((item) => <option key={item.threadId} value={item.threadId}>{item.subject || "(No subject)"} · {item.accountId}</option>)}
          </select>
        </label>
        {conversation ? <p className="modal-form-hint">The reply goes to that conversation's people from {conversation.accountId}, with its subject.</p> : <>
          <label>From
            <select value={account} disabled={busy} onChange={(change) => setAccount(change.target.value)}>
              {matching ? null : <option value="">Choose an account</option>}
              {mailAccounts.map((choice) => <option key={choice.email} value={choice.email}>{choice.label}</option>)}
            </select>
          </label>
          <EmailBadgeField label="To" values={to} calendarAccount={event.accountId} disabled={busy} onChange={setTo} />
        </>}
      </> : <p className="modal-form-hint">No mail account is connected on this device, so the follow-up can be copied but not drafted.</p>}
      {conversation ? null : <label>Subject<input ref={subjectRef} value={subject} disabled={busy} maxLength={998} onChange={(change) => setSubject(change.target.value)} /></label>}
      <label>Message<textarea rows={8} value={body} disabled={busy} onChange={(change) => setBody(change.target.value)} /></label>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      {copied ? <p className="modal-form-hint" role="status">Copied.</p> : null}
      <div className="modal-form-actions">
        <button type="button" className="btn" onClick={onClose} disabled={busy}>Cancel</button>
        <button type="button" className="btn" onClick={() => void copy()} disabled={busy}><Copy size={ICON_SIZE.sm} aria-hidden="true" />Copy Text</button>
        {canDraft ? <button type="submit" className="btn btn-primary" disabled={busy || (!conversation && (!account || !to.length))}>{busy ? "Opening…" : "Open Draft"}</button> : null}
      </div>
    </form>
  </Modal>;
}
