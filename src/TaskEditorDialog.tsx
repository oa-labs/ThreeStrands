import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Mail } from "lucide-react";
import { Modal } from "./AppChrome";
import { AttachmentIcon } from "./AttachmentIcon";
import { convertDueInputValue, dateTimeInputValue, friendlyZoneName, isValidTimeZone, timeZoneChoices } from "./calendarTime";
import { mailClient } from "./data/client";
import type { Goal, TaskAttachment, TaskDueKind, TaskKind, TaskMailAttachmentRef } from "./domain";
import { errorMessage } from "./errors";
import { formatPeriod, GOAL_HORIZON_LABELS, GOAL_HORIZONS, goalOptionsForTask } from "./goals";
import { ICON_SIZE } from "./iconSizes";
import { AttachTaskFileButton, MAX_REPEAT_INTERVAL_DAYS, TaskAttachmentRow } from "./TaskDetailDialog";
import { submitOnModEnter } from "./submitOnModEnter";
import { MAX_TASK_ADDITION_FILES, subscribeTaskAttachmentsChanged, TASK_ATTACHMENTS_CHANGED, type TaskMailCandidate } from "./taskAttachments";
import { formatAttachmentSize } from "./threadPresentation";

export type TaskEditorValues = {
  title: string;
  notes: string | null;
  kind: TaskKind;
  dueKind: TaskDueKind;
  dueValue: string | null;
  timeZone: string | null;
  repeatIntervalDays: number | null;
  /** Present only when the dialog offers goals. */
  goalId?: string | null;
  /** Mail files checked to copy onto the new task; present only when the dialog offers mail files. */
  selectedAttachments?: TaskMailAttachmentRef[];
};

type TaskEditorInitial = Partial<TaskEditorValues> & Pick<TaskEditorValues, "title">;

function defaultTimeZone(initial?: string | null): string {
  const trimmed = initial?.trim();
  if (trimmed && isValidTimeZone(trimmed)) return trimmed;
  return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
}

function formatDueDayLabel(kind: TaskDueKind, value: string): string | null {
  if (kind === "none" || !value) return null;
  let parsed: Date;
  if (kind === "date") {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
    if (!match) return null;
    parsed = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  } else {
    parsed = new Date(value);
  }
  if (Number.isNaN(parsed.getTime())) return null;
  return new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", year: "numeric" }).format(parsed);
}

function normalizedDueValue(kind: TaskDueKind, value: string): string | null {
  if (kind === "none" || !value) return null;
  if (kind === "date") return value;
  const parsed = new Date(value);
  return Number.isNaN(parsed.getTime()) ? value : parsed.toISOString();
}

