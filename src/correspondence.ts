import {
  BOUNDED_LOCAL_READ,
  invokeWithPolicy,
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

export const nativeCorrespondence: CorrespondenceClient = {
  senderIdentity: () => invokeWithPolicy<string>("sender_identity", undefined, BOUNDED_LOCAL_READ),
  schedulingInfo: () => invokeWithPolicy<{ deviceName: string; sharing: boolean }>("scheduling_info", undefined, BOUNDED_LOCAL_READ),
  scheduleChoices: (localTime, timeZone) => invokeWithPolicy<ScheduleTimeChoice[]>("schedule_choices", { localTime, timeZone }, BOUNDED_LOCAL_READ),
  scheduleDraft: (id, revision, selection) => invokeWithPolicy<OutboxItem>("schedule_draft", { id, revision, selection }, WAIT_FOR_NATIVE_COMPLETION),
  rescheduleSend: (id, revision, selection) => invokeWithPolicy<void>("reschedule_send", { id, revision, selection }, WAIT_FOR_NATIVE_COMPLETION),
  sendScheduledNow: (id, revision) => invokeWithPolicy<void>("send_scheduled_now", { id, revision }, WAIT_FOR_NATIVE_COMPLETION),
  listScheduledSummaries: () => invokeWithPolicy<ScheduledSendReport[]>("list_scheduled_summaries", undefined, BOUNDED_LOCAL_READ),
  createDraft: (mode, sourceId, account) => invokeWithPolicy<Draft>("create_draft", { mode, sourceId: sourceId ?? null, account: account ?? null }, WAIT_FOR_NATIVE_COMPLETION),
  draftHandoff: (handoff) => invokeWithPolicy<DraftHandoff>("draft_handoff", {
    handoff: {
      handoffId: handoff.handoffId,
      account: handoff.account,
      mode: handoff.mode,
      sourceId: handoff.sourceId,
      to: handoff.to,
      cc: handoff.cc,
      subject: handoff.subject,
      body: handoff.body,
    },
  }, WAIT_FOR_NATIVE_COMPLETION),
  draftHandoffStatus: (handoffId) => invokeWithPolicy<DraftHandoff | null>("draft_handoff_status", { handoffId }, BOUNDED_LOCAL_READ),
  createDraftFromSent: (sourceId, account) => invokeWithPolicy<Draft>("create_draft_from_sent", { sourceId, account }, WAIT_FOR_NATIVE_COMPLETION),
  setDraftAccount: (id, account) => invokeWithPolicy<Draft>("set_draft_account", { id, account }, WAIT_FOR_NATIVE_COMPLETION),
  listIdentities: (account) => invokeWithPolicy<SendingIdentity[]>("list_identities", { account }, BOUNDED_LOCAL_READ),
  setDraftFrom: (id, from) => invokeWithPolicy<Draft>("set_draft_from", { id, from }, WAIT_FOR_NATIVE_COMPLETION),
  saveDraft: (draft) => invokeWithPolicy<Draft>("save_draft", { draft }, WAIT_FOR_NATIVE_COMPLETION),
  listDrafts: () => invokeWithPolicy<Draft[]>("list_drafts", undefined, BOUNDED_LOCAL_READ),
  listDraftSummaries: () => invokeWithPolicy<DraftSummary[]>("list_draft_summaries", undefined, BOUNDED_LOCAL_READ),
  getDraft: (id) => invokeWithPolicy<Draft>("get_draft", { id }, BOUNDED_LOCAL_READ),
  discardDraft: (id) => invokeWithPolicy<void>("discard_draft", { id }, WAIT_FOR_NATIVE_COMPLETION),
  restoreDraft: (id) => invokeWithPolicy<Draft>("restore_draft", { id }, WAIT_FOR_NATIVE_COMPLETION),
  pushDraft: (id) => invokeWithPolicy<void>("push_draft", { id }, WAIT_FOR_NATIVE_COMPLETION),
  resolveDraftConflict: (id, keepServer) => invokeWithPolicy<Draft>("resolve_draft_conflict", { id, keepServer }, WAIT_FOR_NATIVE_COMPLETION),
  queueDraft: (id, revision, archiveOnSend) => invokeWithPolicy<OutboxItem>("queue_draft", { id, revision, archiveOnSend: archiveOnSend ?? false }, WAIT_FOR_NATIVE_COMPLETION),
  listOutbox: () => invokeWithPolicy<OutboxItem[]>("list_outbox", undefined, BOUNDED_LOCAL_READ),
  listOutboxSummaries: () => invokeWithPolicy<OutboxSummary[]>("list_outbox_summaries", undefined, BOUNDED_LOCAL_READ),
  getOutboxItem: (id) => invokeWithPolicy<OutboxItem>("get_outbox_item", { id }, BOUNDED_LOCAL_READ),
  cancelSend: (id) => invokeWithPolicy<Draft>("cancel_send", { id }, WAIT_FOR_NATIVE_COMPLETION),
  recoverSend: (id) => invokeWithPolicy<Draft>("recover_send", { id }, WAIT_FOR_NATIVE_COMPLETION),
  reconcileSend: (id) => invokeWithPolicy<void>("reconcile_send", { id }, WAIT_FOR_NATIVE_COMPLETION),
  attachFiles: (id) => invokeWithPolicy<Draft>("attach_files", { id }, WAIT_FOR_NATIVE_COMPLETION),
  attachInlineImage: (id, name, mime, data) => invokeWithPolicy<Draft>("attach_inline_image", { id, name, mime, data }, WAIT_FOR_NATIVE_COMPLETION),
  readInlineImage: (id, attachmentId) => invokeWithPolicy<string>("read_inline_image", { id, attachmentId }, BOUNDED_LOCAL_READ),
  removeAttachment: (id, attachmentId) => invokeWithPolicy<Draft>("remove_attachment", { id, attachmentId }, WAIT_FOR_NATIVE_COMPLETION),
  fetchAttachment: (id, attachmentId) => invokeWithPolicy<Draft>("fetch_attachment", { id, attachmentId }, WAIT_FOR_NATIVE_COMPLETION),
};
