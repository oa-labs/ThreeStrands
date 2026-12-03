import { useEffect, useId, useMemo, useRef, useState } from "react";
import { ChevronLeft, LoaderCircle, Sparkles } from "lucide-react";
import { AiCancelButton } from "./AiRequestControls";
import { aiProviderLabel, readAiCustomEndpointId, readAiProvider, readAiRequestConfig } from "./aiSettings";
import { emailNoteLinks, emailNoteMarkdown, MAX_DRAFT_LINKS_FOR_AI, MAX_EMAIL_NOTE_INSTRUCTION } from "./emailNoteDraft";
import { ICON_SIZE } from "./iconSizes";
import { extractNoteEntityLinks, type NoteCaptureDraft } from "./noteEntities";
import { Modal } from "./AppChrome";
import { NoteEditor } from "./NoteEditor";
import { addDays, eventDate, formatUpcomingDate, startOfLocalDay } from "./calendarTime";
import { formatClockTime, isDeclined } from "./agendaEvents";
import { upcomingMeetingsWith } from "./ContactMeetings";
import { useCalendarSchedule } from "./useCalendarSchedule";
import { mailClient } from "./data/client";
import type { Account, Message, NoteBacklink, NoteSummary, ScheduleEvent, Thread } from "./domain";
import { errorMessage, logBackgroundFailure } from "./errors";
import { defaultMeetingEntry, isPreparable } from "./meetingPrep";
import { meetingDate, meetingEventReference, primaryMeetingNote } from "./meetingNoteEntry";
import { formatNoteDate } from "./noteDates";
import { noteTargetKey, todayTarget } from "./noteDrafts";
import type { AddToNoteChoice } from "./noteCapture";
import { formatAttachmentSize } from "./threadPresentation";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";
import {
  ADD_TO_NOTE_MEETING_DAYS, MAX_ADDITION_FILES, MAX_MEETING_NOTE_SUGGESTIONS, MAX_NEW_NOTE_TITLE_CHARS,
  MAX_NOTE_ATTACHMENT_BYTES, MAX_NOTE_SEARCH_SUGGESTIONS, MAX_RECENT_NOTE_SUGGESTIONS,
} from "./addToNotePolicy";
import { isImageAttachment, messageFiles, messageSource, quoteProblem, wholeMessageText } from "./addToNote";

/** How long the picker waits after typing before searching notes. */
const SEARCH_DELAY_MS = 150;

type Option = {
  key: string;
  label: string;
  detail?: string;
  /** What choosing writes to. A meeting's note is created on submit, from the event. */
  choice?: AddToNoteChoice;
  meeting?: ScheduleEvent;
  /** Why the option can't be chosen. */
  problem?: string;
};

/** Why `text` can't name a new note, by the native rules, or null. */
function newTitleProblem(text: string): string | null {
  if ([...text].length > MAX_NEW_NOTE_TITLE_CHARS) return `A note title can be at most ${MAX_NEW_NOTE_TITLE_CHARS} characters`;
  if (/[[\]|]/.test(text)) return "A note title can't contain [, ], or |";
  if (/^\d{4}-\d{2}-\d{2}$/.test(text)) return "A date names that day's note; choose another title";
  return null;
}

const noteOption = (note: Pick<NoteSummary, "id" | "title" | "dailyDate">, detail?: string): Option => ({
  key: `note:${note.id}`,
  label: note.dailyDate ? formatNoteDate(note.dailyDate) : note.title,
  detail,
  choice: { kind: "note", id: note.id },
});

/**
 * Add to Note: choose a note, see what will be added, and copy files, all
 * from one message. Nothing is written until the user submits.
 */
export type AddToNoteSubmission = {
  choice: AddToNoteChoice;
  quote: string | null;
  dateLabel: string;
  files: string[];
  draft?: NoteCaptureDraft;
};

