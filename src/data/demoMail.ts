import { collapseQuotedHistoryText } from "../quotedHistory";
import { countsAsInbox } from "../unreadCountDelta";
import { TODAY_MAIL_LIMIT } from "../todayMail";
import { isCalendarAttachment } from "../calendarInvitations";
import { parseAddress } from "../emailAddress";
import { filterThreadsByMessageFilters } from "../messageFilters";
import type { MessageFilterKind } from "../messageFilters";
import type {
  Account,
  AccountInboxCounts,
  ConversationSnooze,
  Message,
  OpenPromise,
  SentInRange,
  SplitInbox,
  Thread,
  ThreadDetail,
  ThreadMutation,
  ThreadPage,
  ThreadTask,
  TodayMail,
  TriageEvent,
  TriageSenderStats,
} from "../domain";
import type { MailClient } from "./clientTypes";

type MailSources = {
  accounts(): Account[];
  threads(): Thread[];
  setThreads(next: Thread[]): void;
  tasks(): ThreadTask[];
  splitInboxes(): SplitInbox[];
  openPromises: { threadId: string; excerpt: string }[] | undefined;
  attachmentImages: Record<string, string> | undefined;
  snoozes: Map<string, ConversationSnooze>;
  visibleWhere(accountId: string | undefined, predicate: (thread: Thread) => boolean): Thread[];
  visible(accountId?: string): Thread[];
  visibleAllMail(accountId?: string): Thread[];
  visibleTrash(accountId?: string): Thread[];
  visibleSent(accountId?: string): Thread[];
  visibleInbox(accountId?: string): Thread[];
  matchesSplitInbox(rule: SplitInbox, thread: Thread): boolean;
  messagesFor(thread: Thread): Message[];
  update(mutation: ThreadMutation): void;
  threadPage(items: Thread[], offset: number, limit: number, filters?: MessageFilterKind[]): ThreadPage;
};

