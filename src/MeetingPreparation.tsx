import { CheckSquare, ClipboardCheck, Handshake, Mail, MessageSquareText, NotebookPen, NotebookText, UserRound, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Modal } from "./AppChrome";
import { aiAreaEnabled, readAiFeatures, readAiProvider } from "./aiSettings";
import { AttachmentIcon } from "./AttachmentIcon";
import { ContextRow, ContextSection, ContextSectionHeader } from "./ContextSections";
import { formatEventTime, localDay } from "./calendarTime";
import { mailClient } from "./data/client";
import type { DraftHandoff, DraftHandoffRequest, FollowThroughSave, MeetingAgendaSave, MeetingCommitment, MeetingConversation, MeetingFile, MeetingNoteSource, MeetingOccurrence, MeetingPromise, MeetingSection, ScheduleEvent } from "./domain";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { meetingEventReference } from "./meetingNoteEntry";
import { normalizeContactAddress, noteReferenceHref, type NoteReference } from "./noteEntities";
import { notePlainText } from "./notePreview";
import { formatAttachmentSize } from "./threadPresentation";
import { useMeetingPreparation } from "./useMeetingPreparation";
import { EventRecordings } from "./EventRecordings";
import { MeetingFollowThroughDialog } from "./MeetingFollowThroughDialog";
import { MeetingFollowUpDialog } from "./MeetingFollowUpDialog";
import type { MailAccountChoice } from "./meetingPrep";
import { MeetingPrepAgendaDialog, type MeetingAgendaDraft } from "./MeetingPrepBrief";
import { itemsFromSection } from "./meetingFollowThrough";
import { submitOnModEnter } from "./submitOnModEnter";

export type { MailAccountChoice } from "./meetingPrep";

type Props = {
  event: ScheduleEvent;
  /** Mail accounts on this device, for choosing where to look for related mail. */
  mailAccounts: readonly MailAccountChoice[];
  /** Changes when mail or tasks change, so the view reloads. */
  refreshKey?: unknown;
  /** Opens a note; `href` selects that link in it. */
  onOpenNote(noteId: string, href?: string): void;
  onOpenThread(threadId: string): void;
  onOpenTask(commitment: MeetingCommitment): void;
  onOpenContact?(contactId: string): void;
  onClose(): void;
  /** What to do next for this meeting, such as Add Note and Join, under the title. */
  actions?: ReactNode;
  /** Offered where the meeting has no notes yet. */
  onAddNote?(): void;
  /** The user's own addresses, never a follow-up's default recipients. */
  ownAddresses?: readonly string[];
  /** Says a follow-through was saved, with its Undo. Review Follow-through is offered with it. */
  onFollowThroughSaved?(saved: FollowThroughSave & { undo(): Promise<void> }): void;
  /** Says accepted AI agenda items were inserted into a note, with Undo. */
  onAgendaSaved?(saved: MeetingAgendaSave & { undo(): Promise<void> }): void;
  /** Opens Settings → AI when a provider is configured but Meeting AI is off. */
  onOpenAiSettings?(): void;
  /** Opens Settings → Mail Accounts; offered when there is no mail account to look in. */
  onAddMailAccount?(): void;
  /** Saves the open composer, then opens or resumes the follow-up's draft. Draft Follow-up is offered with it. */
  onOpenFollowUp?(request: DraftHandoffRequest): Promise<DraftHandoff>;
  /** The day a review is dated; today by default. */
  today?: string;
};

const CONVERSATION_REASON: Record<MeetingConversation["reason"], string> = {
  origin: "This invitation came from here",
  title: "Names this meeting",
  attendees: "",
};
const COMMITMENT_ORIGIN: Record<MeetingCommitment["origin"], string> = {
  meetingNote: "In this meeting's notes",
  previousMeetingNote: "Carried over from an earlier meeting",
  originConversation: "On the invitation's conversation",
  titleConversation: "On a conversation about this meeting",
  attendeeConversation: "On a conversation with an attendee",
};

const shortDate = (iso: string) => new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric" });
const dayLabel = (date: string) => new Date(`${date}T00:00:00`).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" });

