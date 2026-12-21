import {
  BOUNDED_LOCAL_READ,
  invokeWithPolicy,
  type InvokePolicy,
  WAIT_FOR_NATIVE_COMPLETION,
} from "./invoke";
import type { DraftHandoff, DraftHandoffRequest, SendingIdentity } from "./domain";

export type ComposeMode = "new" | "reply" | "replyAll" | "forward";
export type Attachment = { id: string; name: string; size: number; mime: string; ready: boolean; messageId: string | null; providerId: string | null; inline?: boolean; contentId?: string | null };
/** Re-exported for convenience; the canonical definition lives in domain.ts. */
export type { SendingIdentity };
export type Draft = {
  id: string; revision: number; account: string; mode: ComposeMode;
  /** The chosen sending identity address, when a non-primary identity was selected (multi-identity IMAP accounts only). `null`/absent means "send as `account`". */
  from?: string | null;
  /** Whether to sign this draft with S/MIME when queued or scheduled. Absent/`null` means the sending identity's sign-by-default preference; an explicit boolean is this draft's override. Server-draft pushes stay unsigned either way. */
  sign?: boolean | null;
  sourceId: string | null; threadId: string | null; replyId: string | null; references: string[];
  to: string; cc: string; bcc: string; subject: string; body: string; bodyHtml?: string;
  /** Preserved sender content, rendered only through SafeMessage and appended by native MIME assembly. */
  signature?: import("./signatures").DraftSignature | null;
  forwardedContent?: { html: string; text: string } | null;
  /** The user's edited copy of `forwardedContent`, already compose-sanitized; sends in its place while the original stays restorable. */
  forwardedEdit?: { html: string; text: string } | null;
  followUpTaskId?: string | null;
  /** A task sending this draft completes (or, if it repeats, records a follow-up for); separate from `followUpTaskId` so a version without it never records a follow-up on a one-off task. */
  completesTaskId?: string | null;
  /** Meeting times this draft offers; each is held once the message is sent. */
  offeredTimes?: import("./domain").OfferedSlot[];
  /** Set on a saved draft whose account keeps drafts on the server: where its server copy stands. */
  serverDraft?: ServerDraftStatus | null;
  attachments: Attachment[]; updatedAt: number;
};
/** List metadata only. Message content is fetched when the user opens it. */
export type DraftSummary = Pick<Draft, "id" | "revision" | "account" | "from" | "mode" | "sourceId" | "threadId" | "replyId" | "to" | "cc" | "bcc" | "subject" | "updatedAt" | "followUpTaskId" | "completesTaskId" | "serverDraft"> & { preview: string; hasAttachments: boolean };
export const DRAFT_PREVIEW_CHARS = 200;
export function summarizeDraft(draft: Draft): DraftSummary {
  return {
    id: draft.id, revision: draft.revision, account: draft.account, from: draft.from,
    mode: draft.mode, sourceId: draft.sourceId, threadId: draft.threadId, replyId: draft.replyId,
    to: draft.to, cc: draft.cc, bcc: draft.bcc, subject: draft.subject, updatedAt: draft.updatedAt,
    followUpTaskId: draft.followUpTaskId, completesTaskId: draft.completesTaskId, serverDraft: draft.serverDraft,
    preview: draft.body.replace(/\s+/g, " ").trim().slice(0, DRAFT_PREVIEW_CHARS),
    hasAttachments: draft.attachments.some((attachment) => !attachment.inline),
  };
}
/** State and headers used by delivery controls, shared by summaries and full records. */
export type OutboxMetadata = Omit<OutboxItem, "draft"> & { draft: Pick<Draft, "id" | "revision" | "account" | "from" | "mode" | "sourceId" | "threadId" | "replyId" | "to" | "cc" | "bcc" | "subject" | "updatedAt"> };
export type OutboxSummary = Omit<OutboxItem, "draft"> & { draft: DraftSummary };
export function summarizeOutbox(item: OutboxItem): OutboxSummary {
  return { ...item, draft: summarizeDraft(item.draft) };
}
/** `pending` waits for the push delay, `retrying` follows a temporary failure, `failed` needs the user, `conflict` means the draft also changed elsewhere and the user picks a version, `local` means the account keeps drafts on this device only. */
export type ServerDraftStatus = { state: "pending" | "retrying" | "failed" | "conflict" | "local" | "saved"; error?: string };
/** Emitted as `draft-server-status` when a push finishes or fails; `revision` is the draft revision it describes. */
export type ServerDraftEvent = { id: string; revision: number; status: ServerDraftStatus };
/** The run-4b Sent-copy job state surfaced on an outbox item; `null` for Gmail, legacy rows, and servers that save their own copy. */
export type SentCopyStatus = { state: "pending" | "verify" | "done" | "abandoned"; error?: string | null };
export type OutboxItem = { id: string; draft: Draft; state: "scheduled" | "overdue" | "undo_pending" | "ready" | "sending" | "sent" | "failed" | "uncertain" | "unverifiable" | "canceled"; deadline: number; error: string | null; providerId?: string | null; schedule?: ScheduledSend | null; sentCopy?: SentCopyStatus | null };
export type ScheduleSelection = { localTime: string; timeZone: string; offsetSeconds?: number | null };
export type ScheduleTimeChoice = { scheduledAt: number; offsetSeconds: number };
export type ScheduledSendReport = {
  operationId: string; ownerInstallationId: string; ownerSyncDeviceId: string | null;
  ownerNameAtCreation: string; account: string; subject: string; scheduledAt: number; timeZone: string;
  state: OutboxItem["state"]; blockedReason: string | null; reportRevision: number; statusChangedAt: number;
  ownerName?: string | null; lastContactAt?: number | null;
};
export type ScheduledSend = { report: ScheduledSendReport; canManage: boolean; visibility: string; visibilityGroupId?: string | null };
export interface CorrespondenceClient {
  senderIdentity(): Promise<string>;
  schedulingInfo(): Promise<{ deviceName: string; sharing: boolean }>;
  scheduleChoices(localTime: string, timeZone: string): Promise<ScheduleTimeChoice[]>;
  scheduleDraft(id: string, revision: number, selection: ScheduleSelection): Promise<OutboxItem>;
  rescheduleSend(id: string, revision: number, selection: ScheduleSelection): Promise<void>;
  sendScheduledNow(id: string, revision: number): Promise<void>;
  listScheduledSummaries(): Promise<ScheduledSendReport[]>;
  /** `account` is required for reply/replyAll/forward (the source thread's owning account) and optional for "new" (defaults to the most-recently-used account). */
  createDraft(mode: ComposeMode, sourceId?: string, account?: string): Promise<Draft>;
  /** Opens the one draft of a follow-up handoff: creates it with the reviewed values the first time, and afterwards reports where it stands without making another. Never queues or sends. */
  draftHandoff(request: DraftHandoffRequest): Promise<DraftHandoff>;
  /** Where a handoff's draft stands, or null for a handoff this device never opened. */
  draftHandoffStatus(handoffId: string): Promise<DraftHandoff | null>;
  /** "Edit as New": an unaddressed new message copied from one `account` sent. Refuses anyone else's message. */
  createDraftFromSent(sourceId: string, account: string): Promise<Draft>;
  /** Changes a "new" message's sending account; reply/replyAll/forward stay locked to their source thread's account. */
  setDraftAccount(id: string, account: string): Promise<Draft>;
  /** The account's ordered sending identities (login first), with display names. Offline-safe. */
  listIdentities(account: string): Promise<SendingIdentity[]>;
  /** Sets the draft's chosen sending identity. `null` or the primary address stores "send as the account". Allowed for every compose mode. */
  setDraftFrom(id: string, from: string | null): Promise<Draft>;
  saveDraft(draft: Draft): Promise<Draft>;
  listDrafts(): Promise<Draft[]>;
  listDraftSummaries(): Promise<DraftSummary[]>;
  getDraft(id: string): Promise<Draft>;
  discardDraft(id: string): Promise<void>;
  /** Brings back a draft discarded within the last hour (Undo). */
  restoreDraft(id: string): Promise<Draft>;
  /** Pushes the draft to its account's server drafts without waiting for the push delay. */
  pushDraft(id: string): Promise<void>;
  /** Settles a draft changed here and elsewhere: `keepServer` adopts the other version, otherwise this one replaces it. */
  resolveDraftConflict(id: string, keepServer: boolean): Promise<Draft>;
  queueDraft(id: string, revision: number, archiveOnSend?: boolean): Promise<OutboxItem>;
  listOutbox(): Promise<OutboxItem[]>;
  listOutboxSummaries(): Promise<OutboxSummary[]>;
  getOutboxItem(id: string): Promise<OutboxItem>;
  cancelSend(id: string): Promise<Draft>;
  recoverSend(id: string): Promise<Draft>;
  reconcileSend(id: string): Promise<void>;
  attachFiles(id: string): Promise<Draft>;
  attachInlineImage(id: string, name: string, mime: string, data: string): Promise<Draft>;
  readInlineImage(id: string, attachmentId: string): Promise<string>;
  removeAttachment(id: string, attachmentId: string): Promise<Draft>;
  fetchAttachment(id: string, attachmentId: string): Promise<Draft>;
}

