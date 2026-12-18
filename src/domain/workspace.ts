import type { ScheduleEvent } from "./calendar";
import type { ContactFile } from "./contacts";
import type { ThreadTask } from "./tasks";

/** The note a file in Files is attached to. */
export type NoteFileSource = { id: string; title: string; dailyDate: string | null };

/**
 * One attachment occurrence, never identified by filename or size. A file
 * attached to a note has `note` set and empty mail fields; its `sentAt` is
 * when it was added, and `syncing` means another device's file hasn't
 * downloaded yet.
 */
export type WorkspaceFile = ContactFile & {
  accountId: string;
  sender: string;
  direction: "received" | "sent";
  starred: boolean;
  availability: "offline" | "download" | "syncing" | "unknown";
  note?: NoteFileSource;
  reason?: string;
};

export type FileQuery = {
  accountIds: string[];
  threadId?: string;
  threadIds?: string[];
  priorityMessageId?: string;
  prioritizeStarred?: boolean;
  search?: string;
  sender?: string;
  after?: string;
  before?: string;
  type?: string;
  direction?: "received" | "sent";
  starred?: boolean;
  /** Leave calendar invitations out; the page reports how many in `hiddenCalendar`. */
  excludeCalendar?: boolean;
  /** List notes' files too, unless a mail-only filter (conversation, sender, direction, calendar type) is set. */
  includeNotes?: boolean;
  offset?: number;
  limit?: number;
};

export type FilePage = { files: WorkspaceFile[]; total: number; hiddenCalendar?: number };

export type WorkspaceContextTarget = { kind: "task"; task: ThreadTask } | { kind: "meeting"; event: ScheduleEvent };

export type ContextQuery = { accountIds: string[]; threadId?: string; /** The email a meeting was added from; its conversation is always a candidate. */ sourceMessageId?: string; terms: string[]; attendees: string[]; after?: string; before?: string };

export type WorkspaceConversation = { threadId: string; accountId: string; subject: string; sentAt: string; participants: string[]; reason?: string; /** The conversation the query's `sourceMessageId` resolved to. */ source?: boolean };