/** In-memory mailbox, reader, search, snooze and triage for the browser demo. */
export function createDemoMail(sources: MailSources): Pick<MailClient,
  | "listThreads" | "listAllMail" | "listTrash" | "listThreadsPage" | "listAllMailPage"
  | "listTrashPage" | "listStarredPage" | "listSentPage" | "listSentBetween"
  | "listAccountInboxCounts" | "listTodayMail" | "listCommitmentReplies" | "listOpenPromises"
  | "verifyOpenPromises" | "mailboxUnreadCounts" | "fetchRemoteImage" | "fetchAttachmentImage"
  | "fetchAttachmentThumbnail" | "filePreview" | "previewCalendarAttachment" | "getThread"
  | "getReaderMessageBody" | "openAttachment" | "saveAttachment" | "searchThreads"
  | "countSearchThreads" | "backfillSearchThreads" | "listSnoozeRecords" | "listSnoozedPage"
  | "snoozeThreads" | "returnSnoozedThreads" | "restoreSnoozes" | "mutateThread" | "mutateThreads"
  | "recordTriageEvent" | "listTriageSenderStats"> {
  /**
   * Splits a query into quoted phrases and standalone words, mirroring the
   * FTS5 query builder in `src-tauri/src/db.rs` well enough for the demo/test
   * build: `query.split('"')` alternates unquoted segments (even indices) with
   * quoted ones (odd indices), and an unterminated trailing quote is treated
   * as still-quoted.
   */
  function parseQueryParts(query: string): { phrases: string[]; words: string[] } {
    const phrases: string[] = [];
    const words: string[] = [];
    query.split('"').forEach((segment, index) => {
      const normalized = segment.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
      if (index % 2 === 0) {
        words.push(...normalized);
      } else if (normalized.length > 0) {
        phrases.push(normalized.join(" "));
      }
    });
    return { phrases, words };
  }
  const searchMatches = (query: string, includeArchived: boolean, accountId?: string) => {
    const pool = includeArchived
      ? sources.threads()
          .filter((thread) => !accountId || accountId === "all" || thread.accountId === accountId)
          .filter((thread) => !thread.trashed && !thread.labels.includes("SPAM"))
          .sort((a, b) => b.lastReceivedAt.localeCompare(a.lastReceivedAt))
      : sources.visible(accountId);
    const { phrases, words } = parseQueryParts(query);
    const hasAttachment = words.includes("has:attachment");
    const textWords = words.filter((word) => word !== "has:attachment");
    return pool.filter((thread) => {
      if (hasAttachment && !thread.hasAttachments) return false;
      const text = [thread.subject, thread.snippet, ...thread.participants].join(" ").toLocaleLowerCase();
      return phrases.every((phrase) => text.includes(phrase)) && textWords.every((word) => text.includes(word));
    });
  };
  return {
    async listThreads(accountId) {
      return structuredClone(sources.visibleInbox(accountId));
    },
    async listAllMail(accountId) {
      return structuredClone(sources.visibleAllMail(accountId));
    },
    async listTrash(accountId) {
      return structuredClone(sources.visibleTrash(accountId));
    },
    async listThreadsPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = sources.visibleInbox(accountId);
      return sources.threadPage(items, offset, limit, filters);
    },
    async listAllMailPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = sources.visibleAllMail(accountId);
      return sources.threadPage(items, offset, limit, filters);
    },
    async listTrashPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = sources.visibleTrash(accountId);
      return sources.threadPage(items, offset, limit, filters);
    },
    async listStarredPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = sources.visibleWhere(accountId, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM"));
      return sources.threadPage(items, offset, limit, filters);
    },
    async listSentPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = sources.visibleSent(accountId);
      return sources.threadPage(items, offset, limit, filters);
    },
    /** Mirrors `list_sent_between` in `src-tauri/src/db/today.rs`. */
    async listSentBetween(accountId, start, end) {
      const own = new Set(sources.accounts().map((account) => account.email.toLocaleLowerCase()));
      const isOwn = (address: string) => own.has(parseAddress(address).email.toLocaleLowerCase());
      const from = Date.parse(start), to = Date.parse(end);
      return sources.visibleWhere(accountId, (thread) => !thread.trashed).flatMap((thread): SentInRange[] => {
        const mine = sources.messagesFor(thread).filter((message) => isOwn(message.sender) && Date.parse(message.sentAt) >= from && Date.parse(message.sentAt) < to)
          .sort((a, b) => Date.parse(b.sentAt) - Date.parse(a.sentAt));
        const latest = mine[0];
        return latest ? [{ thread: structuredClone(thread), lastSentAt: latest.sentAt, sentCount: mine.length, recipients: latest.recipients.filter((recipient) => !isOwn(recipient)) }] : [];
      }).sort((a, b) => Date.parse(b.lastSentAt) - Date.parse(a.lastSentAt));
    },
    async listAccountInboxCounts() {
      const counts: AccountInboxCounts = {};
      for (const thread of sources.threads()) {
        if (!countsAsInbox(thread)) continue;
        const count = counts[thread.accountId] ??= { total: 0, unread: 0 };
        count.total += 1;
        if (thread.unread) count.unread += 1;
      }
      return counts;
    },
    /** Mirrors `list_today_mail` in `src-tauri/src/db/today.rs`. */
    async listTodayMail(accountId) {
      const own = new Set(sources.accounts().map((account) => account.email.toLocaleLowerCase()));
      const isOwn = (address: string) => own.has(parseAddress(address).email.toLocaleLowerCase());
      const wroteTo = new Set(sources.threads().flatMap(sources.messagesFor).filter((message) => isOwn(message.sender))
        .flatMap((message) => message.recipients.map((recipient) => parseAddress(recipient).email.toLocaleLowerCase())));
      const unread = sources.visible(accountId).filter((thread) => thread.unread);
      const items = unread.slice(0, TODAY_MAIL_LIMIT).map((thread): TodayMail => {
        const inbound = [...sources.messagesFor(thread)].reverse().find((message) => !isOwn(message.sender));
        const repliedHere = thread.labels.includes("SENT");
        return {
          thread: structuredClone(thread),
          sender: inbound?.sender ?? null,
          listUnsubscribe: Boolean(inbound?.unsubscribe?.methods.length),
          addressedToMe: inbound ? inbound.recipients.some(isOwn) : false,
          toCount: inbound?.recipients.length ?? 0,
          hasInvitation: inbound ? inbound.attachments.some(isCalendarAttachment) : false,
          corresponded: repliedHere || (inbound ? wroteTo.has(parseAddress(inbound.sender).email.toLocaleLowerCase()) : false),
        };
      });
      return { threads: items, total: unread.length };
    },
    /** Promise detection runs natively over stored bodies, so the demo lists only the dataset's fixtures. */
    async listCommitmentReplies(accountId) {
      const normalize = (address: string) => parseAddress(address).email.toLowerCase();
      const starred = sources.visibleWhere(accountId ?? undefined, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM"));
      return starred.slice(0, 32).flatMap((thread) => {
        const message = sources.messagesFor(thread).at(-1);
        if (!message || message.sentByAccount || normalize(message.sender) === thread.accountId.toLowerCase()
          || message.recipients.length !== 1 || normalize(message.recipients[0]) !== thread.accountId.toLowerCase()
          || message.unsubscribe || message.attachments.some((part) => part.mimeType === "text/calendar" || /\.ics$/i.test(part.filename))) return [];
        const text = collapseQuotedHistoryText(message.bodyText) ?? message.bodyText;
        const excerpt = text.match(/(?:^|[.!?\n])\s*((?:please (?:reply|respond|confirm|let me know|get back to me)|(?:can|could|would) you (?:confirm|tell me|let me know|reply))\b[^.!?\n]*[.!?]?)/i)?.[1];
        return excerpt ? [{ threadId: thread.id, accountId: thread.accountId, messageId: message.id, sender: message.sender,
          sentAt: message.sentAt, subject: thread.subject, excerpt: excerpt.slice(0, 160), suggestedTitle: null }] : [];
      });
    },
    async listOpenPromises(accountId) {
      return (sources.openPromises ?? []).flatMap(({ threadId, excerpt }): OpenPromise[] => {
        const [thread] = sources.visibleWhere(accountId, (candidate) => candidate.id === threadId && !candidate.trashed);
        const message = thread ? sources.messagesFor(thread).at(-1) : undefined;
        if (!thread || !message) return [];
        if (sources.tasks().some((task) => task.accountId === thread.accountId && (
          task.sourceMessageId === message.id || (task.threadId === thread.id && (task.status === "open" || task.status === "in_progress"))
        ))) return [];
        return [{ thread: { ...thread }, messageId: message.id, sentAt: message.sentAt, recipients: [...message.recipients], excerpt }];
      });
    },
    async verifyOpenPromises(accountId) {
      return this.listOpenPromises(accountId);
    },
    async mailboxUnreadCounts(accountId) {
      const splits: Record<string, number> = {};
      const splitTotals: Record<string, number> = {};
      let inbox = 0;
      let inboxTotal = 0;
      for (const thread of sources.visible(accountId)) {
        const matchingRules = sources.splitInboxes().filter(
          (rule) => rule.accountId === thread.accountId && sources.matchesSplitInbox(rule, thread),
        );
        for (const rule of matchingRules) {
          splitTotals[rule.id] = (splitTotals[rule.id] ?? 0) + 1;
          if (thread.unread) splits[rule.id] = (splits[rule.id] ?? 0) + 1;
        }
        if (matchingRules.length === 0) {
          inboxTotal += 1;
          if (thread.unread) inbox += 1;
        }
      }
      const starred = sources.visibleWhere(accountId, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM")).length;
      return { inbox, splits, inboxTotal, splitTotals, starred };
    },
    // No native backend to proxy through in demo mode, so this fetches
    // directly from the browser — fine for local dev/preview, where there's
    // no real reader to protect from a sender's tracking/SSRF attempts.
    async fetchRemoteImage(url) {
      const response = await fetch(url);
      if (!response.ok) throw new Error(`Failed to fetch image: HTTP ${response.status}`);
      const blob = await response.blob();
      return await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result as string);
        reader.onerror = () => reject(reader.error ?? new Error("Failed to read image"));
        reader.readAsDataURL(blob);
      });
    },
    async fetchAttachmentImage(_messageId, attachmentId) {
      const image = sources.attachmentImages?.[attachmentId];
      if (image) return image;
      throw new Error("Embedded attachment images are unavailable in browser preview");
    },
    async fetchAttachmentThumbnail(messageId, attachmentId) {
      return { dataUri: await this.fetchAttachmentImage(messageId, attachmentId), needsResize: true };
    },
    async filePreview() {
      return null;
    },
    async previewCalendarAttachment(_messageId, _attachmentId) {
      throw new Error("Calendar previews are unavailable in browser preview");
    },
    async getThread(id) {
      const thread = sources.threads().find((candidate) => candidate.id === id);
      if (!thread) throw new Error("Thread not found");
      const detail: ThreadDetail = {
        thread: structuredClone(thread),
        messages: sources.messagesFor(thread),
      };
      return detail;
    },
    async getReaderMessageBody(threadId, messageId) {
      const { messages } = await this.getThread(threadId);
      const message = messages.find(({ id }) => id === messageId);
      if (!message) throw new Error("Message not found");
      return { bodyHtml: message.bodyHtml, bodyText: message.bodyText };
    },
    async openAttachment(_messageId, _attachmentId) {
      const url = URL.createObjectURL(new Blob(["ThreeStrands keyboard shortcuts\n\nj/k: move\ne: archive\ns: star\n"], { type: "text/plain" }));
      window.open(url, "_blank", "noopener,noreferrer");
      window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
    },
    async saveAttachment(_messageId, _attachmentId) {
      const url = URL.createObjectURL(new Blob(["ThreeStrands keyboard shortcuts\n\nj/k: move\ne: archive\ns: star\n"], { type: "text/plain" }));
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = "threestrands-shortcuts.txt";
      anchor.click();
      URL.revokeObjectURL(url);
    },
    async searchThreads({ query, limit = 50, offset = 0, includeArchived = false }, accountId, filters) {
      if (!query.trim()) {
        const inbox = await this.listThreads(accountId);
        return filters?.length ? sources.threadPage(inbox, offset, limit, filters).threads : inbox;
      }
      return sources.threadPage(searchMatches(query, includeArchived, accountId), offset, limit, filters).threads;
    },
    async countSearchThreads({ query, includeArchived = false }, filters, accountId) {
      if (!query.trim()) return 0;
      return filterThreadsByMessageFilters(searchMatches(query, includeArchived, accountId), new Set(filters)).length;
    },
    async backfillSearchThreads(_query, _accountId) {
      return { status: { kind: "complete" }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 1 };
    },
    async listSnoozeRecords(accountId) { return [...sources.snoozes.values()].filter((item) => !accountId || item.accountId === accountId).map((item) => structuredClone(item)); },
    async listSnoozedPage(accountId, offset, limit, filters) {
      const matches = sources.threads().filter((thread) => thread.snoozedUntil && !thread.trashed && (!accountId || thread.accountId === accountId)).sort((a, b) => a.snoozedUntil!.localeCompare(b.snoozedUntil!));
      return sources.threadPage(matches, offset, limit, filters);
    },
    async snoozeThreads(ids, until) {
      if (!Number.isFinite(Date.parse(until)) || Date.parse(until) <= Date.now()) throw new Error("Choose a future return time");
      const targets = ids.map((id) => sources.threads().find((thread) => thread.id === id));
      if (targets.some((thread) => !thread || thread.trashed || thread.labels.includes("SPAM"))) throw new Error("Conversation cannot be snoozed");
      return targets.map((thread) => {
        const item: ConversationSnooze = { id: thread!.id, accountId: thread!.accountId, providerThreadId: thread!.providerThreadId, until, state: "active", messageIds: [] };
        sources.update({ kind: "archive", threadId: item.id, value: true });
        sources.snoozes.set(item.id, item); sources.setThreads(sources.threads().map((row) => row.id === item.id ? { ...row, snoozedUntil: until } : row));
        return structuredClone(item);
      });
    },
    async returnSnoozedThreads(ids) {
      for (const id of ids) { sources.update({ kind: "archive", threadId: id, value: false }); const item = sources.snoozes.get(id); if (item) item.state = "returned"; }
    },
    async restoreSnoozes(records, archivedIds) {
      for (const item of records) {
        sources.update({ kind: "archive", threadId: item.id, value: item.state === "active" || archivedIds.includes(item.id) });
        sources.snoozes.set(item.id, structuredClone(item));
        const thread = sources.threads().find((thread) => thread.id === item.id);
        if (thread) thread.snoozedUntil = item.state === "active" ? item.until : null;
      }
    },
    async mutateThread(mutation) {
      sources.update(mutation);
    },
    async mutateThreads(mutations) {
      mutations.forEach((mutation) => sources.update(mutation));
    },
    async recordTriageEvent(_event: TriageEvent) {},
    async listTriageSenderStats(_accountId: string, _limit?: number): Promise<TriageSenderStats[]> {
      return [];
    },
  };
}
