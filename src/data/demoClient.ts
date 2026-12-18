import { filterThreadsByMessageFilters, type MessageFilterKind } from "../messageFilters";
import { createDemoInboxAgents } from "./demoInboxAgents";
import { demoSignatureClient } from "./demoSignatures";
import { createDemoRecordingClient } from "./demoRecordings";
import { createDemoNotes } from "./demoNotes";
import { createDemoMeetings } from "./demoMeetings";
import { createDemoPlans } from "./demoPlans";
import { createDemoAccounts } from "./demoAccounts";
import { createDemoCalendar } from "./demoCalendar";
import { createDemoSystemSettings } from "./demoSystemSettings";
import { createDemoMail } from "./demoMail";
import { createDemoAi } from "./demoAi";
import { createDemoContacts } from "./demoContacts";
import { createDemoTasks } from "./demoTasks";
import { createDemoLabels } from "./demoLabels";
import { createDemoSnippets } from "./demoSnippets";
import { demoCorrespondence } from "./demoCorrespondence";
import type { MailClient } from "./clientTypes";
import { DEMO_ACCOUNT_ID, defaultDemoDataset, type DemoDataset } from "./demoDataset";
import { buildShowcaseDataset, SHOWCASE_WORK_ACCOUNT } from "./showcaseDataset";
import { parseAddress } from "../emailAddress";
import type {
  Account,
  GoogleOAuthClientSummary,
  Message,
  SplitInbox,
  Thread,
  ThreadDetail,
  ThreadPage,
  ThreadMutation,
} from "../domain";

export { DEMO_ACCOUNT_ID };
export { createDemoSharingClient, demoSharingClient } from "./demoSharing";

