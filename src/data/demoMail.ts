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
import type { DemoDataset } from "./demoDataset";

type MailSources = {
  accounts(): Account[];
  tasks(): ThreadTask[];
  splitInboxes(): SplitInbox[];
  listOpenPromises: MailClient["listOpenPromises"];
};

type DemoMailClient = Pick<MailClient,
  | "listThreads" | "listAllMail" | "listTrash" | "listThreadsPage" | "listAllMailPage"
  | "listTrashPage" | "listStarredPage" | "listSentPage" | "listSentBetween"
  | "listAccountInboxCounts" | "listTodayMail" | "listCommitmentReplies" | "listOpenPromises"
  | "verifyOpenPromises" | "mailboxUnreadCounts" | "fetchRemoteImage" | "fetchAttachmentImage"
  | "fetchAttachmentThumbnail" | "filePreview" | "previewCalendarAttachment" | "getThread"
  | "getReaderMessageBody" | "openAttachment" | "saveAttachment" | "searchThreads"
  | "countSearchThreads" | "backfillSearchThreads" | "listSnoozeRecords" | "listSnoozedPage"
  | "snoozeThreads" | "returnSnoozedThreads" | "restoreSnoozes" | "mutateThread" | "mutateThreads"
  | "recordTriageEvent" | "listTriageSenderStats"
  | "listSplitInboxPage">;

