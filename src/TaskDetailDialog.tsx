import { DoneByEmail } from "./DoneByEmail";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Modal } from "./AppChrome";
import { convertDueInputValue, dateTimeInputValue, isValidTimeZone, listSupportedTimeZones } from "./calendarTime";
import { isEditableTarget } from "./commands";
import type { Goal, TaskAttachment, TaskDueKind, TaskKind, TaskStatus, ThreadTask, UpdateTaskRequest } from "./domain";
import { errorMessage } from "./errors";
import { formatPeriod, GOAL_HORIZON_LABELS, GOAL_HORIZONS, goalOptionsForTask } from "./goals";
import { AttachmentIcon } from "./AttachmentIcon";
import { InlineConfirm } from "./InlineConfirm";
import { mailClient } from "./data/client";
import { MAX_TASK_ATTACHMENT_BYTES, subscribeTaskAttachmentsChanged, TASK_ATTACHMENTS_CHANGED } from "./taskAttachments";
import { normalizeTaskStatus } from "./taskViews";
import { formatAttachmentSize } from "./threadPresentation";

/** The longest repeat interval the task store accepts. */
export const MAX_REPEAT_INTERVAL_DAYS = 365;

export type TaskDetailDrafts = {
  title: string;
  notes: string;
  kind: TaskKind;
  dueKind: TaskDueKind;
  dueValue: string;
  timeZone: string;
  repeatIntervalDays: string;
  /** "" for no goal. */
  goalId: string;
};

function localTimeZone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC";
}

export function taskDetailDrafts(task: ThreadTask): TaskDetailDrafts {
  return {
    title: task.title,
    notes: task.notes ?? "",
    kind: task.kind,
    dueKind: task.dueKind,
    dueValue: task.dueKind === "datetime" ? dateTimeInputValue(task.dueValue) : task.dueValue ?? "",
    timeZone: task.timeZone ?? localTimeZone(),
    repeatIntervalDays: task.repeatIntervalDays?.toString() ?? "",
    goalId: task.goalId ?? "",
  };
}

/**
 * The saved fields that differ from the task, plus messages for fields that
 * cannot be saved yet. Invalid or incomplete fields are left out of the
 * request so every valid edit still saves.
 */
export function taskDetailChanges(task: ThreadTask, drafts: TaskDetailDrafts): { request: Omit<UpdateTaskRequest, "id">; errors: string[] } {
  const request: Omit<UpdateTaskRequest, "id"> = {};
  const errors: string[] = [];

  const title = drafts.title.trim();
  if (!title) errors.push("A task needs a title.");
  else if (title !== task.title) request.title = title;

  const notes = drafts.notes.trim() || null;
  if (notes !== (task.notes ?? null)) request.notes = notes;

  if (drafts.kind !== task.kind) request.kind = drafts.kind;
  if ((drafts.goalId || null) !== (task.goalId ?? null)) request.goalId = drafts.goalId || null;

  if (drafts.kind === "follow_up") {
    const raw = drafts.repeatIntervalDays.trim();
    const repeat = raw ? Number(raw) : null;
    if (repeat !== null && (!Number.isInteger(repeat) || repeat < 1 || repeat > MAX_REPEAT_INTERVAL_DAYS)) {
      errors.push(`Repeat every 1 to ${MAX_REPEAT_INTERVAL_DAYS} days.`);
    } else if (repeat !== (task.repeatIntervalDays ?? null)) {
      request.repeatIntervalDays = repeat;
    }
  }

  if (drafts.dueKind === "none") {
    if (task.dueKind !== "none") Object.assign(request, { dueKind: "none", dueValue: null, timeZone: null });
  } else if (drafts.dueValue) {
    const zone = drafts.timeZone.trim() || localTimeZone();
    if (drafts.dueKind === "datetime" && !isValidTimeZone(zone)) {
      errors.push("Choose a valid timezone, such as America/New_York.");
    } else {
      const parsed = new Date(drafts.dueValue);
      const dueValue = drafts.dueKind === "date" || Number.isNaN(parsed.getTime()) ? drafts.dueValue : parsed.toISOString();
      const timeZone = drafts.dueKind === "datetime" ? zone : null;
      if (drafts.dueKind !== task.dueKind || dueValue !== (task.dueValue ?? null) || timeZone !== (task.timeZone ?? null)) {
        Object.assign(request, { dueKind: drafts.dueKind, dueValue, timeZone });
      }
    }
  }

  return { request, errors };
}