/** Builds an in-memory browser-preview client that starts from its own copy of `dataset`. */
export function createDemoClient(dataset: DemoDataset): MailClient {
  const seed = structuredClone(dataset);
  let accounts = seed.accounts;
  let calendarAccounts = seed.calendarAccounts;
  let googleOAuthClients: GoogleOAuthClientSummary[] = [];
  let calendarOptions = seed.calendarOptions;
  let threads = seed.threads;
  let labels = seed.labels;
  let splitInboxes = seed.splitInboxes;
  let tasks = seed.tasks;
  let goals = seed.goals ?? [];
  const snoozes = new Map<string, import("../domain").ConversationSnooze>();
  const { details, messages: seededMessages } = seed;
  const scheduleEvents = seed.scheduleEvents;

  function visibleWhere(accountId: string | undefined, predicate: (thread: Thread) => boolean): Thread[] {
    const connected = new Set(accounts.map((account) => account.email));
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
    const rule = splitInboxes.find((candidate) => candidate.id === splitInboxId);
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
    if (splitInboxes.length === 0) return visible(accountId);
    return visible(accountId).filter(
      (thread) => !splitInboxes.some((rule) => rule.accountId === thread.accountId && matchesSplitInbox(rule, thread)),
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

  function threadForMessage(messageId: string): Promise<ThreadDetail> {
    const message = findMessage(messageId);
    if (!message) return Promise.reject(new Error("Message not found"));
    return client.getThread(message.threadId);
  }

  const connectedEvents = () => scheduleEvents.filter((event) => calendarAccounts.some((account) => account.email === event.accountId && account.status === "connected"));
  const demoNotes = createDemoNotes({ threads: () => threads, tasks: () => tasks, contacts: () => client.listContactProfiles("", 5000), events: connectedEvents }, seed.notes);
  function threadPage(items: Thread[], offset: number, limit: number, filters?: MessageFilterKind[]): ThreadPage {
    const matches = filterThreadsByMessageFilters(items, new Set(filters));
    return { threads: structuredClone(matches.slice(offset, offset + limit)), hasMore: offset + limit < matches.length };
  }
  const demoMail = createDemoMail({
    accounts: () => accounts,
    threads: () => threads,
    setThreads: (next) => { threads = next; },
    tasks: () => tasks,
    splitInboxes: () => splitInboxes,
    openPromises: seed.openPromises,
    attachmentImages: seed.attachmentImages,
    snoozes,
    visibleWhere,
    visible,
    visibleAllMail,
    visibleTrash,
    visibleSent,
    visibleInbox,
    matchesSplitInbox,
    messagesFor,
    update,
    threadPage,
  });
  const demoAi = createDemoAi({
    threads: () => threads,
    setThreads: (next) => { threads = next; },
    aiFixtures: seed.aiFixtures,
    getThread: (id) => client.getThread(id),
    threadForMessage,
    listDrafts: () => client.listDrafts(),
  });
  const demoContacts = createDemoContacts({
    threads: () => threads,
    messagesFor,
    findMessage,
    accounts: () => accounts,
    getThread: (id) => client.getThread(id),
    getContactProfile: (id) => client.getContactProfile(id),
    saveContactProfile: (request) => client.saveContactProfile(request),
    mutateThreads: (mutations) => client.mutateThreads(mutations),
    listTasks: () => client.listTasks(),
    listAccounts: () => client.listAccounts(),
  }, { contacts: seed.contacts, contactProfiles: seed.contactProfiles, contactGroups: seed.contactGroups });
  const demoTasks = createDemoTasks({
    threads: () => threads,
    messagesFor,
    findMessage,
    tasks: () => tasks,
    setTasks: (next) => { tasks = next; },
    goals: () => goals,
    setGoals: (next) => { goals = next; },
  });
  const demoLabels = createDemoLabels({
    labels: () => labels,
    setLabels: (next) => { labels = next; },
    splitInboxes: () => splitInboxes,
    setSplitInboxes: (next) => { splitInboxes = next; },
    threads: () => threads,
    setThreads: (next) => { threads = next; },
    visibleSplitInbox,
    threadPage,
  });
  const demoSnippets = createDemoSnippets(seed.snippets);
  const client: MailClient = {
    ...demoCorrespondence(threadForMessage, () => accounts[0]?.email ?? DEMO_ACCOUNT_ID, (account) => seed.sendingIdentities?.[account] ?? [{ address: account }]),
    ...demoMail,
    ...demoAi,
    ...demoContacts,
    ...createDemoAccounts({
      accounts: () => accounts,
      setAccounts: (next) => { accounts = next; },
      calendarAccounts: () => calendarAccounts,
      googleOAuthClients: () => googleOAuthClients,
      setGoogleOAuthClients: (next) => { googleOAuthClients = next; },
      listIdentities: (account) => client.listIdentities(account),
    }),
    ...createDemoCalendar({
      accounts: () => accounts,
      calendarAccounts: () => calendarAccounts,
      setCalendarAccounts: (next) => { calendarAccounts = next; },
      calendarOptions: () => calendarOptions,
      setCalendarOptions: (next) => { calendarOptions = next; },
      scheduleEvents: () => scheduleEvents,
      googleOAuthClients: () => googleOAuthClients,
      connectedEvents,
      findMessage,
      listContactProfiles: () => client.listContactProfiles("", 5000),
    }),
    ...createDemoSystemSettings(),
    ...createDemoInboxAgents(() => ({ accounts, threads, tasks, messagesFor })),
    ...demoTasks,
    ...demoLabels,
    ...demoSignatureClient,
    ...createDemoRecordingClient(
      import.meta.env.VITE_DEMO_DATASET === "showcase"
        ? [{ version: 1, kind: "event", id: "one-on-one-prev", account: SHOWCASE_WORK_ACCOUNT, calendar: SHOWCASE_WORK_ACCOUNT, series: "series-one-on-one" }]
        : [],
    ),
    ...demoNotes,
    ...createDemoPlans({ tasks: () => tasks, goals: () => goals, contacts: () => client.listContactProfiles("", 5000), notes: demoNotes, threads: () => threads, latestMessageId: (id) => { const thread = threads.find((candidate) => candidate.id === id); return thread ? messagesFor(thread).at(-1)?.id ?? null : null; }, events: connectedEvents, promises: (accountId) => client.listOpenPromises(accountId) }),
    ...createDemoMeetings({
      events: connectedEvents,
      threads: () => threads,
      tasks: () => tasks,
      mailAccounts: () => accounts.map((account) => account.email),
      ownAddresses: () => [...accounts.map((account) => account.email), ...calendarAccounts.map((account) => account.email)],
      threadForMessage: (id) => findMessage(id)?.threadId ?? null,
      addTask: (task) => { tasks = [...tasks, task]; },
      updateTask: (next) => { tasks = tasks.map((task) => task.id === next.id ? next : task); },
      notes: demoNotes,
    }),
    ...demoSnippets,
  };

  return client;
}

/**
 * `VITE_DEMO_DATASET=showcase` swaps in the marketing dataset. Vite inlines
 * the variable at build time, so a normal build drops the showcase module.
 */
export const demoClient = /* @__PURE__ */ createDemoClient(
  import.meta.env.VITE_DEMO_DATASET === "showcase" ? buildShowcaseDataset() : defaultDemoDataset(),
);