/** The section's own explanation: why it is empty, unavailable, or cut. */
function sectionStatus(section: MeetingSection<unknown> | undefined, empty: string): ReactNode {
  if (!section) return null;
  if (section.status === "unavailable") return <p className="context-status">{section.message}</p>;
  return <>
    {section.items.length === 0 && section.status !== "scopeRequired" ? <p className="context-status">{empty}</p> : null}
    {section.omitted > 0 ? <p className="context-status">{section.omitted} more not shown.</p> : null}
  </>;
}

function sourceDetail(source: MeetingNoteSource): string {
  const text = notePlainText(source.text.replace(/<!--[\s\S]*?-->/g, "")).replace(/\s+/g, " ").trim();
  const prefix = source.kind === "reference" ? "Mentioned: " : source.kind === "linkedNote" ? "Meeting note: " : "";
  return `${prefix}${text}${source.truncated ? "…" : ""}`;
}

function noteTitle(source: MeetingNoteSource): string {
  return source.dailyDate ? dayLabel(source.dailyDate) : source.title;
}

/** Maximum attendees shown before collapsing the rest behind a "+N more" toggle. */
const VISIBLE_ATTENDEE_LIMIT = 5;
/** Maximum attendee addresses looked up against contacts for display names. */
const MAX_ATTENDEE_NAME_LOOKUPS = 20;
/** External attendee threshold above which Contact notes start collapsed. */
const MAX_EXPANDED_CONTACT_NOTE_ATTENDEES = 4;

type AttendeeContactNote = {
  contactId: string;
  title: string;
  notes: string;
};

/**
 * Read-only preparation for one meeting: its own notes, earlier meetings in
 * its series, related mail, files, open promises, and open commitments, each
 * opening its source. Opening it reads only local data; nothing is written,
 * and nothing takes focus on its own.
 */
