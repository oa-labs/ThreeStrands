import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { cancelAiRequest, usePendingAiRequests } from "./aiRequests";
import { readAiRequestConfig } from "./aiSettings";
import { formatEventTime, localDay } from "./calendarTime";
import { submitOnModEnter } from "./submitOnModEnter";
import { Modal } from "./AppChrome";
import { mailClient } from "./data/client";
import type {
  AcceptedFollowThrough, FollowThroughItem, FollowThroughSave,
  MeetingContext, MeetingNoteSource, MeetingRecap, MeetingRecording, RecordingReviewContext,
  RecordingSettings, ScheduleEvent,
} from "./domain";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import {
  discardFollowThroughRecovery, readFollowThroughRecovery, saveFollowThroughRecovery, summaryNoteMarkdown,
  type FollowThroughRecovery, type ReviewEvidence, type ReviewItem,
} from "./meetingFollowThrough";
import { readMeetingSummaryInstructions } from "./meetingSummaryInstructions";
import { meetingDate, meetingEventReference } from "./meetingNoteEntry";
import { meetingNoteTitle } from "./noteMeetings";
import { useMeetingNoteDateFormat } from "./meetingNoteDateFormat";
import { defaultMeetingEntry } from "./meetingPrep";
import { addMeetingToDailyNote, saveAdhocFollowThrough, saveFollowThrough } from "./noteCapture";
import { FollowThroughItemsColumn } from "./FollowThroughItemsColumn";
import { FollowThroughSummarySection } from "./FollowThroughSummarySection";
import { notePlainText } from "./notePreview";
import { announceRecordingSettingsChanged } from "./recordingEvents";
import { taskOwnerAccounts } from "./taskAccounts";

export { MeetingFollowUpDialog } from "./MeetingFollowUpDialog";

type Kind = FollowThroughItem["kind"];

/** `date` (`YYYY-MM-DD`) shifted by whole days, still a local calendar date. */
const addDays = (date: string, days: number): string => {
  const parsed = new Date(`${date}T00:00:00`);
  if (Number.isNaN(parsed.getTime())) return date;
  parsed.setDate(parsed.getDate() + days);
  return localDay(parsed);
};

/** An others' action as waiting text: the assignee's name first, unless the
 * text already starts with it. */
const waitingText = (other: ReviewItem): string => {
  const text = other.kind === "link" ? other.title : other.text;
  const assignee = other.assignee?.trim();
  if (!assignee) return text;
  const prefix = `${assignee}:`;
  return text.trimStart().toLowerCase().startsWith(prefix.toLowerCase()) ? text : `${prefix} ${text}`;
};
const dayLabel = (date: string) => new Date(`${date}T00:00:00`).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" });
const destinationLabel = (source: Pick<MeetingNoteSource, "dailyDate" | "title">) => source.dailyDate ? `Daily note, ${dayLabel(source.dailyDate)}` : source.title;
const newId = () => crypto.randomUUID();

function splitRecapItems(recap: MeetingRecap): { items: ReviewItem[]; otherActions: ReviewItem[] } {
  const items: ReviewItem[] = [];
  const otherActions: ReviewItem[] = [];
  for (const decision of recap.decisions) {
    items.push({ id: newId(), kind: "decision", text: decision.text, suggested: true, evidence: decision.evidence });
  }
  for (const action of recap.actions) {
    if (action.owner === "you") {
      items.push({ id: newId(), kind: "task", text: action.text, suggested: true, owner: "you", evidence: action.evidence });
    } else {
      otherActions.push({ id: newId(), kind: "action", text: action.text, suggested: true, owner: action.owner, assignee: action.assignee ?? null, evidence: action.evidence });
    }
  }
  for (const question of recap.openQuestions) {
    items.push({ id: newId(), kind: "question", text: question.text, suggested: true, evidence: question.evidence });
  }
  return { items, otherActions };
}

/** Fills an untouched review with a saved recap; a review the user has
 * started (a summary or any item) is kept as it is. */
function withSavedRecap(current: FollowThroughRecovery, recap: MeetingRecap): FollowThroughRecovery {
  if (current.items.length || current.summary?.trim()) return current;
  const split = splitRecapItems(recap);
  return { ...current, summary: recap.summary, items: split.items, otherActions: split.otherActions };
}

/** The notes a follow-through can be saved to: the ones "This meeting" lists, once each. */
export function followThroughDestinations(context: MeetingContext | null): MeetingNoteSource[] {
  const seen = new Set<string>();
  return (context?.thisMeeting.items ?? []).filter((source) => !seen.has(source.noteId) && Boolean(seen.add(source.noteId)));
}