/** One pinned task file: its name opens it, with Save and confirmed Remove beside it. A file still arriving shows "Syncing…" and disables Open and Save; Remove stays available. */
export function TaskAttachmentRow({ attachment, stacked = false, onChanged, onError }: {
  attachment: TaskAttachment;
  stacked?: boolean;
  onChanged(): void;
  onError(message: string | null): void;
}) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const removeRef = useRef<HTMLButtonElement>(null);
  const open = () => {
    onError(null);
    void mailClient.openTaskAttachment(attachment.id).catch((reason) => onError(errorMessage(reason)));
  };
  const save = () => {
    onError(null);
    void mailClient.saveTaskAttachment(attachment.id).catch((reason) => onError(errorMessage(reason)));
  };
  const confirmRemove = () => {
    setBusy(true);
    onError(null);
    void mailClient.removeTaskAttachment(attachment.id)
      .then(() => { setConfirming(false); onChanged(); })
      .catch((reason) => { setBusy(false); onError(errorMessage(reason)); });
  };
  return <li className="task-attachment-row">
    <AttachmentIcon filename={attachment.name} mimeType={attachment.mimeType} size="sm" />
    <button type="button" className="btn-link task-attachment-open" disabled={!attachment.available} onClick={open}>{attachment.name}</button>
    <span className="task-attachment-size">{formatAttachmentSize(attachment.size)}</span>
    {!attachment.available ? <span className="task-attachment-syncing">Syncing…</span> : null}
    <button type="button" className="btn btn-sm" disabled={!attachment.available || busy} aria-label={`Save ${attachment.name} as…`} onClick={save}>Save</button>
    <button ref={removeRef} type="button" className="btn btn-sm" disabled={busy || confirming} aria-label={`Remove ${attachment.name}`} onClick={() => setConfirming(true)}>Remove</button>
    {confirming ? (
      <div className="task-attachment-confirm">
        <InlineConfirm
          ariaLabel={`Remove ${attachment.name}`}
          cancelLabel="Cancel"
          focusCancel
          stacked={stacked}
          disabled={busy}
          onCancel={() => { setConfirming(false); requestAnimationFrame(() => removeRef.current?.focus()); }}
          actions={[{ label: busy ? "Removing…" : "Remove", className: "btn-danger-strong", onClick: confirmRemove }]}
        >
          Remove {attachment.name} from this task across your synced devices?
        </InlineConfirm>
      </div>
    ) : null}
  </li>;
}