export function MeetingPreparation({ event, mailAccounts, refreshKey, onOpenNote, onOpenThread, onOpenTask, onOpenContact, onClose, actions, onAddNote, ownAddresses = [], onFollowThroughSaved, onAgendaSaved, onOpenAiSettings, onAddMailAccount, onOpenFollowUp, today }: Props) {
  const reference = meetingEventReference(event);
  const prep = useMeetingPreparation(reference, refreshKey);
  const [choosingScope, setChoosingScope] = useState(false);
  const [preparingAgenda, setPreparingAgenda] = useState(false);
  const [agendaDraftState, setAgendaDraftState] = useState<{ key: string; draft: MeetingAgendaDraft } | null>(null);
  const [reviewing, setReviewing] = useState(false);
  const [drafting, setDrafting] = useState(false);
  const [expandedAttendeesFor, setExpandedAttendeesFor] = useState<string | null>(null);
  const [attendeeContacts, setAttendeeContacts] = useState<{ names: Map<string, string>; notes: AttendeeContactNote[] }>(() => ({ names: new Map(), notes: [] }));
  const contactNames = attendeeContacts.names;
  const contactNotes = attendeeContacts.notes;
  const [fileError, setFileError] = useState<string | null>(null);
  const context = prep.context;
  const occurrenceHref = reference ? noteReferenceHref(reference) : undefined;
  const meetingKey = occurrenceHref ?? event.id;
  const activeAgendaDraft = agendaDraftState && agendaDraftState.key === meetingKey ? agendaDraftState.draft : null;
  const hasResumableAgenda = Boolean(activeAgendaDraft && (activeAgendaDraft.brief || activeAgendaDraft.items.some((item) => item.text.trim().length > 0)));
  const showAllAttendees = expandedAttendeesFor !== null && expandedAttendeesFor === meetingKey;
  const aiProvider = readAiProvider();
  const meetingAiEnabled = aiProvider !== "none" && aiAreaEnabled(readAiFeatures(), "meetings");
  const canPrepareAgenda = Boolean(meetingAiEnabled && reference && context?.event);
  const showEnableAiHint = Boolean(aiProvider !== "none" && !meetingAiEnabled && onOpenAiSettings && reference && context?.event);
  const openSource = (source: MeetingNoteSource, link?: NoteReference) =>
    onOpenNote(source.noteId, source.kind === "linkedNote" ? undefined : link ? noteReferenceHref(link) : occurrenceHref);

  const attendees = useMemo(
    () => (context ? (context.event?.attendees ?? []) : (event.attendees ?? [])),
    [context, event.attendees],
  );
  const ownKey = ownAddresses.join("\u0000");
  const ownSet = useMemo(
    () => new Set(ownKey ? ownKey.split("\u0000").map(normalizeContactAddress).filter(Boolean) : []),
    [ownKey],
  );
  const attendeeKey = attendees.join("\u0000");
  useEffect(() => {
    const list = attendees.slice(0, MAX_ATTENDEE_NAME_LOOKUPS);
    if (!list.length) { setAttendeeContacts({ names: new Map(), notes: [] }); return; }
    let active = true;
    void Promise.all(list.map(async (address) => {
      const normalized = normalizeContactAddress(address);
      const profiles = await mailClient.listContactProfiles(normalized, 5).catch(() => []);
      const match = profiles.find((profile) => profile.addresses.some((other) => normalizeContactAddress(other) === normalized));
      return { address, normalized, match };
    })).then((entries) => {
      if (!active) return;
      const names = new Map<string, string>();
      const notes: AttendeeContactNote[] = [];
      const seenContactIds = new Set<string>();
      for (const { address, normalized, match } of entries) {
        const displayName = match?.displayName?.trim() ?? "";
        if (displayName) names.set(address, displayName);
        if (!match || ownSet.has(normalized) || match.id.startsWith("derived:") || seenContactIds.has(match.id)) continue;
        const trimmedNotes = match.notes?.trim() ?? "";
        if (!trimmedNotes) continue;
        seenContactIds.add(match.id);
        notes.push({ contactId: match.id, title: displayName || address, notes: trimmedNotes });
      }
      setAttendeeContacts({ names, notes });
    });
    return () => { active = false; };
  }, [attendeeKey, attendees, ownKey, ownSet, refreshKey]);

  const sourceRows = (sources: readonly MeetingNoteSource[], keyPrefix: string, link?: NoteReference) => sources.map((source, index) => <ContextRow
    key={`${keyPrefix}:${source.noteId}:${source.start}:${index}`}
    icon={source.kind === "linkedNote" ? <NotebookPen size={ICON_SIZE.sm} /> : <NotebookText size={ICON_SIZE.sm} />}
    title={noteTitle(source)}
    detail={sourceDetail(source)}
    onActivate={() => openSource(source, link)}
  />);
  const occurrenceRows = (items: readonly MeetingOccurrence[]) => items.map((item) => {
    const first = item.sources[0];
    const when = item.start ? new Date(item.start).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" }) : item.date ? dayLabel(item.date) : "Earlier meeting";
    return <ContextRow
      key={JSON.stringify([item.reference.id, item.reference.calendar])}
      icon={<NotebookText size={ICON_SIZE.sm} />}
      title={when}
      detail={first ? sourceDetail(first) : "No notes"}
      onActivate={first ? () => openSource(first, item.reference) : undefined}
    />;
  });
  const conversationRows = (items: readonly MeetingConversation[]) => items.map((item) => {
    const meta = [
      item.reason === "attendees" ? `With ${item.attendees.map((address) => contactNames.get(address) ?? address).join(", ")}` : CONVERSATION_REASON[item.reason],
      mailAccounts.length > 1 ? item.accountId : null,
    ].filter(Boolean).join(" · ");
    const detail = item.snippet ? (meta ? `${item.snippet} · ${meta}` : item.snippet) : meta;
    return <ContextRow
      key={item.threadId}
      className={item.unread ? "meeting-prep-unread" : undefined}
      icon={<Mail size={ICON_SIZE.sm} />}
      title={item.subject || "(No subject)"}
      date={shortDate(item.lastMessageAt)}
      detail={detail}
      onActivate={() => onOpenThread(item.threadId)}
    />;
  });
  const commitmentRows = (items: readonly MeetingCommitment[]) => items.map((item) => {
    const origin = COMMITMENT_ORIGIN[item.origin];
    const detail = item.kind === "waiting_for" ? `Waiting on them · ${origin}` : origin;
    return <ContextRow
      key={item.id}
      icon={<CheckSquare size={ICON_SIZE.sm} />}
      title={item.title}
      wrapTitle
      detail={detail}
      onActivate={() => onOpenTask(item)}
    />;
  });
  const promiseRows = (items: readonly MeetingPromise[]) => items.map((item) => <ContextRow
    key={`${item.threadId}:${item.messageId}`}
    icon={<Handshake size={ICON_SIZE.sm} />}
    title={item.excerpt}
    wrapTitle
    date={shortDate(item.sentAt)}
    detail={[item.subject || "(No subject)", mailAccounts.length > 1 ? item.accountId : null].filter(Boolean).join(" · ")}
    onActivate={() => onOpenThread(item.threadId)}
  />);
  const openFile = (file: MeetingFile) => {
    setFileError(null);
    const task = file.source === "note"
      ? mailClient.openNoteAttachment(file.attachmentId)
      : file.messageId
        ? mailClient.openAttachment(file.messageId, file.attachmentId)
        : Promise.resolve();
    void task.catch((reason) => setFileError(errorMessage(reason)));
  };
  const fileRows = (items: readonly MeetingFile[]) => items.map((file) => <ContextRow
    key={`${file.source}:${file.messageId ?? file.noteId ?? ""}:${file.attachmentId}`}
    icon={<AttachmentIcon filename={file.filename} mimeType={file.mimeType} size="sm" />}
    title={file.filename}
    date={shortDate(file.sentAt)}
    detail={[file.contextLabel, formatAttachmentSize(file.size)].filter(Boolean).join(" · ")}
    onActivate={() => openFile(file)}
    actions={file.source === "mail" && file.threadId
      ? [<button key="show" type="button" className="btn-icon btn-icon-sm" aria-label={`Show email with ${file.filename}`} title="Show email" onClick={() => onOpenThread(file.threadId!)}><MessageSquareText size={ICON_SIZE.sm} /></button>]
      : file.source === "note" && file.noteId
        ? [<button key="note" type="button" className="btn-icon btn-icon-sm" aria-label={`Open note with ${file.filename}`} title="Open note" onClick={() => onOpenNote(file.noteId!)}><NotebookText size={ICON_SIZE.sm} /></button>]
        : undefined}
  />);

  const definite = context?.commitments.items.filter((item) => !item.candidate) ?? [];
  const candidates = context?.commitments.items.filter((item) => item.candidate) ?? [];
  const promises = context?.promises?.items ?? [];
  const files = context?.files?.items ?? [];
  const relatedNotes = context?.relatedNotes?.items ?? [];
  const conversations = context?.conversations;
  // Mail likely about the meeting leads; other mail with its attendees waits
  // below (and starts open when no higher-confidence threads matched).
  const related = conversations?.items.filter((item) => item.related) ?? [];
  const otherMail = conversations?.items.filter((item) => !related.includes(item)) ?? [];
  // With no mail account there is nothing to choose between; the Conversations
  // footer below asks for one instead of opening the account chooser.
  const noMailAccounts = mailAccounts.length === 0;
  const scopeAction = !noMailAccounts && (mailAccounts.length > 1 || conversations?.status === "scopeRequired")
    ? <button type="button" className="btn-link" onClick={() => setChoosingScope(true)}>{conversations?.status === "scopeRequired" ? "Choose Accounts…" : "Mail Accounts…"}</button>
    : null;
  const attendeesOmitted = context?.event?.attendeesOmitted ?? 0;
  const externalAttendeeCount = new Set(attendees.map(normalizeContactAddress).filter((address) => address && !ownSet.has(address))).size + attendeesOmitted;
  const collapseContactNotes = externalAttendeeCount > MAX_EXPANDED_CONTACT_NOTE_ATTENDEES;
  const hiddenAttendees = !showAllAttendees && attendees.length > VISIBLE_ATTENDEE_LIMIT
    ? attendees.length - (VISIBLE_ATTENDEE_LIMIT - 1)
    : 0;
  const shownAttendees = hiddenAttendees > 0 ? attendees.slice(0, VISIBLE_ATTENDEE_LIMIT - 1) : attendees;
  const description = context?.event?.description ?? (event.description?.trim() || null);
  const ended = !event.allDay && Number.isFinite(Date.parse(event.end)) && Date.now() >= Date.parse(event.end);

  const followThroughSection = context && (onFollowThroughSaved || onOpenFollowUp) ? (
    <ContextSection id="meeting-prep-follow-through" title="Follow-through" count={context.followThrough.items.length}
      rows={context.followThrough.items.map((item) => <ContextRow
        key={`${item.noteId}:${item.start}`}
        icon={<ClipboardCheck size={ICON_SIZE.sm} />}
        title={item.date ? `Reviewed ${dayLabel(item.date)}` : "Reviewed"}
        detail={`${item.dailyDate ? dayLabel(item.dailyDate) : item.title} · ${notePlainText(item.text.split("\n").slice(1).join(" ").replace(/<!--[\s\S]*?-->/g, "")).replace(/\s+/g, " ").trim()}`}
        onActivate={() => onOpenNote(item.noteId, occurrenceHref)}
      />)}
      footer={context.followThrough.status === "unavailable" ? <p className="context-status">{context.followThrough.message}</p>
        : context.followThrough.items.length ? null : <p className="context-status">Not reviewed yet.</p>}
      closing={<div className="meeting-prep-section-actions">
        {onFollowThroughSaved ? <button type="button" className="btn btn-sm" onClick={() => setReviewing(true)}>Review Follow-through</button> : null}
        {onOpenFollowUp ? <button type="button" className="btn btn-sm" onClick={() => setDrafting(true)}>Draft Follow-up</button> : null}
      </div>} />
  ) : null;

  return <section className="meeting-preparation" aria-label={`Preparation for ${event.title}`} aria-busy={prep.loading}>
    <ContextSectionHeader
      title="Preparation"
      actions={<button type="button" className="btn-icon btn-icon-sm" aria-label="Close Preparation" title="Close preparation" onClick={onClose}><X size={ICON_SIZE.sm} aria-hidden="true" /></button>}
    />
    <div className="meeting-prep-summary">
      <h4 className="meeting-prep-title">{event.title}</h4>
      <p className="meeting-prep-time">{formatEventTime(event)}</p>
      {shownAttendees.length || attendeesOmitted > 0 ? (
        <ul className="meeting-prep-attendees" aria-label="Attendees">
          {shownAttendees.map((attendee) => <li key={attendee} title={attendee}>{contactNames.get(attendee) ?? attendee}</li>)}
          {hiddenAttendees > 0 ? (
            <li className="meeting-prep-attendees-more">
              <button type="button" className="btn-link" onClick={() => setExpandedAttendeesFor(occurrenceHref ?? event.id)}>+{hiddenAttendees} more</button>
            </li>
          ) : null}
          {hiddenAttendees === 0 && attendeesOmitted > 0 ? (
            <li className="meeting-prep-attendees-more">+{attendeesOmitted} more</li>
          ) : null}
        </ul>
      ) : null}
      {description ? <p className="meeting-prep-description">{description}</p> : null}
      {actions || canPrepareAgenda ? (
        <div className="meeting-prep-actions" role="group" aria-label="Meeting actions">
          {canPrepareAgenda ? (
            <button type="button" className="btn btn-sm" onClick={() => setPreparingAgenda(true)}>
              {hasResumableAgenda ? "Resume Agenda…" : "Prepare Agenda…"}
            </button>
          ) : null}
          {actions}
        </div>
      ) : null}
      {showEnableAiHint ? (
        <p className="meeting-prep-ai-hint">
          <button type="button" className="btn-link" onClick={onOpenAiSettings}>Enable Meeting AI in Settings…</button>
        </p>
      ) : null}
    </div>
    {prep.loading && !context ? <p className="context-status" role="status">Loading preparation…</p> : null}
    {prep.error ? <p className="context-status" role="alert">{prep.error} <button type="button" className="btn-link" onClick={prep.reload}>Try Again</button></p> : null}
    {context ? <>
      {!context.event ? <p className="context-status">This meeting isn't in this device's calendar cache, so only its notes are shown.</p> : null}
      {ended ? followThroughSection : null}
      {contactNotes.length ? <ContextSection
        key={collapseContactNotes ? "contact-notes-collapsed" : "contact-notes-open"}
        id={collapseContactNotes ? "meeting-prep-contact-notes-large" : "meeting-prep-contact-notes"}
        title="Contact notes"
        count={contactNotes.length}
        defaultCollapsed={collapseContactNotes}
        rows={contactNotes.map((item) => <ContextRow
          key={item.contactId}
          className="meeting-prep-contact-note"
          icon={<UserRound size={ICON_SIZE.sm} />}
          title={item.title}
          detail={item.notes}
          onActivate={onOpenContact ? () => onOpenContact(item.contactId) : undefined}
        />)} /> : null}
      {promises.length ? <ContextSection id="meeting-prep-promises" title="Open promises" count={promises.length}
        rows={promiseRows(promises)}
        footer={context.promises?.omitted ? <p className="context-status">{context.promises.omitted} more not shown.</p> : null} /> : null}
      <ContextSection id="meeting-prep-commitments" title="Open commitments" count={definite.length}
        rows={commitmentRows(definite)}
        footer={<>
          {context.commitments.message ? <p className="context-status">{context.commitments.message}</p> : null}
          {sectionStatus({ ...context.commitments, items: definite }, "No open commitments in this meeting's notes or invitation.")}
        </>} />
      {candidates.length ? <ContextSection id="meeting-prep-candidates" title="Possibly related" count={candidates.length}
        note="Open tasks on conversations with attendees. They may not be about this meeting."
        rows={commitmentRows(candidates)} /> : null}
      <ContextSection id="meeting-prep-mail" title="Conversations" count={related.length}
        actions={scopeAction}
        note={context.mailScope.length ? `Looking in ${context.mailScope.join(", ")}, last ${context.limits.mailLookbackDays} days` : undefined}
        rows={conversationRows(related)}
        footer={<>
          {noMailAccounts ? <p className="context-status"><span>Connect a mail account to see related conversations.</span>{onAddMailAccount ? <> <button type="button" className="btn-link" onClick={onAddMailAccount}>Add Mail Account</button></> : null}</p>
            : conversations?.status === "scopeRequired" ? <p className="context-status">{conversations.message}</p> : null}
          {!noMailAccounts && conversations?.status === "unavailable" ? <p className="context-status">{conversations.message}</p> : null}
          {!noMailAccounts && conversations && conversations.status !== "unavailable" && conversations.status !== "scopeRequired" && related.length === 0
            ? <p className="context-status">{otherMail.length ? "No mail about this meeting or with multiple attendees." : "No recent mail about this meeting or with its attendees."}</p> : null}
        </>} />
      {otherMail.length || conversations?.omitted ? <ContextSection
        key={related.length > 0 ? "other-collapsed" : "other-open"}
        id={related.length > 0 ? "meeting-prep-other-mail" : "meeting-prep-other-mail-primary"}
        title="Other mail with attendees"
        count={otherMail.length}
        defaultCollapsed={related.length > 0}
        rows={conversationRows(otherMail)}
        footer={conversations?.omitted ? <p className="context-status">{conversations.omitted} more not shown.</p> : null} /> : null}
      {files.length ? <ContextSection id="meeting-prep-files" title="Files" count={files.length}
        rows={fileRows(files)}
        footer={<>
          {fileError ? <p className="form-error" role="alert">{fileError}</p> : null}
          {context.files?.omitted ? <p className="context-status">{context.files.omitted} more not shown.</p> : null}
        </>} /> : null}
      <ContextSection id="meeting-prep-this" title="This meeting" count={context.thisMeeting.items.length}
        rows={sourceRows(context.thisMeeting.items, "this")}
        footer={<>
          {sectionStatus(context.thisMeeting, "No notes for this meeting yet.")}
          {onAddNote && context.thisMeeting.items.length === 0 && context.thisMeeting.status !== "unavailable"
            ? <p className="context-status"><button type="button" className="btn-link" onClick={onAddNote}>Add Note</button> to start this meeting's notes in its day's note.</p> : null}
        </>} />
      {reference ? <EventRecordings occurrence={reference} /> : null}
      <ContextSection id="meeting-prep-previous" title="Previous meetings" count={context.previousMeetings.items.length}
        rows={occurrenceRows(context.previousMeetings.items)}
        footer={sectionStatus(context.previousMeetings, context.event?.seriesId ? "No notes from earlier meetings in this series." : "This meeting doesn't repeat.")} />
      {context.seriesNotes.items.length || context.seriesNotes.status === "unavailable" ? <ContextSection id="meeting-prep-series" title="Series notes" count={context.seriesNotes.items.length}
        rows={sourceRows(context.seriesNotes.items, "series")}
        footer={sectionStatus(context.seriesNotes, "")} /> : null}
      {relatedNotes.length ? <ContextSection id="meeting-prep-related-notes" title="Related notes" count={relatedNotes.length}
        rows={sourceRows(relatedNotes, "related")}
        footer={context.relatedNotes?.omitted ? <p className="context-status">{context.relatedNotes.omitted} more not shown.</p> : null} /> : null}
      {!ended ? followThroughSection : null}
    </> : null}
    {reviewing && context && onFollowThroughSaved ? <MeetingFollowThroughDialog
      event={event}
      context={context}
      ownAddresses={ownAddresses}
      today={today ?? localDay(new Date())}
      onClose={() => setReviewing(false)}
      onAddNote={onAddNote}
      onSaved={(saved) => { setReviewing(false); onFollowThroughSaved(saved); }}
    /> : null}
    {drafting && context && onOpenFollowUp ? <MeetingFollowUpDialog
      event={event}
      context={context}
      items={itemsFromSection(context.followThrough.items.at(-1)?.text ?? "")}
      mailAccounts={mailAccounts}
      ownAddresses={ownAddresses}
      onClose={() => setDrafting(false)}
      onOpen={onOpenFollowUp}
    /> : null}
    {choosingScope && !noMailAccounts ? <MeetingMailScopeDialog
      accounts={mailAccounts}
      chosen={context?.mailScope ?? []}
      onClose={() => setChoosingScope(false)}
      onChoose={(accounts) => { prep.setMailScope(accounts); setChoosingScope(false); }}
    /> : null}
    {preparingAgenda && reference && context?.event ? <MeetingPrepAgendaDialog
      event={event}
      reference={reference}
      context={context}
      mailScope={prep.mailScope}
      ownAddresses={ownAddresses}
      initialDraft={activeAgendaDraft}
      onDraftChange={(draft) => setAgendaDraftState({ key: meetingKey, draft })}
      onClose={() => setPreparingAgenda(false)}
      onOpenNote={onOpenNote}
      onOpenThread={onOpenThread}
      onOpenTask={onOpenTask}
      onAgendaSaved={(saved) => {
        setAgendaDraftState(null);
        setPreparingAgenda(false);
        onAgendaSaved?.(saved);
      }}
    /> : null}
  </section>;
}