/** Plain lines of the excerpt that could be picked as decisions: its nested list items, without task markers. */
function excerptLines(source: MeetingNoteSource | undefined): string[] {
  if (!source || source.kind === "linkedNote") return [];
  return source.text.split("\n").slice(1)
    .map((line) => /^[ \t]*(?:[-+*]|\d+[.)])[ \t]+(.*)$/.exec(line)?.[1] ?? "")
    .map((line) => notePlainText(line.replace(/<!--[\s\S]*?-->/g, "").replace(/^[([][ xX]?[)\]]\s*/, "")).trim())
    .filter(Boolean);
}

/**
 * The footer's recording actions, on the Attach Transcript line: Delete
 * Recording (outlined danger, left) and Don't Review. Deleting asks first
 * (the same confirmation as TranscriptDialog); Don't Review dismisses the
 * review and keeps the recording, and hides once the recording is already
 * dismissed or has a saved follow-through. While the confirmation is open
 * or either action is busy, `onLockedChange` locks the footer's Cancel and
 * Save, which would conflict. A failure reports through `onError` and
 * keeps the dialog open.
 */
function RecordingReviewActions({
  recording,
  disabled,
  onLockedChange,
  onDismissed,
  onDeleted,
  onError,
}: {
  recording: MeetingRecording;
  /** A save is in flight. */
  disabled: boolean;
  onLockedChange(locked: boolean): void;
  onDismissed(): void;
  onDeleted(): void;
  onError(message: string): void;
}) {
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => onLockedChange(confirmingDelete || busy), [confirmingDelete, busy, onLockedChange]);
  const showDontReview = !recording.reviewDismissed && !recording.reviewedOperationId;
  const dismiss = async () => {
    setBusy(true);
    try {
      await mailClient.dismissRecordingReview(recording.id);
      onDismissed();
    } catch (reason) {
      onError(errorMessage(reason));
      setBusy(false);
    }
  };
  const remove = async () => {
    setBusy(true);
    try {
      await mailClient.deleteRecording(recording.id);
      onDeleted();
    } catch (reason) {
      onError(errorMessage(reason));
      setBusy(false);
    }
  };
  return <>
    <span className="follow-through-recording-actions">
      <button type="button" className="btn btn-danger" disabled={disabled || busy || confirmingDelete} onClick={() => setConfirmingDelete(true)}>Delete Recording</button>
      {showDontReview ? <button type="button" className="btn" disabled={disabled || busy || confirmingDelete} onClick={() => void dismiss()}>Don't Review</button> : null}
    </span>
    {confirmingDelete ? <InlineConfirm
      ariaLabel="Confirm Delete Recording"
      title="Delete this recording?"
      cancelLabel="Cancel"
      onCancel={() => setConfirmingDelete(false)}
      disabled={busy}
      focusCancel
      actions={[{ label: "Delete Recording", className: "btn-danger", onClick: () => void remove() }]}
    >
      The recording, its audio, and its transcript are removed from this Mac. This can't be undone.
    </InlineConfirm> : null}
  </>;
}

/**
 * Review Follow-through: the user records the meeting's summary, decisions,
 * actions, and open questions, typed, picked from its notes, or optionally
 * summarized from a recording transcript, and saves them as one dated section.
 * Edits are kept on this device until saved or discarded, and restored after a
 * restart without repeating a save.
 */