type CorrespondenceOperation =
  | "schedulingInfo" | "scheduleChoices" | "schedule" | "reschedule" | "sendScheduledNow" | "listScheduledSummaries"
  | "listDraftSummaries" | "getDraft" | "listOutboxSummaries" | "getOutboxItem"
  | "identity" | "create" | "handoff" | "handoffStatus" | "createFromSent" | "setAccount" | "identities" | "setFrom" | "save" | "listDrafts"
  | "discard" | "restoreDraft" | "pushDraft" | "resolveConflict" | "queue" | "listOutbox" | "cancel" | "recover"
  | "reconcile" | "attach" | "attachInline" | "readInline"
  | "removeAttachment" | "fetchAttachment";

const OPERATION_POLICY: Record<CorrespondenceOperation, InvokePolicy> = {
  schedulingInfo: BOUNDED_LOCAL_READ,
  scheduleChoices: BOUNDED_LOCAL_READ,
  schedule: WAIT_FOR_NATIVE_COMPLETION,
  reschedule: WAIT_FOR_NATIVE_COMPLETION,
  sendScheduledNow: WAIT_FOR_NATIVE_COMPLETION,
  listScheduledSummaries: BOUNDED_LOCAL_READ,
  identity: BOUNDED_LOCAL_READ,
  listDraftSummaries: BOUNDED_LOCAL_READ,
  getDraft: BOUNDED_LOCAL_READ,
  listOutboxSummaries: BOUNDED_LOCAL_READ,
  getOutboxItem: BOUNDED_LOCAL_READ,
  create: WAIT_FOR_NATIVE_COMPLETION,
  handoff: WAIT_FOR_NATIVE_COMPLETION,
  handoffStatus: BOUNDED_LOCAL_READ,
  createFromSent: WAIT_FOR_NATIVE_COMPLETION,
  setAccount: WAIT_FOR_NATIVE_COMPLETION,
  identities: BOUNDED_LOCAL_READ,
  setFrom: WAIT_FOR_NATIVE_COMPLETION,
  save: WAIT_FOR_NATIVE_COMPLETION,
  listDrafts: BOUNDED_LOCAL_READ,
  discard: WAIT_FOR_NATIVE_COMPLETION,
  restoreDraft: WAIT_FOR_NATIVE_COMPLETION,
  pushDraft: WAIT_FOR_NATIVE_COMPLETION,
  resolveConflict: WAIT_FOR_NATIVE_COMPLETION,
  queue: WAIT_FOR_NATIVE_COMPLETION,
  listOutbox: BOUNDED_LOCAL_READ,
  cancel: WAIT_FOR_NATIVE_COMPLETION,
  recover: WAIT_FOR_NATIVE_COMPLETION,
  reconcile: WAIT_FOR_NATIVE_COMPLETION,
  attach: WAIT_FOR_NATIVE_COMPLETION,
  attachInline: WAIT_FOR_NATIVE_COMPLETION,
  readInline: BOUNDED_LOCAL_READ,
  removeAttachment: WAIT_FOR_NATIVE_COMPLETION,
  fetchAttachment: WAIT_FOR_NATIVE_COMPLETION,
};