/** Choose which mail accounts preparation looks in for related mail. */
export function MeetingMailScopeDialog({ accounts, chosen, onChoose, onClose }: {
  accounts: readonly MailAccountChoice[];
  chosen: readonly string[];
  onChoose(accounts: string[]): void;
  onClose(): void;
}) {
  const [selected, setSelected] = useState(() => new Set(chosen));
  const first = useRef<HTMLInputElement>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onChoose(accounts.map((account) => account.email).filter((email) => selected.has(email)));
  };
  return <Modal title="Mail Accounts for This Meeting" initialFocusRef={first} onClose={onClose}>
    <form className="modal-form" onSubmit={submit} onKeyDown={submitOnModEnter}>
      <p className="modal-form-hint">Preparation looks for recent mail with this meeting's attendees in the accounts you choose. Mail stays on this device.</p>
      {accounts.length ? accounts.map((account, index) => <label key={account.email} className="modal-form-check">
        <input ref={index === 0 ? first : undefined} type="checkbox" checked={selected.has(account.email)} onChange={(change) => setSelected((current) => {
          const next = new Set(current);
          if (change.target.checked) next.add(account.email); else next.delete(account.email);
          return next;
        })} />
        {account.label}
      </label>) : <p className="context-status">No mail accounts are connected on this device.</p>}
      <div className="modal-form-actions">
        <button type="button" className="btn" onClick={onClose}>Cancel</button>
        <button type="submit" className="btn btn-primary" disabled={selected.size === 0}>Look in These Accounts</button>
      </div>
    </form>
  </Modal>;
}