/** "Attach File…" backed by a hidden file input; onChanged runs once the file is stored. */
export function AttachTaskFileButton({ taskId, onChanged, onError }: {
  taskId: string;
  onChanged(): void;
  onError(message: string | null): void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  return <>
    <button type="button" className="btn btn-sm task-attach-file-button" onClick={() => inputRef.current?.click()}>Attach File…</button>
    <input
      ref={inputRef}
      type="file"
      hidden
      aria-label="Attach File…"
      onChange={(event) => {
        const file = event.target.files?.[0];
        event.target.value = "";
        if (!file) return;
        if (file.size > MAX_TASK_ATTACHMENT_BYTES) {
          onError("This file is larger than 20 MB, the most a task can hold.");
          return;
        }
        onError(null);
        void mailClient.addTaskAttachment(taskId, file)
          .then(() => { onError(null); onChanged(); })
          .catch((reason) => onError(errorMessage(reason)));
      }}
    />
  </>;
}

const STATUS_OPTIONS: { value: TaskStatus; label: string }[] = [
  { value: "open", label: "To Do" },
  { value: "in_progress", label: "In Progress" },
  { value: "completed", label: "Done" },
];

const REPEAT_PRESETS = [
  { value: "1", label: "Daily" }, { value: "7", label: "Weekly" },
  { value: "14", label: "Every 2 weeks" }, { value: "28", label: "Every 4 weeks" },
] as const;

/**
 * Every field of one task, saved as the user leaves it. Escape and Cmd+Enter
 * save what is pending and close; outside a field, j/k step to the adjacent
 * task and o opens the source conversation.
 */
export function TaskDetailDialog({
  task,
  goals = [],
  onUpdate,
  onSetStatus,
  onNavigate,
  onOpenThread,
  onClose,
  embedded = false,
  draftStore,
}: {
  embedded?: boolean;
  draftStore?: Map<string, TaskDetailDrafts>;
  task: ThreadTask;
  /** Goals the task may support; only active goals in its account are offered. */
  goals?: readonly Goal[];
  onUpdate(request: Omit<UpdateTaskRequest, "id">): Promise<void>;
  onSetStatus(status: TaskStatus): void;
  onNavigate(direction: -1 | 1): void;
  onOpenThread(threadId: string): void;
  onClose(): void;
}) {
  // Key drafts by task id in one state entry and derive the current task's
  // drafts in render. A separate draftTaskId flag with its own setDrafts reset
  // can diverge when a DefaultLane update queued by an effect skips a SyncLane
  // task switch and replays later from a stale baseState.
  const [draftEntry, setDraftEntry] = useState(() => ({
    taskId: task.id,
    drafts: draftStore?.get(task.id) ?? taskDetailDrafts(task),
  }));
  const drafts = draftEntry.taskId === task.id ? draftEntry.drafts : draftStore?.get(task.id) ?? taskDetailDrafts(task);
  const setDrafts = (next: TaskDetailDrafts) => setDraftEntry({ taskId: task.id, drafts: next });
  const [errors, setErrors] = useState<string[]>([]);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [attachments, setAttachments] = useState<TaskAttachment[]>([]);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const attachmentsHeadingId = useId();
  const draftsRef = useRef(drafts);
  draftsRef.current = drafts;
  const bodyRef = useRef<HTMLDivElement>(null);
  const saveNoteId = useId();
  // Which task asked for a custom repeat interval; a stored value that matches no preset is custom without asking.
  const [customRepeatTaskId, setCustomRepeatTaskId] = useState<string | null>(null);
  const pendingWrites=useRef(0);
  const baseline=useRef(task);
  const latestTask=useRef(task);
  latestTask.current=task;
  if (baseline.current.id!==task.id || pendingWrites.current===0) baseline.current=task;
  const timeZones = useMemo(() => listSupportedTimeZones(), []);

  // Reset per-task view state in the render that changes tasks so the old task's
  // errors and attachments never carry into the new one.
  const [draftTaskId, setDraftTaskId] = useState(task.id);
  if (draftTaskId !== task.id) {
    setDraftTaskId(task.id);
    setErrors([]);
    setSaveError(null);
    setAttachments([]);
    setAttachmentError(null);
  }

  const attachmentLoadSeq = useRef(0);
  useEffect(() => {
    let active = true;
    const load = () => {
      const seq = ++attachmentLoadSeq.current;
      void mailClient.listTaskAttachments(task.id)
        .then((loaded) => { if (active && seq === attachmentLoadSeq.current) setAttachments(loaded); })
        .catch((reason) => { if (active && seq === attachmentLoadSeq.current) setAttachmentError(errorMessage(reason)); });
    };
    load();
    const unsubscribe = subscribeTaskAttachmentsChanged(load);
    return () => { active = false; unsubscribe(); };
  }, [task.id]);

  const attachmentsChanged = () => {
    window.dispatchEvent(new Event(TASK_ATTACHMENTS_CHANGED));
  };

  const observedTask = useRef(task);
  useEffect(() => {
    const previousTask = observedTask.current;
    observedTask.current = task;
    if (previousTask === task || previousTask.id !== task.id) return;
    const previous = taskDetailDrafts(previousTask);
    const incoming = taskDetailDrafts(task);
    setDraftEntry((current) => {
      const base = current.taskId === task.id ? current.drafts : (draftStore?.get(task.id) ?? taskDetailDrafts(task));
      const next = { ...base };
      for (const field of Object.keys(base) as (keyof TaskDetailDrafts)[]) {
        if (base[field] === previous[field]) Object.assign(next, { [field]: incoming[field] });
      }
      if (JSON.stringify(next) === JSON.stringify(incoming)) draftStore?.delete(task.id);
      else draftStore?.set(task.id, next);
      if (current.taskId === task.id && JSON.stringify(next) === JSON.stringify(base)) return current;
      draftsRef.current = next;
      return { taskId: task.id, drafts: next };
    });
  }, [task, draftStore]);

  const commit = (next: TaskDetailDrafts = draftsRef.current) => {
    const { request, errors: nextErrors } = taskDetailChanges(baseline.current, next);
    setErrors(nextErrors);
    if (Object.keys(request).length === 0) return;
    setSaveError(null);
    baseline.current={...baseline.current,...request};
    pendingWrites.current++;
    const savingId=task.id;
    onUpdate(request).then(() => {
      if (draftStore?.get(savingId) === next) draftStore.delete(savingId);
    }).catch((reason) => {
      if (latestTask.current.id===savingId) { baseline.current=latestTask.current; setSaveError(errorMessage(reason)); }
    }).finally(() => { pendingWrites.current--; });
  };

  const change = <K extends keyof TaskDetailDrafts>(field: K, value: TaskDetailDrafts[K], save = false) => {
    const next = { ...draftsRef.current, [field]: value };
    draftsRef.current = next;
    setDrafts(next);
    draftStore?.set(task.id, next);
    if (save) commit(next);
  };

  const close = () => {
    commit();
    onClose();
  };

  const navigate = (direction: -1 | 1) => {
    commit();
    onNavigate(direction);
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (embedded && event.key === "Escape") { commit(); return; }
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      close();
      return;
    }
    if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
      event.preventDefault();
      commit();
      return;
    }
    if (event.metaKey || event.ctrlKey || event.altKey || isEditableTarget(event.target)) return;
    if (event.key === "j" || event.key === "ArrowDown") {
      event.preventDefault();
      navigate(1);
    } else if (event.key === "k" || event.key === "ArrowUp") {
      event.preventDefault();
      navigate(-1);
    } else if (event.key === "o" && task.threadId) {
      event.preventDefault();
      close();
      onOpenThread(task.threadId);
    }
  };

  const repeatRaw = drafts.repeatIntervalDays.trim();
  const repeatChoice = customRepeatTaskId === task.id || (repeatRaw !== "" && !REPEAT_PRESETS.some((preset) => preset.value === repeatRaw)) ? "custom" : repeatRaw;
  const goalOptions = goalOptionsForTask(goals, task);
  const messages = [...errors, ...(saveError ? [saveError] : [])];
  const status = normalizeTaskStatus(task.status);
  const statusOptions = status === "cancelled" ? [...STATUS_OPTIONS, { value: "cancelled" as const, label: "Cancelled" }] : STATUS_OPTIONS;

  const content = (
      <div ref={bodyRef} className="modal-form task-detail-form" tabIndex={-1} onKeyDown={onKeyDown}>
        <label className="task-detail-title-field">
          <span>Title</span>
          <input
            value={drafts.title}
            onChange={(event) => change("title", event.target.value)}
            onBlur={() => commit()}
            maxLength={240}
            aria-describedby={saveNoteId}
            aria-invalid={drafts.title.trim() ? undefined : "true"}
          />
        </label>
        <div className="task-detail-row">
          <label><span>Status</span><select value={status} onChange={(event) => onSetStatus(event.target.value as TaskStatus)}>
            {statusOptions.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
          </select></label>
          <label><span>Type</span><select value={drafts.kind} onChange={(event) => change("kind", event.target.value as TaskKind, true)}>
            <option value="action">Action</option><option value="follow_up">Follow Up</option><option value="waiting_for">Waiting for Reply</option>
          </select></label>
        </div>
        <label><span>Goal</span><select value={drafts.goalId} onChange={(event) => change("goalId", event.target.value, true)}>
          <option value="">No Goal</option>
          {GOAL_HORIZONS.map((horizon) => {
            const options = goalOptions.filter((goal) => goal.horizon === horizon);
            return options.length ? <optgroup key={horizon} label={GOAL_HORIZON_LABELS[horizon]}>
              {options.map((goal) => <option key={goal.id} value={goal.id}>{goal.title} ({formatPeriod(goal.period)})</option>)}
            </optgroup> : null;
          })}
        </select></label>
        <div className="task-detail-row">
          <label><span>Due</span><select value={drafts.dueKind} onChange={(event) => {
            const nextKind = event.target.value as TaskDueKind;
            const next = { ...draftsRef.current, dueKind: nextKind, dueValue: nextKind === "none" ? "" : convertDueInputValue(draftsRef.current.dueValue, nextKind) };
            draftsRef.current = next;
            setDrafts(next);
            draftStore?.set(task.id, next);
            commit(next);
          }}><option value="none">No Due Date</option><option value="date">Date</option><option value="datetime">Date and Time</option></select></label>
          {drafts.dueKind !== "none" ? <label>
            <span>{drafts.dueKind === "date" ? "Due Date" : "Due Date and Time"}</span>
            <input type={drafts.dueKind === "date" ? "date" : "datetime-local"} value={drafts.dueValue} onChange={(event) => change("dueValue", event.target.value)} onBlur={() => commit()} />
          </label> : null}
        </div>
        {drafts.dueKind === "datetime" ? <label>
          <span>Timezone</span>
          <input list="task-detail-timezones" value={drafts.timeZone} onChange={(event) => change("timeZone", event.target.value)} onBlur={() => commit()} placeholder="America/New_York" />
          <datalist id="task-detail-timezones">{timeZones.map((zone) => <option key={zone} value={zone} />)}</datalist>
        </label> : null}
        {drafts.kind === "follow_up" ? <div className="task-detail-row">
          <label><span>Repeat</span><select value={repeatChoice} onChange={(event) => {
            const choice = event.target.value;
            if (choice === "custom") setCustomRepeatTaskId(task.id);
            else { setCustomRepeatTaskId(null); change("repeatIntervalDays", choice, true); }
          }}>
            <option value="">Never</option>
            {REPEAT_PRESETS.map((preset) => <option key={preset.value} value={preset.value}>{preset.label} ({preset.value})</option>)}
            <option value="custom">Custom…</option>
          </select></label>
          {repeatChoice === "custom" ? <label><span>Every N days</span>
            <input type="number" min="1" max={MAX_REPEAT_INTERVAL_DAYS} value={drafts.repeatIntervalDays} onChange={(event) => change("repeatIntervalDays", event.target.value)} onBlur={() => commit()} />
          </label> : null}
        </div> : null}
        <label>
          <span>Description</span>
          <textarea value={drafts.notes} onChange={(event) => change("notes", event.target.value)} onBlur={() => commit()} rows={5} maxLength={8000} placeholder="Add a description" />
        </label>
        <section className="task-attachments" aria-labelledby={attachmentsHeadingId}>
          <h3 id={attachmentsHeadingId} className="eyebrow">Attachments</h3>
          {attachments.length ? <ul className="task-attachment-list">
            {attachments.map((attachment) => <TaskAttachmentRow key={attachment.id} attachment={attachment} stacked={embedded} onChanged={attachmentsChanged} onError={setAttachmentError} />)}
          </ul> : null}
          <AttachTaskFileButton taskId={task.id} onChanged={attachmentsChanged} onError={setAttachmentError} />
          {attachmentError ? <p className="form-error" role="alert">{attachmentError}</p> : null}
        </section>
        {messages.map((message) => <p key={message} className="form-error" role="alert">{message}</p>)}
        <DoneByEmail task={task} onOpen={(threadId) => { close(); onOpenThread(threadId); }} />
        <p id={saveNoteId} className="task-detail-save-note">Changes save automatically</p>
      </div>
  );
  return embedded ? content : <Modal title="Task Details" className="task-editor-modal task-detail-modal" onClose={close} initialFocusRef={bodyRef}>{content}</Modal>;
}