export function MeetingFollowThroughDialog({
  event,
  context,
  ownAddresses = [],
  today,
  onClose,
  onSaved,
  onAddNote,
  recording = null,
  todaysEvents = [],
  onSelectEvent,
  taskAccounts: taskAccountsProp,
}: {
  event: ScheduleEvent | null;
  context: MeetingContext | null;
  ownAddresses?: readonly string[];
  /** The review's date, written on the section. */
  today: string;
  /** Accounts a Waiting On task can belong to, in preference order (mail
   * accounts, then calendar accounts); loaded here when omitted. */
  taskAccounts?: readonly string[];
  onClose(): void;
  onSaved(saved: FollowThroughSave & { undo(): Promise<void> }): void;
  /** Runs Add Note when the meeting has no note to save into. */
  onAddNote?(): void;
  recording?: MeetingRecording | null;
  todaysEvents?: readonly ScheduleEvent[];
  onSelectEvent?(event: ScheduleEvent | null): void;
}) {
  const reference = event ? meetingEventReference(event) : null;
  const destinations = useMemo(() => followThroughDestinations(context), [context]);
  const [restored] = useState(() => readFollowThroughRecovery(reference, Date.now(), recording?.id ?? null));
  const [record, setRecord] = useState<FollowThroughRecovery>(() => restored ?? {
    reference,
    reviewId: newId(),
    operationId: newId(),
    items: [],
    summary: "",
    attachTranscript: false,
    recordingId: recording?.id ?? null,
    adhocTitle: recording?.title ?? "",
    updatedAt: Date.now(),
    destinationNoteId: destinations.find((source) => source.kind === "excerpt")?.noteId ?? destinations[0]?.noteId ?? null,
  });
  const [sourceIndex, setSourceIndex] = useState(0);
  const [saving, setSaving] = useState(false);
  const [recordingActionsLocked, setRecordingActionsLocked] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reviewCtx, setReviewCtx] = useState<RecordingReviewContext | null>(null);
  const [recap, setRecap] = useState<MeetingRecap | null>(null);
  const [includeMyNotes, setIncludeMyNotes] = useState(false);
  const [summarizingHere, setSummarizing] = useState(false);
  const [aiError, setAiError] = useState<string | null>(null);
  const [rangeStartMin, setRangeStartMin] = useState(0);
  const [rangeEndMin, setRangeEndMin] = useState(() => Math.min(30, Math.max(1, Math.ceil((recording?.durationMs ?? 1_800_000) / 60_000))));
  const [savedSettings, setSavedSettings] = useState<RecordingSettings | null>(null);
  const [attachTranscript, setAttachTranscript] = useState(() => restored?.attachTranscript ?? false);
  const [newNoteMode, setNewNoteMode] = useState<"newLinkedNote" | "dailyNote">("newLinkedNote");
  const dirtyRef = useRef(Boolean(restored));
  const firstRef = useRef<HTMLButtonElement>(null);
  const lastText = useRef<HTMLTextAreaElement>(null);
  const summaryId = useId();
  const summaryProblemId = useId();
  const summaryBox = useRef<HTMLTextAreaElement>(null);
  // The summary shows rendered until the user edits it; typing into the empty
  // box, or Edit Summary, switches to the plain text.
  const [editingSummary, setEditingSummary] = useState(false);
  const focusSummary = useRef(false);
  const placementId = useId();
  const sourcePanelId = useId();
  const [sideBySide, setSideBySide] = useState(false);
  const columnsRef = useRef<HTMLDivElement>(null);
  const contextColumnRef = useRef<HTMLDivElement>(null);
  const itemsColumnRef = useRef<HTMLDivElement>(null);
  const movedKind = useRef<HTMLSelectElement>(null);
  const [movedItemId, setMovedItemId] = useState<string | null>(null);
  const [focusNew, setFocusNew] = useState(false);
  const [expandedEvidence, setExpandedEvidence] = useState<ReadonlySet<string>>(() => new Set());
  const pendingAi = usePendingAiRequests();
  const activeAiRequest = recording ? pendingAi.find((req) => req.command === "summarize_recording" && req.owner === recording.id) : undefined;
  // A recap requested elsewhere (Summarize with AI, when a transcription
  // finishes) shows as in progress here too, and fills the review when done.
  const summarizingElsewhere = !summarizingHere && Boolean(activeAiRequest);
  const summarizing = summarizingHere || summarizingElsewhere;
  const cancelledElsewhere = useRef(false);
  useEffect(() => { if (focusNew) { lastText.current?.focus(); setFocusNew(false); } }, [focusNew]);
  useLayoutEffect(() => {
    if (movedItemId) {
      movedKind.current?.focus();
      setMovedItemId(null);
    }
  }, [movedItemId]);
  // The two-column switch is a CSS container query, so JS mirrors it from the
  // columns' measured positions: side by side the items column starts to the
  // right of the context column. Equal lefts (stacked, or unmeasured) are
  // stacked. The dialog header's height rides along as a custom property so
  // the sticky source panel can clear the sticky header.
  useEffect(() => {
    const columns = columnsRef.current;
    const contextColumn = contextColumnRef.current;
    const itemsColumn = itemsColumnRef.current;
    if (!columns || !contextColumn || !itemsColumn || typeof ResizeObserver === "undefined") return;
    const modal = columns.closest<HTMLElement>(".follow-through-modal");
    const header = modal?.querySelector<HTMLElement>(":scope > header");
    const measure = () => {
      setSideBySide(itemsColumn.getBoundingClientRect().left > contextColumn.getBoundingClientRect().left);
      if (modal && header) {
        const height = `${Math.round(header.getBoundingClientRect().height)}px`;
        if (modal.style.getPropertyValue("--follow-through-header-h") !== height) modal.style.setProperty("--follow-through-header-h", height);
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(columns);
    if (header) observer.observe(header);
    return () => observer.disconnect();
  }, []);

  // The account a new Waiting On task belongs to: the meeting event's when
  // it can own tasks, else the first task owner, the same accounts the rest
  // of the app offers for tasks (mail, then calendar for a calendar-only
  // setup).
  const [fetchedAccounts, setFetchedAccounts] = useState<readonly string[]>([]);
  useEffect(() => {
    if (taskAccountsProp) return;
    let live = true;
    void (async () => {
      const [mail, calendar] = await Promise.all([
        mailClient.listAccounts().catch(() => []),
        mailClient.listCalendarAccounts().catch(() => []),
      ]);
      if (!live) return;
      setFetchedAccounts(taskOwnerAccounts(
        (Array.isArray(mail) ? mail : []).filter((account) => account?.onThisDevice && account?.email),
        (Array.isArray(calendar) ? calendar : []).filter((account) => account?.status === "connected" && account?.email),
      ));
    })();
    return () => { live = false; };
  }, [taskAccountsProp]);
  const taskAccounts = taskAccountsProp ?? fetchedAccounts;
  const waitingAccountId = (() => {
    const eventAccount = event?.accountId.toLowerCase();
    const matching = eventAccount ? taskAccounts.find((account) => account.toLowerCase() === eventAccount) : undefined;
    return matching ?? taskAccounts[0] ?? null;
  })();
  /** A waiting item's follow-up date starts three days after the review date. */
  const defaultFollowUp = addDays(today, 3);

  const recordingId = recording?.id ?? null;
  const restoredAttach = restored?.attachTranscript;
  useEffect(() => {
    if (!recordingId) return;
    let active = true;
    mailClient.recordingReviewContext(recordingId).then((found) => {
      if (!active) return;
      setReviewCtx(found);
      const saved = found.recap;
      if (saved) {
        setRecap(saved);
        if (!dirtyRef.current) setRecord((current) => withSavedRecap(current, saved));
      }
    }, (reason) => {
      if (active) setAiError(errorMessage(reason));
    });
    mailClient.recordingSettings().then((settings) => {
      if (!active) return;
      setSavedSettings(settings);
      if (restoredAttach === undefined) {
        setAttachTranscript(settings.attachTranscript);
      }
    }, () => {});
    return () => { active = false; };
  }, [recordingId, restoredAttach]);

  const wasSummarizingElsewhere = useRef(false);
  useEffect(() => {
    if (summarizingElsewhere) {
      wasSummarizingElsewhere.current = true;
      return;
    }
    if (!wasSummarizingElsewhere.current || !recordingId) return;
    wasSummarizingElsewhere.current = false;
    const cancelled = cancelledElsewhere.current;
    cancelledElsewhere.current = false;
    let active = true;
    mailClient.recordingReviewContext(recordingId).then((found) => {
      if (!active) return;
      setReviewCtx(found);
      const saved = found.recap;
      if (saved) {
        setRecap(saved);
        if (!dirtyRef.current) setRecord((current) => withSavedRecap(current, saved));
      } else if (!cancelled) {
        setAiError("The automatic summary didn't finish. Use Summarize to try again.");
      }
    }, (reason) => {
      if (active) setAiError(errorMessage(reason));
    });
    return () => { active = false; };
  }, [summarizingElsewhere, recordingId]);

  const edit = (change: (current: FollowThroughRecovery) => FollowThroughRecovery) => {
    dirtyRef.current = true;
    setRecord((current) => {
      const next = { ...change(current), reference, recordingId: recording?.id ?? current.recordingId ?? null };
      saveFollowThroughRecovery(next);
      return next;
    });
  };
  const setItems = (change: (items: ReviewItem[]) => ReviewItem[]) => edit((current) => ({ ...current, items: change(current.items) }));
  const add = (item: FollowThroughItem) => { setItems((items) => [...items, { ...item, id: newId() } as ReviewItem]); if (item.kind !== "link") setFocusNew(true); };
  const discard = () => {
    discardFollowThroughRecovery(record.reviewId);
    setRecord({
      ...record,
      reviewId: newId(),
      operationId: newId(),
      summary: "",
      items: [],
      otherActions: [],
    });
  };
  const close = () => {
    // A review with nothing in it isn't worth restoring.
    if (!record.items.length && !record.summary?.trim()) discardFollowThroughRecovery(record.reviewId);
    onClose();
  };

  const toggleAttachTranscript = (checked: boolean) => {
    setAttachTranscript(checked);
    edit((current) => ({ ...current, attachTranscript: checked }));
    if (savedSettings) {
      const next = { ...savedSettings, attachTranscript: checked };
      setSavedSettings(next);
      void mailClient.setRecordingSettings(next).then(() => announceRecordingSettingsChanged()).catch(() => {});
    }
  };

  const applyRecap = (nextRecap: MeetingRecap) => {
    setRecap(nextRecap);
    setEditingSummary(false);
    const split = splitRecapItems(nextRecap);
    edit((current) => ({
      ...current,
      summary: nextRecap.summary,
      items: [...current.items.filter((item) => !item.suggested), ...split.items],
      otherActions: split.otherActions,
    }));
  };

  const includeOtherAction = (other: ReviewItem, target: "task" | "action" | "waiting") => {
    if (target === "waiting" && !waitingAccountId) return;
    const promoted: ReviewItem = target === "waiting"
      ? {
        id: other.id,
        kind: "waiting",
        text: waitingText(other),
        followUp: defaultFollowUp,
        accountId: waitingAccountId!,
        suggested: other.suggested,
        owner: other.owner,
        assignee: other.assignee ?? null,
        evidence: other.evidence,
      }
      : {
        id: other.id,
        kind: target,
        text: other.kind === "link" ? other.title : other.text,
        suggested: other.suggested,
        owner: target === "task" ? "you" : other.owner,
        assignee: other.assignee ?? null,
        evidence: other.evidence,
      };
    edit((current) => ({
      ...current,
      items: [...current.items, promoted],
      otherActions: (current.otherActions ?? []).filter((candidate) => candidate.id !== other.id),
    }));
  };

  /** Changes an item's kind, giving a waiting item its date and account and
   * dropping them again for every other kind. */
  const convertKind = (item: ReviewItem, nextKind: Exclude<Kind, "link">) => {
    setMovedItemId(item.id);
    setItems((all) => all.map((other) => {
      if (other.id !== item.id || other.kind === "link") return other;
      if (nextKind === "waiting") {
        if (other.kind === "waiting") return other;
        return {
          id: other.id,
          text: other.text,
          suggested: other.suggested,
          owner: other.owner,
          assignee: other.assignee ?? null,
          evidence: other.evidence,
          kind: "waiting" as const,
          followUp: defaultFollowUp,
          accountId: waitingAccountId ?? "",
        };
      }
      if (other.kind === "waiting") {
        const { followUp: _followUp, accountId: _accountId, ...rest } = other;
        return { ...rest, kind: nextKind };
      }
      return { ...other, kind: nextKind };
    }));
  };

  const runSummarize = async () => {
    if (!recording || summarizing) return;
    setSummarizing(true);
    setAiError(null);
    try {
      const cfg = readAiRequestConfig("summarizing this recording", "meetingRecap");
      const range = reviewCtx?.overBudget ? { startMs: rangeStartMin * 60_000, endMs: rangeEndMin * 60_000 } : null;
      const instructions = readMeetingSummaryInstructions();
      const result = await mailClient.summarizeRecording(
        recording.id,
        cfg.provider,
        cfg.model,
        cfg.endpoint,
        cfg.reasoning,
        Boolean(reviewCtx?.hasUserNotes && includeMyNotes),
        range,
        instructions || null,
      );
      applyRecap(result);
    } catch (reason) {
      setAiError(errorMessage(reason));
    } finally {
      setSummarizing(false);
    }
  };

  const cancelSummarize = () => {
    if (!activeAiRequest) return;
    if (summarizingElsewhere) cancelledElsewhere.current = true;
    void cancelAiRequest(activeAiRequest.requestId);
  };

  const source = context?.thisMeeting.items[sourceIndex];
  const defaultDestinationId = destinations.find((candidate) => candidate.kind === "excerpt")?.noteId ?? destinations[0]?.noteId ?? null;
  const effectiveDestinationId = (record.destinationNoteId && destinations.some((d) => d.noteId === record.destinationNoteId))
    ? record.destinationNoteId
    : defaultDestinationId;
  const destination = destinations.find((candidate) => candidate.noteId === effectiveDestinationId) ?? null;
  // A suggested task carries its AI origin into the saved note.
  const items: FollowThroughItem[] = record.items.map(({ id: _id, suggested, evidence: _evidence, owner: _owner, assignee: _assignee, ...item }) => (
    item.kind === "task" && suggested ? { ...item, origin: "ai" as const } : item
  ) as FollowThroughItem);
  const otherActions = record.otherActions ?? [];
  // The source the left-column panel shows: the most recently opened id that
  // still resolves to an item or other action with evidence. Stacked, the same
  // set drives each item's inline expansion instead.
  const shownSource = ((): { id: string; label: string; text: string; evidence: ReviewEvidence[] } | null => {
    for (const id of [...expandedEvidence].reverse()) {
      const index = record.items.findIndex((item) => item.id === id);
      const item = record.items[index];
      if (item?.evidence?.length) {
        return { id, label: `Source for Item ${index + 1}`, text: item.kind === "link" ? item.title : item.text, evidence: item.evidence };
      }
      const other = otherActions.find((candidate) => candidate.id === id);
      if (other?.evidence?.length) {
        const text = other.kind === "link" ? other.title : other.text;
        return { id, label: `Source for ${text.slice(0, 40)}`, text, evidence: other.evidence };
      }
    }
    return null;
  })();
  const panelSource = sideBySide ? shownSource : null;
  const sourceToggleId = (id: string) => `${sourcePanelId}-toggle-${id}`;
  const toggleEvidence = (id: string) => setExpandedEvidence((current) => {
    if (sideBySide) {
      return panelSource?.id === id ? new Set<string>() : new Set([id]);
    }
    const next = new Set(current);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    return next;
  });
  const closeSourcePanel = (id: string) => {
    setExpandedEvidence((current) => {
      const next = new Set(current);
      next.delete(id);
      return next;
    });
    document.getElementById(sourceToggleId(id))?.focus();
  };
  const filled = items.filter((item) => item.kind === "link" || item.text.trim());
  const summaryText = record.summary ?? "";
  const cleanSummary = summaryText.trim();
  // The summary as the save will write it, so the rendered view can't show
  // formatting the note won't keep; a summary the save would refuse stays in
  // the text box with the reason.
  const summaryView = useMemo((): { markdown: string; problem: null } | { markdown: null; problem: string } => {
    try {
      return { markdown: summaryNoteMarkdown(summaryText), problem: null };
    } catch (reason) {
      return { markdown: null, problem: errorMessage(reason) };
    }
  }, [summaryText]);
  const showSummaryText = editingSummary || !cleanSummary || summaryView.problem !== null;
  useEffect(() => {
    if (!showSummaryText || !focusSummary.current) return;
    focusSummary.current = false;
    summaryBox.current?.focus();
  }, [showSummaryText]);
  const meetingTitle = event?.title ?? ((record.adhocTitle ?? "").trim() || recording?.title || "Meeting");
  const timeLabel = recording ? new Date(recording.startedAt).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }) : "Meeting";
  const linkedIds = new Set(record.items.flatMap((item) => item.kind === "link" ? [item.task.note ? `note:${item.task.note}:${item.task.id}` : item.task.id] : []));
  const commitments = (context?.commitments.items ?? []).filter((item) => !item.candidate && !linkedIds.has(item.id));
  const hasContent = filled.length > 0 || Boolean(cleanSummary) || Boolean(recording && attachTranscript);
  const eventDay = event ? meetingDate(event) : today;
  const dateFormat = useMeetingNoteDateFormat();
  const linkedNoteTitle = meetingNoteTitle(meetingTitle, reference ? eventDay : today, dateFormat);
  const placement = reference
    ? (destination
      ? (destination.kind === "excerpt"
        ? `Adds after this meeting's line in ${destinationLabel(destination)}.`
        : `Adds at the end of “${destination.title}”, linking this meeting.`)
      : (newNoteMode === "newLinkedNote"
        ? `Creates “${linkedNoteTitle}” and links it under Meetings in the daily note for ${dayLabel(eventDay)}.`
        : `Adds under Meetings in the daily note for ${dayLabel(eventDay)}.`))
    : (newNoteMode === "newLinkedNote"
      ? `Creates “${linkedNoteTitle}” and links it under Meetings in the daily note for ${dayLabel(today)}.`
      : `Adds under Meetings in the daily note for ${dayLabel(today)}.`);

  const canSave = hasContent && (reference ? Boolean(destination || event) : Boolean(recording));

  const submit = async (submitted: FormEvent) => {
    submitted.preventDefault();
    // ⌘+Enter submits past a disabled button.
    if (saving || recordingActionsLocked || !canSave) return;
    setSaving(true); setError(null);
    const accepted: AcceptedFollowThrough = {
      date: today,
      dateFormat,
      meeting: meetingTitle,
      ...(cleanSummary ? { summary: cleanSummary } : {}),
      items: filled,
      ...(recording ? { recordingId: recording.id, attachTranscript } : {}),
    };
    try {
      let saved: FollowThroughSave & { undo(): Promise<void> };
      if (reference && destination) {
        saved = await saveFollowThrough(reference, { noteId: destination.noteId, dailyDate: destination.dailyDate, revision: destination.revision }, record.operationId, accepted);
      } else if (reference && event) {
        const entry = { ...(await defaultMeetingEntry(event, ownAddresses)), linkNote: newNoteMode === "newLinkedNote", dateFormat };
        const created = await addMeetingToDailyNote(eventDay, entry);
        const target = newNoteMode === "newLinkedNote" ? (created.meetingNote ?? created.note) : created.note;
        try {
          saved = await saveFollowThrough(reference, { noteId: target.id, dailyDate: target.dailyDate, revision: target.updatedAt }, record.operationId, accepted, async (note) => {
            await created.undo({
              meetingNoteVersion: note.id === created.meetingNote?.id ? note.updatedAt : undefined,
              dailyNoteVersion: note.id === created.note.id && note.body === created.note.body ? note.updatedAt : undefined,
            });
          });
        } catch (saveReason) {
          if (created.changed) {
            try {
              await created.undo();
            } catch (rollbackFailure) {
              throw new AggregateError([saveReason, rollbackFailure],
                `Save Follow-through failed (${errorMessage(saveReason)}). Could not fully undo the meeting note setup. ${errorMessage(rollbackFailure)}`,
                { cause: rollbackFailure });
            }
          }
          throw saveReason;
        }
      } else {
        const daily = await mailClient.getDailyNote(today);
        saved = await saveAdhocFollowThrough(today, timeLabel, daily?.updatedAt ?? null, record.operationId, accepted, newNoteMode === "newLinkedNote");
      }
      discardFollowThroughRecovery(record.reviewId);
      onSaved(saved);
    } catch (reason) {
      setError(errorMessage(reason));
      setSaving(false);
    }
  };

  const hasSuggested = record.items.some((item) => item.suggested);
  const hasRecapNotice = Boolean(reviewCtx?.notesExcludedFromAi || reviewCtx?.overBudget || recap?.withheldCount || aiError);
  // Wide two-column layout only with a recording or a source excerpt.
  const reviewWide = Boolean(recording) || (context?.thisMeeting.items.length ?? 0) > 0;

  return <Modal title="Review Follow-through" className={`follow-through-modal follow-through-review${reviewWide ? " follow-through-review-wide" : ""}`} backdropClassName="follow-through-backdrop" initialFocusRef={firstRef} onClose={close}>
    <form className="modal-form" onSubmit={(submitted) => void submit(submitted)} onKeyDown={submitOnModEnter}>
      <p className="modal-form-context">{meetingTitle} · {dayLabel(today)}</p>
      <p className="modal-form-hint">
        {recording || hasSuggested
          ? "Review what was decided and what happens next. Actions can be saved to Tasks, kept as a checklist, or left untracked."
          : "Write down what was decided and what happens next. Actions can be saved to Tasks, kept as a checklist, or left untracked."}
      </p>
      {restored ? <p className="modal-form-hint" role="status">Restored the review you hadn't saved. <button type="button" className="btn-link" onClick={discard}>Discard</button></p> : null}
      {context?.followThrough.items.length ? <p className="modal-form-hint">Already reviewed {context.followThrough.items.map((item) => item.date ? dayLabel(item.date) : destinationLabel(item)).join(", ")}. Saving adds another section.</p> : null}

      {recording && !recording.eventRef ? <>
        <label>Meeting
          <select value={event?.id ?? ""} disabled={saving || summarizing} onChange={(change) => {
            const chosen = todaysEvents.find((candidate) => candidate.id === change.target.value) ?? null;
            onSelectEvent?.(chosen);
          }}>
            <option value="">None (save to daily note)</option>
            {todaysEvents.map((candidate) => <option key={candidate.id} value={candidate.id}>{formatEventTime(candidate)} · {candidate.title}</option>)}
          </select>
        </label>
        {!event ? <label>Title
          <input value={record.adhocTitle ?? ""} maxLength={200} disabled={saving} onChange={(change) => edit((current) => ({ ...current, adhocTitle: change.target.value }))} />
        </label> : null}
      </> : null}

      <div className="follow-through-columns" ref={columnsRef}>
        <div className="follow-through-context-column" ref={contextColumnRef}>
          <FollowThroughSummarySection
            panelSource={panelSource}
            sourcePanelId={sourcePanelId}
            onCloseSourcePanel={closeSourcePanel}
            summaryId={summaryId}
            summaryProblemId={summaryProblemId}
            recording={recording}
            cleanSummary={cleanSummary}
            reviewCtx={reviewCtx}
            includeMyNotes={includeMyNotes}
            onIncludeMyNotesChange={setIncludeMyNotes}
            saving={saving}
            summarizing={summarizing}
            showSummaryText={showSummaryText}
            summaryProblem={summaryView.problem}
            onToggleEditSummary={() => {
              if (showSummaryText) { setEditingSummary(false); return; }
              focusSummary.current = true;
              setEditingSummary(true);
            }}
            recap={recap}
            hasRecapNotice={hasRecapNotice}
            rangeStartMin={rangeStartMin}
            rangeEndMin={rangeEndMin}
            onRangeStartChange={setRangeStartMin}
            onRangeEndChange={setRangeEndMin}
            onRunSummarize={() => void runSummarize()}
            hasActiveAiRequest={Boolean(activeAiRequest)}
            onCancelSummarize={cancelSummarize}
            aiError={aiError}
            summaryText={summaryText}
            summaryBox={summaryBox}
            onSummaryChange={(value) => {
              setEditingSummary(true);
              edit((current) => ({ ...current, summary: value }));
            }}
            summaryMarkdown={summaryView.markdown}
            reviewId={record.reviewId}
            onSummaryLeave={() => { if (!saving) close(); }}
          />

          {context?.thisMeeting.items.length ? <div className="modal-form-evidence">
            <label>Source
              <select value={sourceIndex} onChange={(change) => setSourceIndex(Number(change.target.value))} disabled={saving}>
                {context.thisMeeting.items.map((item, index) => <option key={`${item.noteId}:${item.start}`} value={index}>{destinationLabel(item)}</option>)}
              </select>
            </label>
            {source ? <blockquote aria-label="Source excerpt">{notePlainText(source.text.replace(/<!--[\s\S]*?-->/g, ""))}</blockquote> : null}
            {excerptLines(source).length ? <ul className="follow-through-picks" aria-label="Lines in the source">
              {excerptLines(source).map((line, index) => <li key={`${index}:${line}`}><span>{line}</span>
                <button type="button" className="btn btn-sm" disabled={saving} onClick={() => add({ kind: "decision", text: line })}>Add as Decision</button>
                <button type="button" className="btn btn-sm" disabled={saving} onClick={() => add({ kind: "task", text: line })}>Add as Task</button>
              </li>)}
            </ul> : null}
            {commitments.length ? <ul className="follow-through-picks" aria-label="Existing tasks">
              {commitments.map((task) => {
                const note = /^note:(.+):([^:]+)$/.exec(task.id);
                const noteId = note?.[1];
                const markerId = note?.[2];
                return <li key={task.id}><span>{task.title}</span>
                  <button type="button" className="btn btn-sm" disabled={saving} onClick={() => add({ kind: "link", title: task.title, task: noteId !== undefined && markerId !== undefined ? { version: 1, kind: "task", id: markerId, note: noteId } : { version: 1, kind: "task", id: task.id } })}>Link Task</button>
                </li>;
              })}
            </ul> : null}
          </div> : null}
        </div>
        <div className="follow-through-items-column" ref={itemsColumnRef}>
          <FollowThroughItemsColumn
            items={record.items}
            otherActions={otherActions}
            hasSuggested={hasSuggested}
            saving={saving}
            expandedEvidence={expandedEvidence}
            sideBySide={sideBySide}
            panelSource={panelSource}
            sourcePanelId={sourcePanelId}
            sourceToggleId={sourceToggleId}
            onToggleEvidence={toggleEvidence}
            waitingAccountId={waitingAccountId}
            lastText={lastText}
            movedKind={movedKind}
            movedItemId={movedItemId}
            firstRef={firstRef}
            onItemTextChange={(id, text) => setItems((all) => all.map((other) => other.id === id && other.kind !== "link" ? { ...other, text } : other))}
            onRemoveItem={(id) => setItems((all) => all.filter((other) => other.id !== id))}
            onConvertKind={convertKind}
            onItemFollowUpChange={(id, followUp) => setItems((all) => all.map((other) => other.id === id && other.kind === "waiting" ? { ...other, followUp } : other))}
            onAddItem={add}
            onIncludeOtherAction={includeOtherAction}
          />
        </div>
      </div>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="modal-form-actions follow-through-save-actions">
        {recording ? <div className="follow-through-recording-row">
          <label className="modal-form-check">
            <input type="checkbox" checked={attachTranscript} disabled={saving} onChange={(change) => toggleAttachTranscript(change.target.checked)} />
            Attach Transcript
          </label>
          <RecordingReviewActions
            recording={recording}
            disabled={saving}
            onLockedChange={setRecordingActionsLocked}
            onDismissed={() => { cancelSummarize(); close(); }}
            onDeleted={() => { cancelSummarize(); discardFollowThroughRecovery(record.reviewId); onClose(); }}
            onError={setError}
          />
        </div> : null}
        {/* Cancel and Save share the Save To row, so they line up with its menu. */}
        <div className="follow-through-save-row">
          <label className="follow-through-save-to">Save To
            {reference && destinations.length
              ? <select value={effectiveDestinationId ?? ""} disabled={saving} aria-describedby={placementId} onChange={(change) => edit((current) => ({ ...current, destinationNoteId: change.target.value }))}>
                {destinations.map((item) => <option key={item.noteId} value={item.noteId}>{destinationLabel(item)}</option>)}
              </select>
              : <select value={newNoteMode} disabled={saving} aria-describedby={placementId} onChange={(change) => setNewNoteMode(change.target.value as "newLinkedNote" | "dailyNote")}>
                <option value="newLinkedNote">New meeting note</option>
                <option value="dailyNote">Daily note, {dayLabel(reference ? eventDay : today)}</option>
              </select>}
          </label>
          <button type="button" className="btn" onClick={close} disabled={saving || recordingActionsLocked}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={saving || !canSave || recordingActionsLocked}>{saving ? "Saving…" : "Save Follow-through"}</button>
        </div>
        <p className="modal-form-hint follow-through-save-hint">
          <span id={placementId}>{placement}</span>
          {reference && !destinations.length && onAddNote ? <> Or <button type="button" className="btn-link" onClick={() => { onClose(); onAddNote(); }}>Add Note</button> manually to customize attendees first.</> : null}
        </p>
      </div>
    </form>
  </Modal>;
}