export function AddToNoteDialog({ draftAi = false, thread, message, quote: selected, accounts, ownAddresses, people, calendarConnected, timeZone, now: start, onClose, onSubmit }: {
  draftAi?: boolean;
  thread: Thread;
  message: Message;
  /** The passage the user had selected in the message, if any. */
  quote: string | null;
  accounts: readonly Account[];
  /** The user's addresses, left out of a meeting note's attendees. */
  ownAddresses: readonly string[];
  /** The people on the conversation other than the user. */
  people: readonly { email: string; name: string }[];
  calendarConnected: boolean;
  timeZone: string;
  now?: Date;
  onClose(): void;
  /** Adds; a rejection keeps the dialog open with its message. */
  onSubmit(input: AddToNoteSubmission): Promise<void>;
}) {
  // The clock is read once, so the day's note and the meetings stay those of the moment the dialog opened.
  const [now] = useState(() => start ?? new Date());
  const listId = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [highlighted, setHighlighted] = useState(0);
  const [userPick, setUserPick] = useState<Option | null>(null);
  const [includeText, setIncludeText] = useState(false);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [draftMode, setDraftMode] = useState(false);
  const [instruction, setInstruction] = useState("");
  const [draft, setDraft] = useState<{ title: string; body: string } | null>(null);
  const [includeSource, setIncludeSource] = useState(false);
  const [existingDestination, setExistingDestination] = useState(false);
  const [generating, setGenerating] = useState(false);
  const [draftCancelled, setDraftCancelled] = useState(false);
  const progressRef = useRef<HTMLSpanElement>(null);
  const instructionRef = useRef<HTMLTextAreaElement>(null);
  const draftTitleRef = useRef<HTMLInputElement>(null);
  const links = useMemo(() => draftAi ? emailNoteLinks(message) : [], [draftAi, message]);
  const generate = async () => {
    if (!draftAi || !instruction.trim() || generating) return;
    setGenerating(true);
    setDraftCancelled(false);
    setError(null);
    try {
      const { provider, model, endpoint, reasoning } = readAiRequestConfig("drafting a note from email", "emailNoteDraft");
      const candidates = links.slice(0, MAX_DRAFT_LINKS_FOR_AI);
      const result = await mailClient.draftEmailNote({
        threadId: thread.id, messageId: message.id, instruction: instruction.trim(),
        linkLabels: candidates.map(({ label, host }) => label === host ? host : `${label} (${host})`),
      }, provider, model, endpoint, reasoning);
      const selectedLinks = new Set(result.linkIndexes);
      setDraft({
        title: result.title,
        body: emailNoteMarkdown(result.body, candidates.filter((_, index) => selectedLinks.has(index))),
      });
    } catch (reason) {
      const message = errorMessage(reason);
      if (message === "AI request cancelled") setDraftCancelled(true);
      else setError(message);
    } finally {
      setGenerating(false);
    }
  };

  const hasDraft = draft !== null;
  useEffect(() => {
    if (!draftMode) return;
    if (generating) progressRef.current?.focus();
    else if (hasDraft) draftTitleRef.current?.focus();
    else instructionRef.current?.focus();
  }, [draftMode, generating, hasDraft]);

  // Meetings in the next few days with someone on the conversation. A range
  // fixed for the dialog's lifetime keeps the schedule cache warm.
  const [range] = useState(() => {
    const start = startOfLocalDay(now);
    return { timeMin: start.toISOString(), timeMax: addDays(start, ADD_TO_NOTE_MEETING_DAYS).toISOString() };
  });
  const { events } = useCalendarSchedule({ ...range, timeZone }, false, calendarConnected);
  const meetings = useMemo(() => !calendarConnected ? [] : upcomingMeetingsWith(
    // The range is requested, but a cached schedule may hold more than it: the window is enforced here too.
    events.filter((event) => isPreparable(event) && !isDeclined(event) && eventDate(event).getTime() < Date.parse(range.timeMax)),
    people, now.getTime(), MAX_MEETING_NOTE_SUGGESTIONS,
  ), [calendarConnected, events, people, now, range.timeMax]);
  const meetingKey = meetings.map(({ event }) => `${event.accountId}:${event.id}`).join("\n");
  const [meetingNotes, setMeetingNotes] = useState<{ key: string; notes: Map<string, NoteBacklink | null> } | null>(null);
  useEffect(() => {
    if (!meetings.length) return;
    let active = true;
    void Promise.all(meetings.map(async ({ event }) => {
      const reference = meetingEventReference(event);
      const note = reference ? primaryMeetingNote(await mailClient.noteBacklinks(reference)) : undefined;
      return [`${event.accountId}:${event.id}`, note && !note.dailyDate ? note : null] as const;
    })).then((rows) => { if (active) setMeetingNotes({ key: meetingKey, notes: new Map(rows) }); }, logBackgroundFailure("Meeting notes for Add to Note"));
    return () => { active = false; };
    // The meetings are identified by `meetingKey`; the array is rebuilt on every schedule refresh.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [meetingKey]);

  const [recent, setRecent] = useState<NoteSummary[]>([]);
  useEffect(() => {
    let active = true;
    void mailClient.listRecentNotes(MAX_RECENT_NOTE_SUGGESTIONS + 1).then((notes) => { if (active) setRecent(notes); }, logBackgroundFailure("Recent notes for Add to Note"));
    return () => { active = false; };
  }, []);

  const term = query.trim();
  const [found, setFound] = useState<{ term: string; hits: NoteSummary[] } | null>(null);
  useEffect(() => {
    if (!term) return;
    let active = true;
    const timer = window.setTimeout(() => {
      void mailClient.searchNotes(term, MAX_NOTE_SEARCH_SUGGESTIONS).then((hits) => {
        if (active) setFound({ term, hits: hits.filter((hit) => !hit.trashed).map((hit) => ({ id: hit.id, title: hit.title, dailyDate: hit.dailyDate, preview: "", updatedAt: "", visitedAt: null, trashedAt: null })) });
      }, (reason) => { if (active) setError(errorMessage(reason)); });
    }, SEARCH_DELAY_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [term]);

  const today = noteTargetKey(todayTarget(now));
  const options = useMemo<Option[]>(() => {
    if (term) {
      const hits = found?.term === term ? found.hits : [];
      const problem = newTitleProblem(term);
      const exact = hits.some((hit) => !hit.dailyDate && hit.title.trim().toLocaleLowerCase() === term.toLocaleLowerCase());
      return [
        ...hits.map((hit) => noteOption(hit)),
        ...(exact || draftMode ? [] : [{ key: "new", label: `Create note “${term}”`, choice: problem ? undefined : { kind: "new" as const, title: term }, problem: problem ?? undefined }]),
      ];
    }
    const rows: Option[] = [];
    for (const { event } of meetings) {
      const note = meetingNotes?.key === meetingKey ? meetingNotes.notes.get(`${event.accountId}:${event.id}`) : undefined;
      if (note === undefined || (draftMode && !note)) continue;
      const when = `meeting ${formatUpcomingDate(event, now).toLocaleLowerCase()}${event.allDay ? "" : ` ${formatClockTime(eventDate(event))}`}`;
      rows.push(note
        ? { key: `meeting:${event.id}`, label: note.title, detail: when, choice: { kind: "note", id: note.noteId } }
        : { key: `meeting:${event.id}`, label: `Create a note for “${event.title}”`, detail: when, meeting: event });
    }
    rows.push({ key: "today", label: "Today's note", detail: formatNoteDate(today.slice("daily:".length)), choice: { kind: "note", id: today } });
    const taken = new Set(rows.flatMap((row) => row.choice?.kind === "note" ? [row.choice.id] : []));
    rows.push(...recent.filter((note) => !taken.has(note.id)).slice(0, MAX_RECENT_NOTE_SUGGESTIONS).map((note) => noteOption(note, "Recently opened")));
    return rows;
  }, [term, found, meetings, meetingNotes, meetingKey, recent, today, now, draftMode]);
  // Until the user picks, the first suggestion is chosen (a meeting's note when one is offered,
  // else today's note); it follows the suggestions as they load. A search chooses nothing by itself.
  const chosen = userPick ?? (term || draftMode ? null : options[0] ?? null);
  const active = options.length ? Math.min(highlighted, options.length - 1) : -1;

  const source = messageSource(message, accounts, now);
  const text = wholeMessageText(message);
  const quote = draftMode ? null : selected ?? (includeText && text ? text : null);
  const draftBody = draft?.body.trim() ?? "";
  const newDraft = draftMode && !existingDestination;
  const draftTitle = draft?.title.trim() ?? "";
  const titleProblem = newDraft ? newTitleProblem(draftTitle) : null;
  const draftProblem = extractNoteEntityLinks(draft?.body ?? "").unclosedFence ? "Close the code block before saving the note." : null;
  const problem = draftMode ? draftProblem ?? titleProblem : quoteProblem(quote);
  const { files, webImages } = useMemo(() => messageFiles(message), [message]);
  const imageCount = files.filter(isImageAttachment).length;
  const tooManyFiles = picked.size > MAX_ADDITION_FILES;
  const hasDestination = newDraft ? Boolean(draftTitle) : Boolean(chosen);
  const canSubmit = hasDestination && !problem && !tooManyFiles && !saving && !generating
    && (!draftMode || Boolean(draft && draftBody));

  const choose = (option: Option) => {
    if (saving || (!option.choice && !option.meeting)) return;
    setUserPick(option);
    setError(null);
  };
  const submit = async () => {
    if (!canSubmit) return;
    setSaving(true); setError(null);
    try {
      const choice: AddToNoteChoice | undefined = newDraft ? { kind: "new", title: draftTitle } : chosen?.meeting
        ? { kind: "meeting", date: meetingDate(chosen.meeting), entry: await defaultMeetingEntry(chosen.meeting, ownAddresses) }
        : chosen?.choice;
      if (!choice) throw new Error("Choose a note first.");
      await onSubmit({
        choice, quote, dateLabel: source.dateLabel, files: files.filter((file) => picked.has(file.id)).map((file) => file.id),
        ...(draftMode ? { draft: { body: draftBody, includeSource } } : {}),
      });
    } catch (reason) {
      setError(errorMessage(reason));
      setSaving(false);
    }
  };

  const toggleFile = (id: string, on: boolean) => setPicked((current) => { const next = new Set(current); if (on) next.add(id); else next.delete(id); return next; });
  const countText = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;
  const otherFiles = files.length - imageCount;
  const summary = [imageCount ? countText(imageCount, "image", "images") : "", otherFiles ? countText(otherFiles, "other file", "other files") : ""].filter(Boolean).join(" and ");

  const formAction = () => draftMode && !hasDraft ? generate() : submit();
  const backToQuickCapture = () => {
    setDraftMode(false);
    setDraftCancelled(false);
    setError(null);
    requestAnimationFrame(() => inputRef.current?.focus());
  };

  return <Modal title="Add to Note" className={draftMode ? "add-to-note-modal add-to-note-draft-modal" : "add-to-note-modal"}
    initialFocusRef={inputRef} dismissible={!generating && !saving} onClose={onClose}
    beforeHeading={draftMode ? <div className="add-to-note-back">
      <button type="button" className="btn-link" aria-label="Back to Quick Capture" disabled={generating || saving} onClick={backToQuickCapture}>
        <ChevronLeft size={ICON_SIZE.sm} aria-hidden="true" />Quick Capture
      </button>
    </div> : null}>
    <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void formAction(); }}
      onKeyDown={(event) => {
        if (event.key === "Enter" && (event.metaKey || event.ctrlKey) && !event.nativeEvent.isComposing) {
          event.preventDefault();
          void formAction();
        }
      }}>
      {draftAi && !draftMode ? <div>
        <button type="button" className="btn" disabled={saving} onClick={() => {
          setDraftMode(true);
          setError(null);
        }}><Sparkles size={ICON_SIZE.sm} aria-hidden="true" />Draft with AI</button>
      </div> : null}
      {draftMode ? <section className="add-to-note-adding" aria-label="Note draft">
        {!draft ? <>
          <label htmlFor={`${listId}-instruction`}>What should the draft include?</label>
          <textarea id={`${listId}-instruction`} ref={instructionRef} rows={3} maxLength={MAX_EMAIL_NOTE_INSTRUCTION}
            value={instruction} disabled={generating} onChange={(event) => setInstruction(event.target.value)} />
          <p id={`${listId}-disclosure`} className="modal-form-hint">Sends this message’s text, link labels, and your instruction to {aiProviderLabel(readAiProvider(), readAiCustomEndpointId())}.</p>
        </> : <>
          {!existingDestination ? <label>Title
            <input ref={draftTitleRef} value={draft.title} disabled={saving} onChange={(event) => setDraft({ ...draft, title: event.target.value })} />
          </label> : null}
          <div className="add-to-note-draft-field">
            <span className="add-to-note-field-label">Note text</span>
            <NoteEditor noteKey={listId} label="Note text" mode="hide" value={draft.body} readOnly={saving}
              onChange={(body) => setDraft((current) => current && { ...current, body })}
              onLeave={() => { if (!saving) onClose(); }} />
          </div>
          {problem ? <p className="form-error" role="alert">{problem}</p> : null}
        </>}
      </section> : null}
      {draftMode && draft ? <fieldset className="add-to-note-save-options">
        <legend>Save options</legend>
        <label className="modal-form-check"><input type="checkbox" checked={includeSource} disabled={saving}
          onChange={(event) => setIncludeSource(event.target.checked)} />Include conversation link</label>
        <label className="modal-form-check"><input type="checkbox" checked={existingDestination} disabled={saving} onChange={(event) => {
          setExistingDestination(event.target.checked);
          setUserPick(null);
          setQuery("");
          setHighlighted(0);
        }} />Add to an existing note</label>
      </fieldset> : null}
      {(!draftMode || (draft && existingDestination)) ? <div className="add-to-note-picker">
        <label htmlFor={`${listId}-input`}>Note</label>
        <input {...SEARCH_INPUT_ATTRIBUTES} id={`${listId}-input`} ref={inputRef} role="combobox" aria-expanded="true" aria-controls={listId} aria-autocomplete="list"
          aria-activedescendant={active >= 0 ? `${listId}-option-${active}` : undefined} aria-describedby={chosen ? `${listId}-chosen` : undefined}
          placeholder={draftMode ? "Search notes" : "Search notes or create one"} value={query} disabled={saving}
          onChange={(change) => { setQuery(change.target.value); setHighlighted(0); }}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown") { event.preventDefault(); setHighlighted(Math.min(active + 1, options.length - 1)); }
            else if (event.key === "ArrowUp") { event.preventDefault(); setHighlighted(Math.max(active - 1, 0)); }
            else if (event.key === "Enter" && !event.metaKey && !event.ctrlKey && !event.nativeEvent.isComposing) { event.preventDefault(); if (options[active]) choose(options[active]); }
          }} />
        <ul id={listId} role="listbox" aria-label="Notes" className="add-to-note-options">
          {options.map((option, index) => <li key={option.key} id={`${listId}-option-${index}`} role="option" aria-selected={chosen?.key === option.key} aria-disabled={option.choice || option.meeting ? undefined : true}
            className={`add-to-note-option${index === active ? " active" : ""}`} onMouseEnter={() => setHighlighted(index)} onMouseDown={(event) => event.preventDefault()} onClick={() => choose(option)}>
            <span>{option.label}</span>
            {option.problem ? <small>{option.problem}</small> : option.detail ? <small>{option.detail}</small> : null}
          </li>)}
        </ul>
        <p id={`${listId}-chosen`} className="modal-form-hint" role="status">{chosen ? `Adding to ${chosen.label}` : "Choose a note"}</p>
      </div> : null}

      {!draftMode ? <section className="add-to-note-adding" aria-label="Adding">
        <h3>Adding</h3>
        {selected !== null || (includeText && text) ? <>
          <blockquote className="add-to-note-quote">{quote}</blockquote>
          <p className="modal-form-hint">From {source.label}, {source.dateLabel}</p>
        </> : <p className="modal-form-hint">A link to the conversation, “{thread.subject.trim() || "(No subject)"}”</p>}
        {selected === null ? <label className="modal-form-check"><input type="checkbox" checked={includeText} disabled={saving || !text} aria-describedby={text ? undefined : `${listId}-no-text`} onChange={(change) => setIncludeText(change.target.checked)} />Include message text</label> : null}
        {selected === null && !text ? <p id={`${listId}-no-text`} className="modal-form-hint">This message has no text.</p> : null}
        {problem ? <p className="form-error" role="alert">{problem}</p> : null}
      </section> : null}

      {(!draftMode || draft) && webImages > 0 && files.length === 0
        ? <p className="modal-form-hint">{countText(webImages, "Web image", "Web images")} left out.</p>
        : null}
      {(!draftMode || draft) && files.length > 0 ? <fieldset className="add-to-note-files">
        <legend>Files</legend>
        {summary ? <p className="modal-form-hint">{summary} from this message</p> : null}
        {files.map((file) => <label key={file.id} className="modal-form-check">
          <input type="checkbox" checked={picked.has(file.id)} disabled={saving || !file.fits} aria-describedby={file.fits ? undefined : `${listId}-${file.id}-big`} onChange={(change) => toggleFile(file.id, change.target.checked)} />
          <span>{file.filename}</span><small>{formatAttachmentSize(file.size)}</small>
          {file.fits ? null : <small id={`${listId}-${file.id}-big`}>Larger than {MAX_NOTE_ATTACHMENT_BYTES / (1024 * 1024)} MB, the most a note can hold</small>}
        </label>)}
        {webImages ? <p className="modal-form-hint">{countText(webImages, "image loads", "images load")} from the web and can't be copied, so {webImages === 1 ? "it was" : "they were"} left out.</p> : null}
        {tooManyFiles ? <p className="form-error" role="alert">A note can take at most {MAX_ADDITION_FILES} files at a time.</p> : null}
      </fieldset> : null}

      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="modal-form-actions">
        {draftMode && !hasDraft ? <span ref={progressRef} role="status" tabIndex={-1} className="add-to-note-draft-status">
          {generating ? <><LoaderCircle className="spin" size={ICON_SIZE.sm} aria-hidden="true" />Drafting your note…</>
            : draftCancelled ? "Drafting stopped." : null}
        </span> : null}
        {generating ? <AiCancelButton command="ai_draft_email_note" owner={message.id} label="Stop Drafting" />
          : <>
            <button type="button" className="btn" onClick={onClose} disabled={saving}>Cancel</button>
            {draftMode && !hasDraft
              ? <button type="submit" className="btn btn-primary" aria-describedby={`${listId}-disclosure`} disabled={!instruction.trim()}>Generate Draft</button>
              : <button type="submit" className="btn btn-primary" disabled={!canSubmit}>{draftMode ? (saving ? "Saving…" : "Save Note") : (saving ? "Adding…" : "Add to Note")}</button>}
          </>}
      </div>
    </form>
  </Modal>;
}
