import { listen } from "@tauri-apps/api/event";
import type { MessageAttachment, ThreadDetail } from "./domain";
import { logBackgroundFailure } from "./errors";
import { WORKSPACE_DATA_CHANGED_EVENT, type WorkspaceDataChangedPayload } from "./mcpSettings";

/** The most a task file can hold, as the native side allows. */
export const MAX_TASK_ATTACHMENT_BYTES = 20 * 1024 * 1024;
/** The most files copied from mail when one task is created. */
export const MAX_TASK_ADDITION_FILES = 20;
/** Raised on `window` whenever a task's files change, so every task surface reloads them. */
export const TASK_ATTACHMENTS_CHANGED = "threestrands:task-attachments-changed";

/**
 * Listens for local task attachment edits and (in the desktop app) replicated
 * task changes that can include peer attachment records or downloaded bytes.
 */
export function subscribeTaskAttachmentsChanged(onChange: () => void): () => void {
  window.addEventListener(TASK_ATTACHMENTS_CHANGED, onChange);
  let active = true;
  let stopSync: (() => void) | undefined;
  if ("__TAURI_INTERNALS__" in window) {
    void listen<WorkspaceDataChangedPayload>(WORKSPACE_DATA_CHANGED_EVENT, ({ payload }) => {
      if (active && payload?.kind === "tasks") onChange();
    })
      .then((unlisten) => { if (active) stopSync = unlisten; else unlisten(); })
      .catch(logBackgroundFailure("Task attachment sync listener"));
  }
  return () => {
    active = false;
    window.removeEventListener(TASK_ATTACHMENTS_CHANGED, onChange);
    stopSync?.();
  };
}

/** One mail file a new task may copy, tagged with whether it fits the size limit. */
export type TaskMailCandidate = {
  messageId: string;
  attachment: MessageAttachment;
  fits: boolean;
};

function candidates(messageId: string, attachments: MessageAttachment[]): TaskMailCandidate[] {
  return attachments
    .filter((attachment) => !attachment.inline)
    .map((attachment) => ({ messageId, attachment, fits: attachment.size <= MAX_TASK_ATTACHMENT_BYTES }));
}

/**
 * The mail files a task from this conversation may take: the source message's
 * files (`sourceMessageId`, else the latest message) as `primary`, and every
 * other message's files, newest first, as `earlier`. Inline `cid:` images are
 * part of a message body, not files to copy, so they never appear.
 */
export function threadTaskAttachments(thread: ThreadDetail, sourceMessageId?: string | null): { primary: TaskMailCandidate[]; earlier: TaskMailCandidate[] } {
  const messages = thread.messages;
  if (messages.length === 0) return { primary: [], earlier: [] };
  const primaryId = sourceMessageId && messages.some((message) => message.id === sourceMessageId)
    ? sourceMessageId
    : messages.at(-1)!.id;
  const primary = messages.find((message) => message.id === primaryId);
  return {
    primary: primary ? candidates(primary.id, primary.attachments) : [],
    earlier: [...messages].reverse()
      .filter((message) => message.id !== primaryId)
      .flatMap((message) => candidates(message.id, message.attachments)),
  };
}