export function TaskEditorDialog({
  initial,
  sourceSubject,
  sourceSender,
  evidence,
  submitLabel = "Add Task",
  goals,
  accountId,
  accountOptions,
  goalSuggested = false,
  mailAttachments = null,
  taskId = null,
  onClose,
  onSubmit,
  onAddNote,
}: {
  initial: TaskEditorInitial;
  /** The task account's goals; the Goal field shows once they are loaded. */
  goals?: readonly Goal[] | null;
  accountId?: string;
  accountOptions?: readonly string[];
  /** Marks the initial goal as the assistant's suggestion for the user to confirm. */
  goalSuggested?: boolean;
  sourceSubject?: string | null;
  sourceSender?: string | null;
  evidence?: string | null;
  submitLabel?: string;
  /** Mail files the new task may copy, for the Add and proposal flows; widening the dialog when there are any. */
  mailAttachments?: { primary: TaskMailCandidate[]; earlier: TaskMailCandidate[] } | null;
  /** The existing task being edited, whose pinned files the dialog lists; widening it when there are any. */
  taskId?: string | null;
  onClose(): void;
  onSubmit(values: TaskEditorValues, selectedAccount?: string): Promise<void> | void;
  /** Offered when editing an existing task. Unsaved edits are saved first; the dialog closes before the note opens. */
  onAddNote?(title: string): void;
}) {
  const [selectedAccount, setSelectedAccount] = useState("");
  const [title, setTitle] = useState(initial.title);
  const [notes, setNotes] = useState(initial.notes ?? "");
  const [kind, setKind] = useState<TaskKind>(initial.kind ?? "action");
  const [dueKind, setDueKind] = useState<TaskDueKind>(initial.dueKind ?? "none");
  const [dueValue, setDueValue] = useState(
    initial.dueKind === "datetime" ? dateTimeInputValue(initial.dueValue) : initial.dueValue ?? "",
  );
  const [timeZone, setTimeZone] = useState(() => defaultTimeZone(initial.timeZone));
  const [zoneOpen, setZoneOpen] = useState(false);
  const zoneControlsId = useId();
  const zones = useMemo(() => timeZoneChoices(timeZone), [timeZone]);
  const currentZoneLabel = useMemo(() => friendlyZoneName(timeZone), [timeZone]);
  const dueDayLabel = useMemo(() => formatDueDayLabel(dueKind, dueValue), [dueKind, dueValue]);
  const [repeatIntervalDays, setRepeatIntervalDays] = useState(initial.repeatIntervalDays?.toString() ?? "");
  const [goalId, setGoalId] = useState(initial.goalId ?? "");
  const goalOptions = goals && accountId ? goalOptionsForTask(goals, { accountId, goalId: initial.goalId ?? null }) : [];
  // A suggested goal that is gone or closed by now is not offered.
  const offeredGoalId = goalOptions.some((goal) => goal.id === goalId) ? goalId : "";
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const titleRef = useRef<HTMLInputElement>(null);
  const [selectedMail, setSelectedMail] = useState<ReadonlySet<string>>(() => new Set());
  const [earlierOpen, setEarlierOpen] = useState(false);
  const [loadedAttachments, setLoadedAttachments] = useState<{ taskId: string; items: TaskAttachment[] } | null>(null);
  const [attachmentErrorState, setAttachmentErrorState] = useState<{ taskId: string | null; message: string } | null>(null);
  const attachmentLoadSeq = useRef(0);
  const pinnedHeadingId = useId();
  const earlierListId = useId();

  const existingAttachments = taskId && loadedAttachments?.taskId === taskId ? loadedAttachments.items : [];
  const attachmentError = attachmentErrorState && attachmentErrorState.taskId === taskId ? attachmentErrorState.message : null;
  const setAttachmentError = (message: string | null) => setAttachmentErrorState(message ? { taskId, message } : null);

  useEffect(() => {
    if (!taskId) return;
    let active = true;
    const load = () => {
      const seq = ++attachmentLoadSeq.current;
      void mailClient.listTaskAttachments(taskId)
        .then((items) => { if (active && seq === attachmentLoadSeq.current) setLoadedAttachments({ taskId, items }); })
        .catch((reason) => { if (active && seq === attachmentLoadSeq.current) setAttachmentErrorState({ taskId, message: errorMessage(reason) }); });
    };
    load();
    const unsubscribe = subscribeTaskAttachmentsChanged(load);
    return () => { active = false; unsubscribe(); };
  }, [taskId]);

  const attachmentsChanged = () => { window.dispatchEvent(new Event(TASK_ATTACHMENTS_CHANGED)); };

  const mailCandidateKey = (candidate: TaskMailCandidate) => `${candidate.messageId}\u0000${candidate.attachment.id}`;
  const selectedMailRefs: TaskMailAttachmentRef[] = mailAttachments
    ? [...mailAttachments.primary, ...mailAttachments.earlier]
      .filter((candidate) => candidate.fits && selectedMail.has(mailCandidateKey(candidate)))
      .map((candidate) => ({ messageId: candidate.messageId, attachmentId: candidate.attachment.id }))
    : [];
  const tooManySelected = selectedMailRefs.length > MAX_TASK_ADDITION_FILES;
  const toggleMailCandidate = (candidate: TaskMailCandidate, checked: boolean) => {
    const key = mailCandidateKey(candidate);
    setSelectedMail((current) => {
      const next = new Set(current);
      if (checked) next.add(key); else next.delete(key);
      return next;
    });
  };

  const formKey = JSON.stringify([title, notes, kind, dueKind, dueValue, timeZone, repeatIntervalDays, goalId]);
  const [initialKey] = useState(formKey);
  const submit = async (event: React.FormEvent | null, addNote = false) => {
    event?.preventDefault();
    if (!title.trim() || busy || tooManySelected || (accountOptions && !selectedAccount)) return;
    setBusy(true);
    setError(null);
    try {
      const values: TaskEditorValues = {
        title: title.trim(),
        notes: notes.trim() || null,
        kind,
        dueKind,
        dueValue: normalizedDueValue(dueKind, dueValue),
        timeZone: dueKind === "datetime" ? timeZone : null,
        repeatIntervalDays: repeatIntervalDays ? Number(repeatIntervalDays) : null,
        ...(goals ? { goalId: offeredGoalId || null } : {}),
        ...(mailAttachments ? { selectedAttachments: selectedMailRefs } : {}),
      };
      if (addNote && formKey === initialKey) onClose();
      else if (accountOptions) await onSubmit(values, selectedAccount);
      else await onSubmit(values);
      if (addNote) onAddNote?.(values.title);
    } catch (reason) {
      setError(errorMessage(reason));
      setBusy(false);
    }
  };

  const hasGoals = Boolean(goals && goalOptions.length);
  const typeField = (
    <label><span>Type</span><select value={kind} onChange={(event) => setKind(event.target.value as TaskKind)}><option value="action">Action</option><option value="follow_up">Follow Up</option><option value="waiting_for">Waiting for Reply</option></select></label>
  );
  const goalField = hasGoals ? (
    <label>
      <span>Goal{goalSuggested && offeredGoalId && offeredGoalId === initial.goalId ? <small className="task-goal-suggested"> · Suggested</small> : null}</span>
      <select value={offeredGoalId} onChange={(event) => setGoalId(event.target.value)}>
        <option value="">No Goal</option>
        {GOAL_HORIZONS.map((horizon) => {
          const options = goalOptions.filter((goal) => goal.horizon === horizon);
          return options.length ? <optgroup key={horizon} label={GOAL_HORIZON_LABELS[horizon]}>
            {options.map((goal) => <option key={goal.id} value={goal.id}>{goal.title} ({formatPeriod(goal.period)})</option>)}
          </optgroup> : null;
        })}
      </select>
    </label>
  ) : null;
  const repeatField = kind === "follow_up" ? (
    <label><span>Repeat Every (Days)</span><input type="number" min="1" max={MAX_REPEAT_INTERVAL_DAYS} value={repeatIntervalDays} onChange={(event) => setRepeatIntervalDays(event.target.value)} placeholder="Optional" /></label>
  ) : null;
  const dueSelectField = (
    <label><span>Due</span><select value={dueKind} onChange={(event) => {
      const nextKind = event.target.value as TaskDueKind;
      setDueKind(nextKind);
      setDueValue((current) => nextKind === "none" ? "" : convertDueInputValue(current, nextKind));
      if (nextKind !== "datetime") setZoneOpen(false);
    }}><option value="none">No Due Date</option><option value="date">Date</option><option value="datetime">Date and Time</option></select></label>
  );

  const sourceBlock = sourceSubject || evidence ? (
    <div className="task-editor-source">
      {sourceSubject ? (
        <p className="task-editor-source-header">
          <Mail size={ICON_SIZE.xs} aria-hidden="true" />
          <span className="sr-only">Email: </span>
          <span className="task-editor-source-subject">{sourceSubject}</span>
          {sourceSender ? <span className="task-editor-source-sender"> · {sourceSender}</span> : null}
        </p>
      ) : null}
      {evidence ? (
        <div className="task-editor-source-quote">
          <span>From the email</span>
          <blockquote>{evidence}</blockquote>
        </div>
      ) : null}
    </div>
  ) : null;

  const mainFields = (
    <>
      <label className="task-editor-title-field"><span>Title</span><input ref={titleRef} value={title} maxLength={240} onChange={(event) => setTitle(event.target.value)} placeholder="What needs doing?" /></label>
      {accountOptions ? <label><span>Account</span><select required value={selectedAccount} onChange={(event) => setSelectedAccount(event.target.value)}>
        <option value="">Choose an account</option>{accountOptions.map((email) => <option key={email} value={email}>{email}</option>)}
      </select></label> : null}
      {hasGoals ? (
        <>
          <div className="modal-form-row">
            {typeField}
            {goalField}
          </div>
          {repeatField}
        </>
      ) : repeatField ? (
        <div className="modal-form-row">
          {typeField}
          {repeatField}
        </div>
      ) : typeField}
      {dueKind === "none" ? dueSelectField : (
        <div className="modal-form-row">
          {dueSelectField}
          <label><span>{dueKind === "date" ? "Due Date" : "Due Date and Time"}</span><input type={dueKind === "date" ? "date" : "datetime-local"} value={dueValue} onChange={(event) => setDueValue(event.target.value)} required /></label>
        </div>
      )}
      {dueKind !== "none" && (dueDayLabel || dueKind === "datetime") ? (
        <div className="task-editor-due-meta">
          {dueDayLabel ? <span className="modal-form-hint">{dueDayLabel}</span> : null}
          {dueKind === "datetime" ? (
            <button
              type="button"
              className="btn-link task-editor-zone-toggle"
              aria-expanded={zoneOpen}
              aria-controls={zoneControlsId}
              onClick={() => setZoneOpen((open) => !open)}
            >
              <span className="sr-only">{`Time Zone: ${currentZoneLabel}`}</span>
              <span aria-hidden="true">{currentZoneLabel}</span>
            </button>
          ) : null}
        </div>
      ) : null}
      {dueKind === "datetime" && zoneOpen ? (
        <div id={zoneControlsId}>
          <label>
            <span>Timezone</span>
            <select value={timeZone} onChange={(event) => setTimeZone(event.target.value)}>
              <optgroup label="Common Time Zones">
                {zones.common.map((zone) => <option key={zone.value} value={zone.value}>{zone.label}</option>)}
              </optgroup>
              <optgroup label="All Time Zones">
                {zones.all.map((zone) => <option key={zone.value} value={zone.value}>{zone.label}</option>)}
              </optgroup>
            </select>
          </label>
        </div>
      ) : null}
      <label><span>Description</span><textarea value={notes} maxLength={8000} onChange={(event) => setNotes(event.target.value)} rows={3} placeholder="Optional details" /></label>
    </>
  );

  const renderMailCandidate = (candidate: TaskMailCandidate) => {
    const key = mailCandidateKey(candidate);
    return <label key={key} className="modal-form-check">
      <input type="checkbox" checked={selectedMail.has(key)} disabled={!candidate.fits} onChange={(event) => toggleMailCandidate(candidate, event.target.checked)} />
      <AttachmentIcon filename={candidate.attachment.filename} mimeType={candidate.attachment.mimeType} size="sm" />
      <span className="task-editor-attachment-name">{candidate.attachment.filename}</span>
      <span className="task-editor-attachment-size">{formatAttachmentSize(candidate.attachment.size)}</span>
      {!candidate.fits ? <span className="task-editor-attachment-note">Too large (over 20 MB)</span> : null}
    </label>;
  };

  const mailPicker = mailAttachments && (mailAttachments.primary.length > 0 || mailAttachments.earlier.length > 0) ? (
    <fieldset className="task-editor-attachments">
      <legend className="eyebrow">Attachments</legend>
      {mailAttachments.primary.map(renderMailCandidate)}
      {mailAttachments.earlier.length ? (
        <button
          type="button"
          className="btn-link task-editor-earlier-toggle"
          aria-expanded={earlierOpen}
          aria-controls={earlierListId}
          onClick={() => setEarlierOpen((open) => !open)}
        >
          {earlierOpen
            ? "Hide files from earlier messages"
            : `${mailAttachments.earlier.length} more ${mailAttachments.earlier.length === 1 ? "file" : "files"} from earlier messages`}
        </button>
      ) : null}
      {mailAttachments.earlier.length && earlierOpen ? (
        <div id={earlierListId} className="task-editor-earlier-list">
          {mailAttachments.earlier.map(renderMailCandidate)}
        </div>
      ) : null}
      {tooManySelected ? <p className="form-error" role="alert">{`Too many files selected — attach at most ${MAX_TASK_ADDITION_FILES} from mail.`}</p> : null}
    </fieldset>
  ) : null;

  const pinnedSection = taskId ? (
    <section className="task-attachments" aria-labelledby={pinnedHeadingId}>
      <h3 id={pinnedHeadingId} className="eyebrow">Attachments</h3>
      {existingAttachments.length ? <ul className="task-attachment-list">
        {existingAttachments.map((attachment) => <TaskAttachmentRow key={attachment.id} attachment={attachment} onChanged={attachmentsChanged} onError={setAttachmentError} />)}
      </ul> : null}
      <AttachTaskFileButton taskId={taskId} onChanged={attachmentsChanged} onError={setAttachmentError} />
      {attachmentError ? <p className="form-error" role="alert">{attachmentError}</p> : null}
    </section>
  ) : null;

  const hasMailAttachments = Boolean(mailAttachments && (mailAttachments.primary.length > 0 || mailAttachments.earlier.length > 0));
  const wide = hasMailAttachments || (taskId ? existingAttachments.length > 0 : false);
  const quietAttach = taskId && !wide ? (
    <div className="task-editor-attach-quiet">
      <AttachTaskFileButton taskId={taskId} onChanged={attachmentsChanged} onError={setAttachmentError} />
      {attachmentError ? <p className="form-error" role="alert">{attachmentError}</p> : null}
    </div>
  ) : null;

  return (
    <Modal title={submitLabel === "Save Proposal" ? "Edit Task Proposal" : submitLabel === "Save Task" ? "Edit Task" : "Add Task"} className={`task-editor-modal${wide ? " task-editor-modal-wide" : ""}`} dismissible={!busy} onClose={onClose} initialFocusRef={titleRef}>
      <form className="modal-form" onSubmit={(event) => void submit(event)} onKeyDown={submitOnModEnter}>
        <div className={wide ? "task-editor-columns" : "task-editor-single"}>
          <div className="task-editor-main-column">
            {!wide ? sourceBlock : null}
            {mainFields}
            {!wide ? quietAttach : null}
          </div>
          {wide ? (
            <div className="task-editor-side-column">
              {sourceBlock}
              {mailPicker}
              {pinnedSection}
            </div>
          ) : null}
        </div>
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">{onAddNote ? <button type="button" className="btn" disabled={busy || !title.trim()} onClick={() => void submit(null, true)}>Add Note</button> : null}<button type="button" className="btn" disabled={busy} onClick={onClose}>Cancel</button><button type="submit" className="btn btn-primary" disabled={busy || !title.trim() || tooManySelected || Boolean(accountOptions && !selectedAccount)}>{busy ? "Saving…" : submitLabel}</button></div>
      </form>
    </Modal>
  );
}