/** In-memory mailbox, reader, search, snooze and triage for the browser demo. */
export function createDemoMail(
  seed: Pick<DemoDataset, "threads" | "messages" | "details" | "openPromises" | "attachmentImages">,
  sources: MailSources,
) {
  let threads = seed.threads;
  const { details, messages: seededMessages } = seed;
  const snoozes = new Map<string, ConversationSnooze>();

  function setThreads(next: Thread[]) {
    threads = next;
  }

  function visibleWhere(accountId: string | undefined, predicate: (thread: Thread) => boolean): Thread[] {
    const connected = new Set(sources.accounts().map((account) => account.email));
    return threads
      .filter((thread) => connected.has(thread.accountId))
      .filter(predicate)
      .filter((thread) => !accountId || accountId === "all" || thread.accountId === accountId)
      .sort((a, b) => b.lastReceivedAt.localeCompare(a.lastReceivedAt));
  }

  function visible(accountId?: string): Thread[] {
    return visibleWhere(accountId, (thread) => !thread.archived && !thread.trashed);
  }

  /** Gmail's "All Mail": everything except Trash. */
  function visibleAllMail(accountId?: string): Thread[] {
    return visibleWhere(accountId, (thread) => !thread.trashed);
  }

  function visibleTrash(accountId?: string): Thread[] {
    return visibleWhere(accountId, (thread) => thread.trashed);
  }

  /** Mirrors `list_sent_page`: conversations with a SENT message, newest activity first. */
  function visibleSent(accountId?: string): Thread[] {
    return visibleWhere(accountId, (thread) => !thread.trashed && thread.labels.includes("SENT"))
      .sort((a, b) => b.lastMessageAt.localeCompare(a.lastMessageAt));
  }

  /** Mirrors `split_inbox_matches` in `src-tauri/src/db.rs` for the browser-preview build. */
  function matchesSplitInbox(rule: SplitInbox, thread: Thread): boolean {
    switch (rule.matchKind) {
      case "domain":
        return thread.participants.some(
          (participant) => parseAddress(participant).email.split("@")[1]?.toLocaleLowerCase() === rule.matchValue,
        );
      case "label":
        return thread.labels.includes(rule.matchValue);
      case "pattern":
        return thread.participants.some((participant) =>
          parseAddress(participant).email.toLocaleLowerCase().includes(rule.matchValue),
        );
    }
  }

  /** Always scoped to the rule's own account — a split inbox belongs to one account. */
  function visibleSplitInbox(splitInboxId: string): Thread[] {
    const rule = sources.splitInboxes().find((candidate) => candidate.id === splitInboxId);
    if (!rule) throw new Error("Split inbox not found");
    return visible(rule.accountId).filter((thread) => matchesSplitInbox(rule, thread));
  }

  /**
   * The Inbox tab is `visible()` minus anything a split inbox rule claims —
   * a split inbox pulls its matches out of the Inbox rather than mirroring
   * them into a second view. A rule only ever excludes threads from its own
   * account. Mirrors `list_threads_page` in `src-tauri/src/db.rs`.
   */
  function visibleInbox(accountId?: string): Thread[] {
    if (sources.splitInboxes().length === 0) return visible(accountId);
    return visible(accountId).filter(
      (thread) => !sources.splitInboxes().some((rule) => rule.accountId === thread.accountId && matchesSplitInbox(rule, thread)),
    );
  }


  function update(mutation: ThreadMutation) {
    if (mutation.kind === "archive" || ((mutation.kind === "trash" || mutation.kind === "spam") && mutation.value) || (mutation.kind === "label" && ["INBOX", "TRASH", "SPAM"].includes(mutation.labelId))) {
      const item = snoozes.get(mutation.threadId);
      if (item) { item.state = "cancelled"; threads = threads.map((row) => row.id === item.id ? { ...row, snoozedUntil: null } : row); }
    }
    threads = threads.map((thread) => {
      if (thread.id !== mutation.threadId) return thread;
      switch (mutation.kind) {
        case "archive":
          return { ...thread, archived: mutation.value };
        case "trash":
          return { ...thread, trashed: mutation.value };
        case "spam": {
          const next = new Set(thread.labels);
          if (mutation.value) {
            next.add("SPAM");
            next.delete("INBOX");
          } else {
            next.delete("SPAM");
            next.add("INBOX");
          }
          return { ...thread, archived: mutation.value, labels: [...next] };
        }
        case "read":
          return { ...thread, unread: !mutation.value };
        case "star":
          return { ...thread, starred: mutation.value };
        case "label": {
          const next = new Set(thread.labels);
          if (mutation.value) next.add(mutation.labelId);
          else next.delete(mutation.labelId);
          return { ...thread, labels: [...next] };
        }
      }
    });
  }

  /**
   * The first message keeps the `${threadId}-message` id the single-message
   * threads have always used; later ones get a position suffix.
   */
  function messagesFor(thread: Thread): Message[] {
    const seeds = seededMessages[thread.id];
    if (!seeds) {
      return [{
        id: `${thread.id}-message`,
        threadId: thread.id,
        sender: `${thread.participants[0]} <hello@threestrands.local>`,
        recipients: ["You <you@example.com>"],
        sentAt: thread.lastMessageAt,
        bodyHtml: details[thread.id] ?? `<p>${thread.snippet}</p>`,
        bodyText: thread.snippet,
        unread: thread.unread,
        unsubscribe: null,
        attachments: [],
      }];
    }
    return seeds.map((message, index) => ({
      id: index === 0 ? `${thread.id}-message` : `${thread.id}-message-${index + 1}`,
      threadId: thread.id,
      sender: message.sender,
      recipients: [...message.recipients],
      cc: [...(message.cc ?? [])],
      sentAt: message.sentAt,
      bodyHtml: message.bodyHtml,
      bodyText: message.bodyText,
      unread: thread.unread && index === seeds.length - 1,
      unsubscribe: message.unsubscribe ?? null,
      attachments: structuredClone(message.attachments ?? []),
    }));
  }

  function findMessage(messageId: string): Message | undefined {
    for (const thread of threads) {
      const message = messagesFor(thread).find((candidate) => candidate.id === messageId);
      if (message) return message;
    }
    return undefined;
  }

  function threadPage(items: Thread[], offset: number, limit: number, filters?: MessageFilterKind[]): ThreadPage {
    const matches = filterThreadsByMessageFilters(items, new Set(filters));
    return { threads: structuredClone(matches.slice(offset, offset + limit)), hasMore: offset + limit < matches.length };
  }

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
      ? threads
          .filter((thread) => !accountId || accountId === "all" || thread.accountId === accountId)
          .filter((thread) => !thread.trashed && !thread.labels.includes("SPAM"))
          .sort((a, b) => b.lastReceivedAt.localeCompare(a.lastReceivedAt))
      : visible(accountId);
    const { phrases, words } = parseQueryParts(query);
    const hasAttachment = words.includes("has:attachment");
    const textWords = words.filter((word) => word !== "has:attachment");
    return pool.filter((thread) => {
      if (hasAttachment && !thread.hasAttachments) return false;
      const text = [thread.subject, thread.snippet, ...thread.participants].join(" ").toLocaleLowerCase();
      return phrases.every((phrase) => text.includes(phrase)) && textWords.every((word) => text.includes(word));
    });
  };
  const client: DemoMailClient = {
    async listThreads(accountId) {
      return structuredClone(visibleInbox(accountId));
    },
    async listAllMail(accountId) {
      return structuredClone(visibleAllMail(accountId));
    },
    async listTrash(accountId) {
      return structuredClone(visibleTrash(accountId));
    },
    async listThreadsPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = visibleInbox(accountId);
      return threadPage(items, offset, limit, filters);
    },
    async listAllMailPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = visibleAllMail(accountId);
      return threadPage(items, offset, limit, filters);
    },
    async listTrashPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = visibleTrash(accountId);
      return threadPage(items, offset, limit, filters);
    },
    async listStarredPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = visibleWhere(accountId, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM"));
      return threadPage(items, offset, limit, filters);
    },
    async listSentPage(accountId, offset, limit, filters): Promise<ThreadPage> {
      const items = visibleSent(accountId);
      return threadPage(items, offset, limit, filters);
    },
    /** Mirrors `list_sent_between` in `src-tauri/src/db/today.rs`. */
    async listSentBetween(accountId, start, end) {
      const own = new Set(sources.accounts().map((account) => account.email.toLocaleLowerCase()));
      const isOwn = (address: string) => own.has(parseAddress(address).email.toLocaleLowerCase());
      const from = Date.parse(start), to = Date.parse(end);
      return visibleWhere(accountId, (thread) => !thread.trashed).flatMap((thread): SentInRange[] => {
        const mine = messagesFor(thread).filter((message) => isOwn(message.sender) && Date.parse(message.sentAt) >= from && Date.parse(message.sentAt) < to)
          .sort((a, b) => Date.parse(b.sentAt) - Date.parse(a.sentAt));
        const latest = mine[0];
        return latest ? [{ thread: structuredClone(thread), lastSentAt: latest.sentAt, sentCount: mine.length, recipients: latest.recipients.filter((recipient) => !isOwn(recipient)) }] : [];
      }).sort((a, b) => Date.parse(b.lastSentAt) - Date.parse(a.lastSentAt));
    },
    async listAccountInboxCounts() {
      const counts: AccountInboxCounts = {};
      for (const thread of threads) {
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
      const wroteTo = new Set(threads.flatMap(messagesFor).filter((message) => isOwn(message.sender))
        .flatMap((message) => message.recipients.map((recipient) => parseAddress(recipient).email.toLocaleLowerCase())));
      const unread = visible(accountId).filter((thread) => thread.unread);
      const items = unread.slice(0, TODAY_MAIL_LIMIT).map((thread): TodayMail => {
        const inbound = [...messagesFor(thread)].reverse().find((message) => !isOwn(message.sender));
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
      const starred = visibleWhere(accountId ?? undefined, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM"));
      return starred.slice(0, 32).flatMap((thread) => {
        const message = messagesFor(thread).at(-1);
        if (!message || message.sentByAccount || normalize(message.sender) === thread.accountId.toLowerCase()
          || message.recipients.length !== 1 || normalize(message.recipients[0] ?? "") !== thread.accountId.toLowerCase()
          || message.unsubscribe || message.attachments.some((part) => part.mimeType === "text/calendar" || /\.ics$/i.test(part.filename))) return [];
        const text = collapseQuotedHistoryText(message.bodyText) ?? message.bodyText;
        const excerpt = text.match(/(?:^|[.!?\n])\s*((?:please (?:reply|respond|confirm|let me know|get back to me)|(?:can|could|would) you (?:confirm|tell me|let me know|reply))\b[^.!?\n]*[.!?]?)/i)?.[1];
        return excerpt ? [{ threadId: thread.id, accountId: thread.accountId, messageId: message.id, sender: message.sender,
          sentAt: message.sentAt, subject: thread.subject, excerpt: excerpt.slice(0, 160), suggestedTitle: null }] : [];
      });
    },
    async listOpenPromises(accountId) {
      return (seed.openPromises ?? []).flatMap(({ threadId, excerpt }): OpenPromise[] => {
        const [thread] = visibleWhere(accountId, (candidate) => candidate.id === threadId && !candidate.trashed);
        const message = thread ? messagesFor(thread).at(-1) : undefined;
        if (!thread || !message) return [];
        if (sources.tasks().some((task) => task.accountId === thread.accountId && (
          task.sourceMessageId === message.id || (task.threadId === thread.id && (task.status === "open" || task.status === "in_progress"))
        ))) return [];
        return [{ thread: { ...thread }, messageId: message.id, sentAt: message.sentAt, recipients: [...message.recipients], excerpt }];
      });
    },
    async verifyOpenPromises(accountId) {
      return sources.listOpenPromises(accountId);
    },
    async mailboxUnreadCounts(accountId) {
      const splits: Record<string, number> = {};
      const splitTotals: Record<string, number> = {};
      let inbox = 0;
      let inboxTotal = 0;
      for (const thread of visible(accountId)) {
        const matchingRules = sources.splitInboxes().filter(
          (rule) => rule.accountId === thread.accountId && matchesSplitInbox(rule, thread),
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
      const starred = visibleWhere(accountId, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM")).length;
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
      const image = seed.attachmentImages?.[attachmentId];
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
      const thread = threads.find((candidate) => candidate.id === id);
      if (!thread) throw new Error("Thread not found");
      const detail: ThreadDetail = {
        thread: structuredClone(thread),
        messages: messagesFor(thread),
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
        return filters?.length ? threadPage(inbox, offset, limit, filters).threads : inbox;
      }
      return threadPage(searchMatches(query, includeArchived, accountId), offset, limit, filters).threads;
    },
    async countSearchThreads({ query, includeArchived = false }, filters, accountId) {
      if (!query.trim()) return 0;
      return filterThreadsByMessageFilters(searchMatches(query, includeArchived, accountId), new Set(filters)).length;
    },
    async backfillSearchThreads(_query, _accountId) {
      return { status: { kind: "complete" }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 1 };
    },
    async listSnoozeRecords(accountId) { return [...snoozes.values()].filter((item) => !accountId || item.accountId === accountId).map((item) => structuredClone(item)); },
    async listSnoozedPage(accountId, offset, limit, filters) {
      const matches = threads.filter((thread) => thread.snoozedUntil && !thread.trashed && (!accountId || thread.accountId === accountId)).sort((a, b) => a.snoozedUntil!.localeCompare(b.snoozedUntil!));
      return threadPage(matches, offset, limit, filters);
    },
    async snoozeThreads(ids, until) {
      if (!Number.isFinite(Date.parse(until)) || Date.parse(until) <= Date.now()) throw new Error("Choose a future return time");
      const targets = ids.map((id) => threads.find((thread) => thread.id === id));
      if (targets.some((thread) => !thread || thread.trashed || thread.labels.includes("SPAM"))) throw new Error("Conversation cannot be snoozed");
      return targets.map((thread) => {
        const item: ConversationSnooze = { id: thread!.id, accountId: thread!.accountId, providerThreadId: thread!.providerThreadId, until, state: "active", messageIds: [] };
        update({ kind: "archive", threadId: item.id, value: true });
        snoozes.set(item.id, item); setThreads(threads.map((row) => row.id === item.id ? { ...row, snoozedUntil: until } : row));
        return structuredClone(item);
      });
    },
    async returnSnoozedThreads(ids) {
      for (const id of ids) { update({ kind: "archive", threadId: id, value: false }); const item = snoozes.get(id); if (item) item.state = "returned"; }
    },
    async restoreSnoozes(records, archivedIds) {
      for (const item of records) {
        update({ kind: "archive", threadId: item.id, value: item.state === "active" || archivedIds.includes(item.id) });
        snoozes.set(item.id, structuredClone(item));
        const thread = threads.find((thread) => thread.id === item.id);
        if (thread) thread.snoozedUntil = item.state === "active" ? item.until : null;
      }
    },
    async mutateThread(mutation) {
      update(mutation);
    },
    async mutateThreads(mutations) {
      mutations.forEach((mutation) => update(mutation));
    },
    async recordTriageEvent(_event: TriageEvent) {},
    async listTriageSenderStats(_accountId: string, _limit?: number): Promise<TriageSenderStats[]> {
      return [];
    },
    async listSplitInboxPage(splitInboxId, offset, limit, filters): Promise<ThreadPage> {
      const items = visibleSplitInbox(splitInboxId);
      return threadPage(items, offset, limit, filters);
    },
  };
  return { client, threads: () => threads, setThreads, messagesFor, findMessage };
}