const request = <T>(op: CorrespondenceOperation, args: object = {}) =>
  invokeWithPolicy<T>(
    "correspondence_request",
    { request: { op, ...args } },
    OPERATION_POLICY[op],
  );
export const nativeCorrespondence: CorrespondenceClient = {
  senderIdentity: () => request("identity"),
  schedulingInfo: () => request("schedulingInfo"),
  scheduleChoices: (localTime,timeZone) => request("scheduleChoices",{localTime,timeZone}),
  scheduleDraft: (id,revision,selection) => request("schedule",{id,revision,selection}),
  rescheduleSend: (id,revision,selection) => request("reschedule",{id,revision,selection}),
  sendScheduledNow: (id,revision) => request("sendScheduledNow",{id,revision}),
  listScheduledSummaries: () => request("listScheduledSummaries"),
  createDraft: (mode, sourceId, account) => request("create", { mode, sourceId, account }),
  draftHandoff: (handoff) => request("handoff", handoff),
  draftHandoffStatus: (handoffId) => request("handoffStatus", { handoffId }),
  createDraftFromSent: (sourceId, account) => request("createFromSent", { sourceId, account }),
  setDraftAccount: (id, account) => request("setAccount", { id, account }),
  listIdentities: (account) => request("identities", { account }),
  setDraftFrom: (id, from) => request("setFrom", { id, from }),
  saveDraft: (draft) => request("save", { draft }),
  listDrafts: () => request("listDrafts"),
  listDraftSummaries: () => request("listDraftSummaries"),
  getDraft: (id) => request("getDraft", { id }),
  discardDraft: (id) => request("discard", { id }),
  restoreDraft: (id) => request("restoreDraft", { id }),
  pushDraft: (id) => request("pushDraft", { id }),
  resolveDraftConflict: (id, keepServer) => request("resolveConflict", { id, keepServer }),
  queueDraft: (id, revision, archiveOnSend) => request("queue", { id, revision, archiveOnSend: archiveOnSend ?? false }),
  listOutbox: () => request("listOutbox"),
  listOutboxSummaries: () => request("listOutboxSummaries"),
  getOutboxItem: (id) => request("getOutboxItem", { id }),
  cancelSend: (id) => request("cancel", { id }),
  recoverSend: (id) => request("recover", { id }),
  reconcileSend: (id) => request("reconcile", { id }),
  attachFiles: (id) => request("attach", { id }),
  attachInlineImage: (id, name, mime, data) => request("attachInline", { id, name, mime, data }),
  readInlineImage: (id, attachmentId) => request("readInline", { id, attachmentId }),
  removeAttachment: (id, attachmentId) => request("removeAttachment", { id, attachmentId }),
  fetchAttachment: (id, attachmentId) => request("fetchAttachment", { id, attachmentId }),
};
