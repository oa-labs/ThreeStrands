import { filterThreadsByMessageFilters } from "../messageFilters";
import { collapseQuotedHistoryText } from "../quotedHistory";
import { createDemoInboxAgents } from "./demoInboxAgents";
import { previewScheduleChoices } from "../scheduleTimes";
import { earliestMeetingSuggestion } from "../scheduling";
import { isHolidayCalendar } from "../calendarAvailability";
import type { FindAvailabilityRequest, RecordingSettings } from "../domain";
import type { CreatedScheduleEvent, SentInRange } from "../domain";
import { demoSignatureClient } from "./demoSignatures";
import { createDemoRecordings } from "./demoRecordings";
import { createDemoNotes } from "./demoNotes";
import { createDemoMeetings } from "./demoMeetings";
import { createDemoPlans } from "./demoPlans";
import type { WorkspaceFile } from "../domain";
import { attachmentKind } from "../attachmentKind";
import { demoActiveHolds, demoCorrespondence, demoReleaseHolds } from "./demoCorrespondence";
import { isActiveTaskStatus } from "../taskViews";
import { planBoardRanks } from "../taskBoardRank";
import { goalPeriodMatches, parentCandidates } from "../goals";
import { countsAsInbox } from "../unreadCountDelta";
import { shareBlockReason } from "../attachmentRisk";
import type { SharedLink, SharedLinkSummary, SharingStatus } from "../attachmentSharingClient";
import type { MailClient } from "./client";
import { DEMO_ACCOUNT_ID, defaultDemoDataset, type DemoDataset } from "./demoDataset";
import { buildShowcaseDataset, SHOWCASE_WORK_ACCOUNT } from "./showcaseDataset";
import { parseAddress, splitAddressList } from "../emailAddress";
import { TODAY_MAIL_LIMIT } from "../todayMail";
import { isCalendarAttachment } from "../calendarInvitations";
import { MAX_KEEP_IN_TOUCH_DAYS } from "../keepInTouch";
import { MAX_CONTACT_GROUP_MEMBERS, MAX_CONTACT_GROUP_NAME, MAX_CONTACT_GROUPS } from "../contactGroups";
import contactGroupStyles from "../contactGroupStyles.json";
import type {
  AccountInboxCounts,
  ContactGroup,
  Account,
  GoogleOAuthClientSummary,
  ParsedGoogleOAuthFile,
  OrganizationSummary,
  OrgSubscriptionSummary,
  ManagedOrgChannelSummary,
  ActionAnalysis,
  AiActivity,
  AiUsageDay,
  AvailabilityResult,
  CalendarAccount,
  ContactActivity,
  ContactFile,
  ContactProfile,
  ContactTimelineItem,
  KeepInTouch,
  OpenPromise,
  SaveContactRequest,
  CreateTaskRequest,
  CreateGoalRequest,
  Goal,
  ImapMailboxMapping,
  ImapSendingOptions,
  ImapCertificateChanges,
  ImapConnectionSettings,
  SendingIdentity,
  Label,
  Message,
  ReplyAssistContext,
  ReplyAssistResult,
  DraftReviewResult,
  TimeSearch,
  ScheduleEvent,
  Snippet,
  SplitInbox,
  SummaryResult,
  ThreadBriefResult,
  ThreadChatReply,
  SyncStatus,
  Thread,
  ThreadDetail,
  ThreadTask,
  ProposedTimeCheck,
  ThreadPage,
  TodayMail,
  ThreadMutation,
  TriageEvent,
  TriageSenderStats,
  SenderHistory,
  MessageTrust,
  SenderFamiliarity,
  SenderRule,
  SenderDeliveryPattern,
  MuteResult,
  UnsubscribeResult,
  UpdateTaskRequest,
  UpdateGoalRequest,
} from "../domain";

export { DEMO_ACCOUNT_ID };

/** Builds an in-memory browser-preview client that starts from its own copy of `dataset`. */
/** Matches `RecordingSettings::default()` in Rust. */
const DEFAULT_RECORDING_SETTINGS: RecordingSettings = {
  recordMeetings: false,
  microphoneDeviceUid: null,
  transcriptionEngine: "auto",
  transcriptionModel: "fast",
  transcriptionLanguage: null,
  transcribeDuringMeetings: true,
  keepAudio: "days7",
  offerToRecord: true,
  showUpcomingMeetingsInTray: true,
  trayNextMeetingTitle: "titleAndTime",
  remindToTell: true,
  summarizeWithAi: false,
  includeMyNotes: false,
  attachTranscript: false,
  consentAcknowledged: false,
  customVocabulary: [],
  cloudTranscriptionEnabled: false,
  cloudTranscriptionDisclosureAcknowledged: false,
  cloudTranscriptionDefault: false,
  cloudTranscriptionProvider: null,
  cloudTranscriptionModel: "microsoft/mai-transcribe-2",
  cloudTranscriptionEndpoint: null,
  cloudTranscriptionCustomEndpointId: null,
  cloudTranscriptionDiarize: true,
};

export function createDemoClient(dataset: DemoDataset): MailClient {
  const seed = structuredClone(dataset);
  let accounts = seed.accounts;
  let calendarAccounts = seed.calendarAccounts;
  let googleOAuthClients: GoogleOAuthClientSummary[] = [];
  let stagedGoogleOAuthClient: ParsedGoogleOAuthFile | null = null;
  let organizations: OrganizationSummary[] = [];
  let stagedOrganizationId: string | null = null;
  let orgSubscriptions: OrgSubscriptionSummary[] = [];
  let managedOrgChannels: ManagedOrgChannelSummary[] = [];
  let calendarOptions = seed.calendarOptions;
  let threads = seed.threads;
  let senderRules: SenderRule[] = [];
  let deliveryPatterns: (SenderDeliveryPattern & { accountId: string; requester: string })[] = [];
  let labels = seed.labels;
  let splitInboxes = seed.splitInboxes;
  let tasks = seed.tasks;
  let goals = seed.goals ?? [];
  const fileStars = new Set<string>();
  try {
    const saved:unknown=JSON.parse(localStorage.getItem("threestrands.demo.fileStars") ?? "[]");
    if (Array.isArray(saved)) for (const item of saved) {
      if (typeof item!=="string") continue;
      try { const pair:unknown=JSON.parse(item); if (Array.isArray(pair) && pair.length===2 && pair.every((value)=>typeof value==="string")) fileStars.add(item); } catch { /* Ignore malformed preview annotations. */ }
    }
  } catch { /* Browser preview also works without storage. */ }
  const ensureGoalLink = (accountId: string, goalId: string | null | undefined) => {
    if (!goalId) return;
    const goal = goals.find((candidate) => candidate.id === goalId);
    if (!goal) throw new Error("Goal not found");
    if (goal.accountId !== accountId) throw new Error("A task can only support a goal in its own account");
  };
  const validateGoal = (goal: Goal) => {
    if (!goal.title.trim() || goal.title.trim().length > 240) throw new Error("Goal title must be between 1 and 240 characters");
    if (!goalPeriodMatches(goal.horizon, goal.period)) throw new Error("Choose a period that matches the goal's horizon, such as 2026, 2026-H2, or 2026-Q4");
    if (goal.parentGoalId && !parentCandidates(goals, goal).some((candidate) => candidate.id === goal.parentGoalId)) {
      throw new Error("A goal can only support a longer-term goal whose period includes it");
    }
  };
  const snoozes = new Map<string, import("../domain").ConversationSnooze>();
  let snippets = seed.snippets;
  let recordingSettings: RecordingSettings = { ...DEFAULT_RECORDING_SETTINGS };
  let contacts = seed.contacts;
  const suppressedContacts = new Set<string>();
  /** A saved profile for `id`, saving a `derived:<email>` contact first. */
  const ensureSavedContact = async (id: string): Promise<ContactProfile> => {
    const saved = savedContactProfiles.find((item) => item.id === id);
    if (saved) return saved;
    const derived = await client.getContactProfile(id);
    if (!derived) throw new Error("Contact not found");
    return client.saveContactProfile({ ...derived, id: derived.id });
  };
  let contactGroups: ContactGroup[] = seed.contactGroups ?? [];
  /** Mirrors the backend: members are listed by name and only while their contact is saved. */
  const presentGroup = (group: ContactGroup): ContactGroup => {
    const name = (id: string) => savedContactProfiles.find((profile) => profile.id === id)?.displayName ?? null;
    const memberIds = group.memberIds
      .filter((id) => savedContactProfiles.some((profile) => profile.id === id))
      .sort((a, b) => (name(a) === null ? 1 : 0) - (name(b) === null ? 1 : 0) || (name(a) ?? "").localeCompare(name(b) ?? "", undefined, { sensitivity: "base" }) || a.localeCompare(b));
    return structuredClone({ ...group, memberIds });
  };
  const validGroupName = (name: string, exceptId?: string) => {
    const trimmed = name.trim();
    if (!trimmed || [...trimmed].length > MAX_CONTACT_GROUP_NAME || /\p{Cc}/u.test(trimmed)) throw new Error(`Group names must be between 1 and ${MAX_CONTACT_GROUP_NAME} characters`);
    const existing = contactGroups.find((group) => group.id !== exceptId && group.name.toLocaleLowerCase() === trimmed.toLocaleLowerCase());
    if (existing) throw new Error(`A group named \u201c${existing.name}\u201d already exists`);
    return trimmed;
  };
  /** Mirrors the backend: only ids from `contactGroupStyles.json`, and an empty id is the default. */
  const validGroupStyle = (color: string | null | undefined, icon: string | null | undefined) => {
    const normalizedColor = color || null;
    const normalizedIcon = icon || null;
    if (normalizedColor !== null && !contactGroupStyles.colors.includes(normalizedColor)) throw new Error("That group color isn't available");
    if (normalizedIcon !== null && !contactGroupStyles.icons.some((option) => option.id === normalizedIcon)) throw new Error("That group icon isn't available");
    return { color: normalizedColor, icon: normalizedIcon };
  };
  const resolveGroupMembers = async (contactIds: string[], emails: string[]) => {
    const resolved: string[] = [];
    for (const id of contactIds) resolved.push((await ensureSavedContact(id)).id);
    for (const raw of emails) {
      const email = raw.trim().toLocaleLowerCase();
      if (!email.includes("@") || /\s/.test(email)) throw new Error(`\u201c${raw.trim()}\u201d isn't a valid email address`);
      const owner = savedContactProfiles.find((profile) => profile.addresses.includes(email));
      resolved.push(owner ? owner.id : (await client.saveContactProfile({ id: null, displayName: null, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: [email], birthday: null })).id);
    }
    return resolved;
  };
  let savedContactProfiles: ContactProfile[] = seed.contactProfiles.map((profile) => withKeepInTouchDue({ birthday: null, keepInTouch: { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null, ...profile }));
  const { details, messages: seededMessages } = seed;
  const scheduleEvents = seed.scheduleEvents;

  const status: SyncStatus = {
    state: "idle",
    lastSuccessfulSync: null,
    cursor: "demo",
    pendingMutations: 0,
    failedMutations: [],
    quarantinedMessages: [],
    error: null,
  };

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

  function matchesQuery(haystack: string, query: string): boolean {
    const normalizedHaystack = haystack.toLocaleLowerCase();
    const { phrases, words } = parseQueryParts(query);
    return (
      phrases.every((phrase) => normalizedHaystack.includes(phrase)) &&
      words.every((word) => normalizedHaystack.includes(word))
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

  /** All-day events carry bare `YYYY-MM-DD` dates (end exclusive), as Google Calendar returns them. */
  function eventRange(event: ScheduleEvent): [number, number] {
    if (!event.allDay) return [Date.parse(event.start), Date.parse(event.end)];
    const localMidnight = (value: string) => {
      const [year, month, day] = value.split("-").map(Number);
      return new Date(year, month - 1, day).getTime();
    };
    return [localMidnight(event.start), localMidnight(event.end)];
  }

  /** Timed events on connected calendars, as busy intervals; all-day events do not block time. */
  function demoBusyIntervals(driveTimeBufferMinutes = 0): [number, number][] {
    const connected = new Set(calendarAccounts.filter((account) => account.status === "connected").map((account) => account.email));
    return scheduleEvents
      .filter((event) => connected.has(event.accountId) && calendarOptions.some((option) =>
        option.accountId === event.accountId && (event.calendarId ? option.id === event.calendarId : option.primary)
        && (isHolidayCalendar(option.id) || (!event.allDay && (option.availabilitySelected ?? option.primary)))))
      .map((event) => {
        const [start, end] = eventRange(event);
        const buffer = !event.allDay && event.location?.trim() ? driveTimeBufferMinutes * 60_000 : 0;
        return [start - buffer, end + buffer];
      });
  }

  /** Thread id to the suggestions saved for its newest message, as the native client keeps them. */
  const savedAnalyses = new Map<string, { revision: string; analysis: ActionAnalysis }>();
  const saveAnalysis = (threadId: string, revision: string, analysis: ActionAnalysis) => {
    savedAnalyses.set(threadId, { revision, analysis: structuredClone(analysis) });
    return analysis;
  };
  const generateAnalysis = async (threadId: string): Promise<ActionAnalysis> => {
    const detail = await client.getThread(threadId);
    const latest = detail.messages.at(-1);
    if (!latest) return { proposals: [], hiddenCount: 0 };
    await new Promise((resolve) => setTimeout(resolve, 400));
    const fixture = seed.aiFixtures?.[threadId]?.analysis;
    if (fixture) return structuredClone(fixture);
    return { hiddenCount: 0, proposals: [{
      type: "task",
      kind: "action",
      title: `Review: ${detail.thread.subject}`,
      notes: detail.thread.snippet,
      dueKind: "none",
      dueValue: null,
      timeZone: null,
      repeatIntervalDays: null,
      confidence: 0.72,
      evidence: {
        sourceMessageId: latest.id,
        excerpt: latest.bodyText.slice(0, 240),
      },
    }] };
  };

  // Browser fixtures model local header evidence; native ranking lives in Rust.
  // `people` maps lowercase seed addresses to a person key, so one contact's
  // several addresses count as one seed person; unmapped seeds stand alone.
  function relatedContacts(accountId: string | undefined, rawSeeds: string[], people = new Map<string, string>()) {
    const seeds = [...new Set(rawSeeds.map((email) => email.toLowerCase()))];
    const result = new Map<string, { relatedTo: string[]; people: number; coverage: number; strength: number; displayName: string | null }>();
    if (seeds.length > 100) return result;
    const person = (seed: string) => people.get(seed) ?? seed;
    const addressesPerPerson = new Map<string, number>();
    for (const seed of seeds) addressesPerPerson.set(person(seed), (addressesPerPerson.get(person(seed)) ?? 0) + 1);
    // Eligible sent messages, with seed overlap computed once per message.
    const eligible: { key: string; age: number; recency: number; overlap: number; recipients: Map<string, string | null> }[] = [];
    for (const thread of threads) {
      if (accountId && thread.accountId !== accountId || thread.labels.includes("DRAFT") || !thread.labels.includes("SENT")) continue;
      for (const message of messagesFor(thread)) {
        if (parseAddress(message.sender).email.toLowerCase() !== thread.accountId.toLowerCase() || message.unsubscribe) continue;
        const recipients = new Map([...message.recipients, ...(message.cc ?? [])].map((raw) => {
          const address = parseAddress(raw);
          return [address.email.toLowerCase(), address.name === address.email ? null : address.name];
        }).filter(([email]) => email && email !== thread.accountId.toLowerCase()) as [string, string | null][]);
        const age = Math.max(0, (Date.now() - Date.parse(message.sentAt)) / 86_400_000);
        if (!Number.isFinite(age) || age > 365 || recipients.size < 2 || recipients.size > 20) continue;
        eligible.push({
          key: `${thread.accountId}/${thread.id}/${message.sentAt.slice(0, 10)}`,
          age,
          recency: 2 ** (-age / 90),
          overlap: new Set(seeds.filter((item) => recipients.has(item)).map(person)).size,
          recipients,
        });
      }
    }
    for (const seed of seeds) {
      const pairs = new Map<string, { count: number; weights: Map<string, number>; name: string | null }>();
      let denominator = 0;
      for (const { key, recency, recipients } of eligible) {
        if (!recipients.has(seed)) continue;
        denominator += recency;
        for (const [email, name] of recipients) {
          if (seeds.includes(email)) continue;
          const pair = pairs.get(email) ?? { count: 0, weights: new Map<string, number>(), name };
          pair.count++;
          pair.weights.set(key, Math.max(pair.weights.get(key) ?? 0, recency / (recipients.size - 1)));
          pairs.set(email, pair);
        }
      }
      for (const [email, pair] of pairs) {
        if (pair.count < 2) continue;
        const item = result.get(email) ?? { relatedTo: [], people: 0, coverage: 0, strength: 0, displayName: pair.name };
        item.relatedTo.push(seed);
        item.people = new Set(item.relatedTo.map(person)).size;
        // Each person gets an equal share, split across their addresses.
        item.strength += [...pair.weights.values()].reduce((sum, n) => sum + n, 0) / denominator / addressesPerPerson.size / addressesPerPerson.get(person(seed))!;
        result.set(email, item);
      }
    }
    // Coverage: the seed overlap (2+) that two recent joint messages reach.
    const joint = new Map<string, number[]>();
    for (const { age, overlap, recipients } of eligible) {
      if (overlap < 2 || age > 90) continue;
      for (const email of recipients.keys()) {
        if (!seeds.includes(email) && result.has(email)) joint.set(email, [...(joint.get(email) ?? []), overlap]);
      }
    }
    for (const [email, overlaps] of joint) {
      const coverage = overlaps.sort((a, b) => b - a)[1];
      if (coverage !== undefined) result.get(email)!.coverage = coverage;
    }
    return result;
  }
  function compareRelations(a: { people: number; coverage: number; strength: number } | undefined, b: { people: number; coverage: number; strength: number } | undefined) {
    return (b?.people ?? 0) - (a?.people ?? 0) || (b?.coverage ?? 0) - (a?.coverage ?? 0) || (b?.strength ?? 0) - (a?.strength ?? 0);
  }
  async function timelineForAddresses(addresses: string[], offset: number, limit: number, accountId?: string): Promise<ContactTimelineItem[]> {
    const target = new Set(addresses.map((address) => address.toLocaleLowerCase()));
    const items: ContactTimelineItem[] = [];
    for (const thread of threads) {
      if (accountId && thread.accountId !== accountId) continue;
      const detail = await client.getThread(thread.id);
      const matching = detail.messages.flatMap((message) => {
        const sender = parseAddress(message.sender).email.toLocaleLowerCase();
        const contactEmail = sender === thread.accountId.toLocaleLowerCase()
          ? message.recipients.flatMap(splitAddressList).map((raw) => parseAddress(raw).email.toLocaleLowerCase()).find((address) => target.has(address))
          : target.has(sender) ? sender : undefined;
        return contactEmail ? [{ contactEmail, sentAt: message.sentAt }] : [];
      }).sort((left, right) => right.sentAt.localeCompare(left.sentAt))[0];
      if (matching) items.push({ threadId: thread.id, accountId: thread.accountId, contactEmail: matching.contactEmail, subject: thread.subject, snippet: thread.snippet, sentAt: matching.sentAt, labels: thread.labels });
    }
    items.sort((a,b) => b.sentAt.localeCompare(a.sentAt));
    const seen = new Set<string>();
    const unique = items.filter(item => {
      if (seen.has(item.threadId)) return false;
      seen.add(item.threadId);
      return true;
    });
    return structuredClone(unique.slice(offset, offset + limit));
  }

  const connectedEvents = () => scheduleEvents.filter((event) => calendarAccounts.some((account) => account.email === event.accountId && account.status === "connected"));
  const demoNotes = createDemoNotes({ threads: () => threads, tasks: () => tasks, contacts: () => client.listContactProfiles("", 5000), events: connectedEvents }, seed.notes);
  const searchMatches = (query: string, includeArchived: boolean, accountId?: string) => {
    const pool = includeArchived
      ? threads
          .filter((thread) => !accountId || accountId === "all" || thread.accountId === accountId)
          .filter((thread) => !thread.trashed && !thread.labels.includes("SPAM"))
          .sort((a, b) => b.lastReceivedAt.localeCompare(a.lastReceivedAt))
      : visible(accountId);
    return pool.filter((thread) =>
      matchesQuery([thread.subject, thread.snippet, ...thread.participants].join(" "), query),
    );
  };
  const client: MailClient = {
    ...demoCorrespondence(threadForMessage, () => accounts[0]?.email ?? DEMO_ACCOUNT_ID, (account) => seed.sendingIdentities?.[account] ?? [{ address: account }]),
    async listThreads(accountId) {
      return structuredClone(visibleInbox(accountId));
    },
    async listAllMail(accountId) {
      return structuredClone(visibleAllMail(accountId));
    },
    async listTrash(accountId) {
      return structuredClone(visibleTrash(accountId));
    },
    async listThreadsPage(accountId, offset, limit): Promise<ThreadPage> {
      const items = visibleInbox(accountId);
      return { threads: structuredClone(items.slice(offset, offset + limit)), hasMore: offset + limit < items.length };
    },
    async listAllMailPage(accountId, offset, limit): Promise<ThreadPage> {
      const items = visibleAllMail(accountId);
      return { threads: structuredClone(items.slice(offset, offset + limit)), hasMore: offset + limit < items.length };
    },
    async listTrashPage(accountId, offset, limit): Promise<ThreadPage> {
      const items = visibleTrash(accountId);
      return { threads: structuredClone(items.slice(offset, offset + limit)), hasMore: offset + limit < items.length };
    },
    async listStarredPage(accountId, offset, limit): Promise<ThreadPage> {
      const items = visibleWhere(accountId, (thread) => thread.starred && !thread.trashed && !thread.labels.includes("SPAM"));
      return { threads: structuredClone(items.slice(offset, offset + limit)), hasMore: offset + limit < items.length };
    },
    async listSentPage(accountId, offset, limit): Promise<ThreadPage> {
      const items = visibleSent(accountId);
      return { threads: structuredClone(items.slice(offset, offset + limit)), hasMore: offset + limit < items.length };
    },
    /** Mirrors `list_sent_between` in `src-tauri/src/db/today.rs`. */
    async listSentBetween(accountId, start, end) {
      const own = new Set(accounts.map((account) => account.email.toLocaleLowerCase()));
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
      const own = new Set(accounts.map((account) => account.email.toLocaleLowerCase()));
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
          || message.recipients.length !== 1 || normalize(message.recipients[0]) !== thread.accountId.toLowerCase()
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
        if (tasks.some((task) => task.accountId === thread.accountId && (
          task.sourceMessageId === message.id || (task.threadId === thread.id && (task.status === "open" || task.status === "in_progress"))
        ))) return [];
        return [{ thread: { ...thread }, messageId: message.id, sentAt: message.sentAt, recipients: [...message.recipients], excerpt }];
      });
    },
    async verifyOpenPromises(accountId) {
      return client.listOpenPromises(accountId);
    },
    async mailboxUnreadCounts(accountId) {
      const splits: Record<string, number> = {};
      const splitTotals: Record<string, number> = {};
      let inbox = 0;
      let inboxTotal = 0;
      for (const thread of visible(accountId)) {
        const matchingRules = splitInboxes.filter(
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
    async summarizeThread(threadId): Promise<SummaryResult> {
      const thread = threads.find((candidate) => candidate.id === threadId);
      if (!thread) throw new Error("Thread not found");
      await new Promise((resolve) => setTimeout(resolve, 400));
      const summary = seed.aiFixtures?.[threadId]?.summary ?? [
        `- ${thread.subject}`,
        `- Latest message from ${thread.participants[0] ?? "a participant"}`,
        `- ${thread.snippet}`,
      ].join("\n");
      const generatedAt = new Date().toISOString();
      const revision = thread.lastMessageAt;
      threads = threads.map((candidate) =>
        candidate.id === threadId ? { ...candidate, summary, summaryGeneratedAt: generatedAt, summaryRevision: revision } : candidate,
      );
      return { summary, generatedAt, revision };
    },
    async analyzeThread(threadId): Promise<ActionAnalysis> {
      // Like the native client, reuse suggestions saved for the thread's newest message.
      const detail = await this.getThread(threadId);
      const saved = savedAnalyses.get(threadId);
      if (saved && saved.revision === detail.thread.lastMessageAt) return structuredClone(saved.analysis);
      return saveAnalysis(threadId, detail.thread.lastMessageAt, await generateAnalysis(threadId));
    },
    async removeThreadSuggestion(threadId, revision, proposal): Promise<boolean> {
      const saved = savedAnalyses.get(threadId);
      if (!saved || saved.revision !== revision) return false;
      const target = JSON.stringify(proposal);
      const index = saved.analysis.proposals.findIndex((candidate) => JSON.stringify(candidate) === target);
      if (index < 0) return false;
      saved.analysis.proposals.splice(index, 1);
      return true;
    },
    async threadChat(request): Promise<ThreadChatReply> {
      const detail = await this.getThread(request.threadId);
      await new Promise((resolve) => setTimeout(resolve, 400));
      const wantsReply = /\b(draft|write|reply)\b/i.test(request.question);
      const wantsTimes = /\b(free|available|availability|when can|find a time)\b/i.test(request.question);
      const now = new Date();
      const candidate = seed.aiFixtures?.[request.threadId]?.chat;
      const fixture = !request.searchCurrentAccountOnly || candidate?.searched.every((source) => source.accountId === detail.thread.accountId)
        ? candidate : undefined;
      return {
        availability: wantsTimes
          ? {
            rangeStart: now.toISOString(), rangeEnd: new Date(now.getTime() + 7 * 86_400_000).toISOString(), durationMinutes: 30,
            weekdays: [],
            dayStart: /\bafternoons?\b/i.test(request.question) ? "12:00" : null,
            dayEnd: /\bmornings?\b/i.test(request.question) ? "12:00" : null,
          }
          : null,
        answer: (request.searchMailbox ? fixture?.answer : undefined) ?? `In the demo, answers come from “${detail.thread.subject}”: ${detail.thread.snippet}`,
        analysis: request.includeProposals && fixture ? structuredClone(fixture.analysis) : { proposals: [], hiddenCount: 0 },
        replyDraft: fixture?.replyDraft ?? (wantsReply ? "Thanks for the update. I'll take a look and get back to you soon." : null),
        sources: request.searchMailbox && fixture ? structuredClone(fixture.sources) : [],
        searched: request.searchMailbox && fixture ? structuredClone(fixture.searched) : [],
        attachments: request.attachments.flatMap((reference) => {
          const attachment = detail.messages
            .find((message) => message.id === reference.messageId)
            ?.attachments.find((candidate) => candidate.id === reference.attachmentId);
          return attachment ? [{ ...reference, filename: attachment.filename, truncated: false }] : [];
        }),
      };
    },
    async aiUsageSummary(): Promise<AiUsageDay[]> {
      // The demo never calls a provider, so there is no usage to report.
      return [];
    },
    async aiDiagnostics() { return { entries: [], captureUntil: null }; },
    async setAiDiagnosticCapture() { throw new Error("Detailed capture is available in the desktop app."); },
    async clearAiDiagnostics() { return { entries: [], captureUntil: null }; },
    async openLogsFolder() { throw new Error("Application logs are available in the desktop app."); },
    async aiActivity(): Promise<AiActivity[]> {
      return [];
    },
    async briefThread(threadId, _userTimeZone, provider, model, endpoint): Promise<ThreadBriefResult> {
      // A brief always asks again and replaces the saved suggestions, as the native client does.
      const [summary, analysis, detail] = await Promise.all([
        this.summarizeThread(threadId, provider, model, endpoint),
        generateAnalysis(threadId),
        this.getThread(threadId),
      ]);
      return { summary, analysis: saveAnalysis(threadId, detail.thread.lastMessageAt, analysis) };
    },
    async replyAssistContext(draftId): Promise<ReplyAssistContext> {
      const replyDraft = (await this.listDrafts()).find((candidate) => candidate.id === draftId);
      if (!replyDraft || !["reply", "replyAll"].includes(replyDraft.mode) || !replyDraft.sourceId) {
        throw new Error("Reply Assist is only available for reply drafts");
      }
      const detail = await threadForMessage(replyDraft.sourceId);
      return {
        subject: detail.thread.subject,
        sourceMessageId: replyDraft.sourceId,
        messages: detail.messages.map((message) => ({
          id: message.id,
          sender: message.sender,
          sentAt: message.sentAt,
          bodyText: message.bodyText,
        })),
      };
    },
    async draftEmailNote() { throw new Error("Drafting email notes with AI needs the ThreeStrands app."); },
    async suggestNoteLayout() { return []; },
    async reviewDraft(request): Promise<DraftReviewResult> {
      await new Promise((resolve) => setTimeout(resolve, 400));
      return {
        assessment: "Demo review: make the next step easy for the recipient to answer.",
        suggestions: [{ title: "Clarify the next step", field: "body", excerpt: request.body,
          reason: "A direct question gives the recipient a clear way to respond.",
          replacement: `${request.body.trim()}\n\nWould you be open to a brief conversation?` }],
        revisedSubject: request.subject,
        revisedBody: `${request.body.trim()}\n\nWould you be open to a brief conversation?`,
      };
    },
    // A keyword stand-in for the provider: "next week" in the conversation or
    // draft searches next Monday to Sunday, and an adjustment narrows the
    // current search to mornings or afternoons.
    async findTimes(request): Promise<TimeSearch> {
      await new Promise((resolve) => setTimeout(resolve, 400));
      if (request.instruction && request.current) {
        const text = request.instruction.toLowerCase();
        if (text.includes("afternoon")) return { ...request.current, dayStart: "12:00", dayEnd: null, reason: "Afternoons, as you asked." };
        if (text.includes("morning")) return { ...request.current, dayStart: null, dayEnd: "12:00", reason: "Mornings, as you asked." };
        return request.current;
      }
      const conversation = request.sourceMessageId ? (await threadForMessage(request.sourceMessageId)).messages.map((message) => message.bodyText).join("\n") : "";
      const now = new Date();
      if (/next week/i.test(`${conversation}\n${request.draftText}`)) {
        const monday = new Date(now.getFullYear(), now.getMonth(), now.getDate() + ((8 - now.getDay()) % 7 || 7));
        const end = new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + 7);
        return { rangeStart: monday.toISOString(), rangeEnd: end.toISOString(), durationMinutes: null, weekdays: [], dayStart: null, dayEnd: null, reason: "The conversation asks to meet next week." };
      }
      return {
        rangeStart: now.toISOString(), rangeEnd: new Date(now.getTime() + 7 * 86_400_000).toISOString(),
        durationMinutes: null, weekdays: [], dayStart: null, dayEnd: null, reason: "No particular days were mentioned, so this is the coming week.",
      };
    },
    async generateReply(context, instruction): Promise<ReplyAssistResult> {
      await new Promise((resolve) => setTimeout(resolve, 400));
      const request = instruction.trim();
      const latest = context.messages.at(-1);
      return {
        body: request
          ? `Thanks for the update. ${request}`
          : `Thanks for the update${latest ? `, ${latest.sender.split("<")[0].trim()}` : ""}. I'll follow up shortly.`,
      };
    },
    async searchThreads({ query, limit = 50, offset = 0, includeArchived = false }, accountId) {
      if (!query.trim()) return this.listThreads(accountId);
      return structuredClone(searchMatches(query, includeArchived, accountId).slice(offset, offset + limit));
    },
    async countSearchThreads({ query, includeArchived = false }, filters, accountId) {
      if (!query.trim()) return 0;
      return filterThreadsByMessageFilters(searchMatches(query, includeArchived, accountId), new Set(filters)).length;
    },
    async backfillSearchThreads(_query, _accountId) {
      return { status: { kind: "complete" }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 1 };
    },
    async listSnoozeRecords(accountId) { return [...snoozes.values()].filter((item) => !accountId || item.accountId === accountId).map((item) => structuredClone(item)); },
    async listSnoozedPage(accountId, offset, limit) {
      const matches = threads.filter((thread) => thread.snoozedUntil && !thread.trashed && (!accountId || thread.accountId === accountId)).sort((a, b) => a.snoozedUntil!.localeCompare(b.snoozedUntil!));
      return { threads: matches.slice(offset, offset + limit), hasMore: matches.length > offset + limit };
    },
    async snoozeThreads(ids, until) {
      if (!Number.isFinite(Date.parse(until)) || Date.parse(until) <= Date.now()) throw new Error("Choose a future return time");
      const targets = ids.map((id) => threads.find((thread) => thread.id === id));
      if (targets.some((thread) => !thread || thread.trashed || thread.labels.includes("SPAM"))) throw new Error("Conversation cannot be snoozed");
      return targets.map((thread) => {
        const item: import("../domain").ConversationSnooze = { id: thread!.id, accountId: thread!.accountId, providerThreadId: thread!.providerThreadId, until, state: "active", messageIds: [] };
        update({ kind: "archive", threadId: item.id, value: true });
        snoozes.set(item.id, item); threads = threads.map((row) => row.id === item.id ? { ...row, snoozedUntil: until } : row);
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
      mutations.forEach(update);
    },
    async recordTriageEvent(_event: TriageEvent) {},
    async listTriageSenderStats(_accountId: string, _limit?: number): Promise<TriageSenderStats[]> {
      return [];
    },
    async systemContactsStatus() { return { supported: false, permission: "unsupported", connection: { sources: [], selectedSources: [], refreshedAt: null }, contactCount: 0 }; },
    async discoverSystemContacts() { return this.systemContactsStatus(); },
    async refreshSystemContacts() { return this.systemContactsStatus(); },
    async rankContactGroupCandidates(groupId, selectedIds, emails) {
      const group = contactGroups.find((item) => item.id === groupId);
      if (!group) return [];
      const profiles = await this.listContactProfiles("", 5000);
      const members = profiles.filter((p) => group.memberIds.includes(p.id) || selectedIds.includes(p.id));
      const people = new Map(members.flatMap((p) => p.addresses.map((address) => [address.toLowerCase(), p.id] as const)));
      const relations = relatedContacts(undefined, [...emails, ...members.flatMap((p) => p.addresses)], people);
      const ranked = profiles.filter((p) => !group.memberIds.includes(p.id) && !suppressedContacts.has(p.addresses[0])).flatMap((p) => {
        const best = p.addresses.filter((email) => !suppressedContacts.has(email)).map((email) => relations.get(email)).filter((item) => item != null).sort(compareRelations)[0];
        return best ? [{ id: p.id, favorite: p.favorite, ...best }] : [];
      });
      return ranked.sort((a, b) => Number(b.favorite) - Number(a.favorite) || compareRelations(a, b) || a.id.localeCompare(b.id))
        .map((item) => ({ id: item.id, relatedTo: item.relatedTo.slice(0, 3) }));
    },
    async listContactSuggestions(accountId, query, limit = 8, context) {
      const needle = query.trim().toLocaleLowerCase();
      const relations = relatedContacts(accountId, context?.seeds ?? []);
      const candidates = new Map(contacts.map(contact => [contact.email.toLowerCase(), { ...contact }]));
      for (const [email, relation] of relations) {
        if (!candidates.has(email)) candidates.set(email, { email, displayName: relation.displayName, pinned: false, sentCount: 0, receivedCount: 0, lastInteractedAt: "" });
      }
      const savedNames = new Map<string, string | null>();
      for (const profile of savedContactProfiles) {
        for (const email of profile.addresses) {
          savedNames.set(email.toLowerCase(), profile.displayName);
          const previous = candidates.get(email);
          candidates.set(email, { email, displayName: profile.displayName, pinned: profile.favorite,
            sentCount: previous?.sentCount ?? 0, receivedCount: previous?.receivedCount ?? 0,
            lastInteractedAt: previous?.lastInteractedAt ?? "" });
        }
      }
      const matches = [...candidates.values()].filter(
        (contact) => {
          if (suppressedContacts.has(contact.email.toLowerCase())) return false;
          if (context && (contact.email.toLowerCase() === accountId.toLowerCase() || context.excluded.some((email) => email.toLowerCase() === contact.email.toLowerCase()))) return false;
          const email = contact.email.toLocaleLowerCase();
          const domain = email.split("@").at(-1) ?? "";
          return (
            !needle ||
            email.startsWith(needle) ||
            domain.includes(needle) ||
            (contact.displayName?.toLocaleLowerCase().includes(needle) ?? false) ||
            (savedNames.get(email)?.toLocaleLowerCase().includes(needle) ?? false)
          );
        },
      );
      matches.sort(
        (a, b) =>
          Number(b.pinned) - Number(a.pinned) ||
          compareRelations(relations.get(a.email), relations.get(b.email)) ||
          // While typing, saved contacts lead people only in mail history.
          (needle ? Number(savedNames.has(b.email.toLowerCase())) - Number(savedNames.has(a.email.toLowerCase())) : 0) ||
          b.sentCount - a.sentCount ||
          b.receivedCount - a.receivedCount ||
          b.lastInteractedAt.localeCompare(a.lastInteractedAt),
      );
      return structuredClone(matches.slice(0, limit).map((item) => ({ ...item, relatedTo: relations.get(item.email)?.relatedTo.slice(0, 3) })));
    },
    async listInviteeSuggestions(calendarAccount, query, limit, invitees) {
      const accounts = await this.listAccounts();
      const mailAccount = accounts.find((account) => account.email.toLowerCase() === calendarAccount?.toLowerCase())?.email
        ?? accounts[0]?.email ?? DEMO_ACCOUNT_ID;
      return this.listContactSuggestions(mailAccount, query, limit, {
        seeds: invitees, excluded: calendarAccount ? [...invitees, calendarAccount] : invitees,
      });
    },
    async listContactProfiles(query = "", limit = 500, accountId) {
      const byEmail = new Map<string, ContactProfile>();
      for (const item of contacts.filter((contact) => contact.sentCount > 0 || contact.pinned)) {
        const email = item.email.toLocaleLowerCase();
        if (savedContactProfiles.some((profile) => profile.addresses.includes(email))) continue;
        byEmail.set(email, { id: `derived:${email}`, displayName: item.displayName, role: null, company: null, phone: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: item.pinned, addresses: [email], sentCount: item.sentCount, receivedCount: item.receivedCount, lastInteractedAt: item.lastInteractedAt, birthday: null, keepInTouch: { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null });
      }
      const values = [...savedContactProfiles, ...byEmail.values()].filter((profile) => {
        if (!accountId) return true;
        const matching = threads.filter((thread) => thread.participants.some((raw) => profile.addresses.includes(parseAddress(raw).email.toLocaleLowerCase())));
        return matching.length === 0 || matching.some((thread) => thread.accountId === accountId);
      });
      const needle = query.trim().toLocaleLowerCase();
      const phoneNeedle = /^[\d\s\-().+]+$/.test(needle) && /\d/.test(needle) ? needle.replace(/[\s\-().+]/g, "") : "";
      return structuredClone(values.filter((profile) => !needle || `${profile.displayName ?? ""} ${profile.addresses.join(" ")} ${profile.company ?? ""} ${profile.phone ?? ""} ${profile.role ?? ""} ${profile.location ?? ""} ${profile.bio ?? ""} ${profile.notes ?? ""}`.toLocaleLowerCase().includes(needle) || (!!phoneNeedle && !!profile.phone && profile.phone.replace(/[\s\-().+]/g, "").toLocaleLowerCase().includes(phoneNeedle)))
        .sort((a,b) => Number(b.favorite)-Number(a.favorite) || (b.lastInteractedAt ?? "").localeCompare(a.lastInteractedAt ?? "") || (a.displayName ?? a.addresses[0]).localeCompare(b.displayName ?? b.addresses[0])).slice(0,limit));
    },
    async resolveContactIds(emails) {
      const owners: Record<string, string> = {};
      for (const raw of emails) {
        const email = raw.trim().toLocaleLowerCase();
        const owner = savedContactProfiles.find((profile) => profile.addresses.includes(email));
        if (owner) owners[email] = owner.id;
      }
      return owners;
    },
    async getContactProfile(id) {
      const saved = savedContactProfiles.find((profile) => profile.id === id);
      if (saved) return structuredClone(saved);
      const email = id.startsWith("derived:") ? id.slice(8) : id;
      const suggestion = contacts.find((contact) => contact.email === email);
      return suggestion ? { id: `derived:${email}`, displayName: suggestion.displayName, role: null, company: null, phone: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: suggestion.pinned, addresses: [email], sentCount: suggestion.sentCount, receivedCount: suggestion.receivedCount, lastInteractedAt: suggestion.lastInteractedAt, birthday: null, keepInTouch: { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null } : null;
    },
    async saveContactProfile(request: SaveContactRequest) {
      const addresses = request.addresses.map((address) => address.trim().toLocaleLowerCase());
      const id = request.id && !request.id.startsWith("derived:") ? request.id : `contact:${addresses[0]}`;
      if (addresses.some((address) => savedContactProfiles.some((profile) => profile.id !== id && profile.addresses.includes(address)))) throw new Error("That address already belongs to another saved contact.");
      const previous = savedContactProfiles.find((profile) => profile.id === id);
      const derived = !previous && request.id?.startsWith("derived:") ? contacts.find((contact) => contact.email === addresses[0]) : undefined;
      const phone = request.phone?.trim() || null;
      if (phone) {
        if (phone.length > 64) throw new Error("Phone number is too long");
        if (/[\x00-\x1f\x7f]/.test(phone) || (phone.match(/\d/g)?.length ?? 0) < 3) throw new Error("Enter a valid phone number");
      }
      if (request.birthday && !validDemoBirthday(request.birthday)) throw new Error("Enter a birthday as MM-DD or YYYY-MM-DD");
      // Like the backend, the form never carries keep-in-touch settings: a
      // re-save keeps them, whatever the request object holds.
      const candidate = withKeepInTouchDue({
        id, displayName: request.displayName, role: request.role, company: request.company, phone, location: request.location, bio: request.bio, notes: request.notes,
        links: request.links, photoData: request.photoData, favorite: request.favorite, addresses, birthday: request.birthday?.trim() || null,
        sentCount: previous?.sentCount ?? derived?.sentCount ?? 0, receivedCount: previous?.receivedCount ?? derived?.receivedCount ?? 0, lastInteractedAt: previous?.lastInteractedAt ?? derived?.lastInteractedAt ?? null,
        keepInTouch: previous?.keepInTouch ?? { ...NO_KEEP_IN_TOUCH }, keepInTouchDueAt: null,
      });
      savedContactProfiles = [...savedContactProfiles.filter((profile) => profile.id !== id), candidate];
      return structuredClone(candidate);
    },
    async getContactTimeZone(email) {
      const address = email.trim().toLocaleLowerCase();
      return savedContactProfiles.find((profile) => profile.addresses.includes(address))?.timeZone ?? null;
    },
    async setContactTimeZone(email, displayName, timeZone) {
      const address = email.trim().toLocaleLowerCase();
      const owner = savedContactProfiles.find((profile) => profile.addresses.includes(address));
      if (owner) {
        savedContactProfiles = savedContactProfiles.map((profile) => profile === owner ? { ...profile, timeZone } : profile);
        return;
      }
      if (!timeZone) return;
      const saved = await client.saveContactProfile({ id: null, displayName, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: [address], birthday: null });
      savedContactProfiles = savedContactProfiles.map((profile) => profile.id === saved.id ? { ...profile, timeZone } : profile);
    },
    async previewContactImport() { throw new Error("Contact file import is available in the desktop app."); },
    async exportContacts() { throw new Error("Contact file export is available in the desktop app."); },
    async importContacts(requests) {
      if (requests.length > 5000) throw new Error("Too many contacts in one import");
      const before = structuredClone(savedContactProfiles);
      let imported = 0, skipped = 0;
      try {
        for (const request of requests) {
          if (request.addresses.some(email => savedContactProfiles.some(profile => profile.addresses.includes(email.trim().toLowerCase())))) { skipped++; continue; }
          await client.saveContactProfile({ ...request, id: null }); imported++;
        }
      } catch (error) { savedContactProfiles = before; throw error; }
      return { imported, skipped };
    },
    async mergeContacts(targetId, sourceIds) {
      const sources = [...new Set(sourceIds)].sort();
      const target = structuredClone(savedContactProfiles.find(profile => profile.id === targetId));
      if (!target || !sources.length || sources.length > 50 || sources.includes(targetId)) throw new Error("Choose a retained contact and 1 to 50 other saved contacts");
      const join = (first: string | null, second: string | null) => !first ? second : !second || first === second ? first : `${first}\n\n${second}`;
      for (const id of sources) {
        const source = savedContactProfiles.find(profile => profile.id === id);
        if (!source) throw new Error("Saved contact not found");
        const conflicts: string[] = [];
        for (const [key, label] of [["displayName", "Name"], ["role", "Role"], ["company", "Company"], ["phone", "Phone"], ["location", "Location"], ["birthday", "Birthday"]] as const) {
          if (!target[key]) target[key] = source[key] ?? null;
          else if (source[key] && source[key] !== target[key]) conflicts.push(`${label}: ${source[key]}`);
        }
        target.notes = join(join(target.notes, source.notes), conflicts.length ? `Merged profile details:\n${conflicts.join("\n")}` : null);
        target.bio = join(target.bio, source.bio);
        target.addresses = [...new Set([...target.addresses, ...source.addresses])];
        target.links = [...new Set([...target.links, ...source.links])];
        target.favorite ||= source.favorite; target.photoData ??= source.photoData;
        const lastTouchAt = [target.keepInTouch.lastTouchAt, source.keepInTouch.lastTouchAt].filter((value): value is string => !!value).sort((a, b) => Date.parse(b) - Date.parse(a))[0] ?? null;
        if (!target.keepInTouch.intervalDays) target.keepInTouch = structuredClone(source.keepInTouch);
        target.keepInTouch.lastTouchAt = lastTouchAt;
      }
      if ((target.notes?.length ?? 0) > 8000 || (target.bio?.length ?? 0) > 4000 || target.links.length > 20) throw new Error("Combined profile exceeds contact limits. Shorten its notes, bio, or links before merging.");
      savedContactProfiles = [...savedContactProfiles.filter(profile => profile.id !== targetId && !sources.includes(profile.id)), withKeepInTouchDue(target)];
      contactGroups = contactGroups.map(group => ({ ...group, memberIds: [...new Set(group.memberIds.map(id => sources.includes(id) ? targetId : id))] }));
      return structuredClone(withKeepInTouchDue(target));
    },
    async listContactSuppressions() { return [...suppressedContacts].sort(); },
    async setContactSuppressed(raw, suppressed) {
      const email = raw.trim().toLowerCase();
      if (email.length > 320 || !/^[^\s@<>]+@[^\s@<>]+$/.test(email)) throw new Error("Enter one valid email address");
      if (suppressed) suppressedContacts.add(email); else suppressedContacts.delete(email);
    },
    async deleteContactProfile(id) {
      savedContactProfiles = savedContactProfiles.filter((profile) => profile.id !== id);
      contactGroups = contactGroups.map((group) => ({ ...group, memberIds: group.memberIds.filter((member) => member !== id) }));
    },
    async listContactGroups() {
      return [...contactGroups].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }) || a.id.localeCompare(b.id)).map(presentGroup);
    },
    async createContactGroup(name, contactIds = [], emails = [], style = {}) {
      if (contactGroups.length >= MAX_CONTACT_GROUPS) throw new Error(`You can have at most ${MAX_CONTACT_GROUPS} groups`);
      const trimmed = validGroupName(name);
      const { color, icon } = validGroupStyle(style.color, style.icon);
      const now = new Date().toISOString();
      const group: ContactGroup = { id: `group-${crypto.randomUUID()}`, name: trimmed, memberIds: [], color, icon, createdAt: now, updatedAt: now };
      contactGroups = [...contactGroups, group];
      if (!contactIds.length && !emails.length) return presentGroup(group);
      try {
        return await client.addContactGroupMembers(group.id, contactIds, emails);
      } catch (error) {
        contactGroups = contactGroups.filter((candidate) => candidate.id !== group.id);
        throw error;
      }
    },
    async listContactGroupRecipients() {
      return (await client.listContactGroups()).map((group) => ({
        id: group.id,
        name: group.name,
        color: group.color ?? null,
        icon: group.icon ?? null,
        members: group.memberIds.flatMap((contactId) => {
          const profile = savedContactProfiles.find((item) => item.id === contactId);
          return profile?.addresses[0] ? [{ contactId, displayName: profile.displayName, email: profile.addresses[0], addresses: [...profile.addresses] }] : [];
        }),
      }));
    },
    async renameContactGroup(id, name) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      const next = { ...group, name: validGroupName(name, id), updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async updateContactGroup(id, changes) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      const next = { ...group, name: validGroupName(changes.name, id), ...validGroupStyle(changes.color, changes.icon), updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async addContactGroupMembers(id, contactIds, emails = []) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      if (contactIds.length + emails.length > MAX_CONTACT_GROUP_MEMBERS) throw new Error(`A group can have at most ${MAX_CONTACT_GROUP_MEMBERS} members`);
      const resolved = await resolveGroupMembers(contactIds, emails);
      const memberIds = [...new Set([...group.memberIds, ...resolved])];
      if (memberIds.length > MAX_CONTACT_GROUP_MEMBERS) throw new Error(`A group can have at most ${MAX_CONTACT_GROUP_MEMBERS} members`);
      const next = { ...group, memberIds, updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async removeContactGroupMembers(id, contactIds) {
      const group = contactGroups.find((candidate) => candidate.id === id);
      if (!group) throw new Error("Group not found");
      const next = { ...group, memberIds: group.memberIds.filter((member) => !contactIds.includes(member)), updatedAt: new Date().toISOString() };
      contactGroups = contactGroups.map((candidate) => candidate.id === id ? next : candidate);
      return presentGroup(next);
    },
    async deleteContactGroup(id) { contactGroups = contactGroups.filter((group) => group.id !== id); },
    async listKeepInTouch() {
      const due = (profile: ContactProfile) => profile.keepInTouchDueAt ? Date.parse(profile.keepInTouchDueAt) : Number.POSITIVE_INFINITY;
      return structuredClone(savedContactProfiles.map(withKeepInTouchDue)
        .filter((profile) => profile.keepInTouch.intervalDays !== null || profile.birthday)
        .sort((a, b) => due(a) - due(b) || (a.displayName ?? "").localeCompare(b.displayName ?? "")));
    },
    async setKeepInTouch(ids, intervalDays) {
      if (!ids.length) throw new Error("Choose at least one contact");
      if (intervalDays !== null && (!Number.isInteger(intervalDays) || intervalDays < 1 || intervalDays > MAX_KEEP_IN_TOUCH_DAYS)) throw new Error(`Keep in touch every 1 to ${MAX_KEEP_IN_TOUCH_DAYS} days`);
      const now = new Date().toISOString();
      const updated: ContactProfile[] = [];
      for (const id of ids) {
        const current = await ensureSavedContact(id);
        const keepInTouch = intervalDays === null
          ? { ...current.keepInTouch, intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null }
          : { ...current.keepInTouch, intervalDays, startedAt: current.keepInTouch.intervalDays === null ? now : current.keepInTouch.startedAt ?? now };
        const next = withKeepInTouchDue({ ...current, keepInTouch });
        savedContactProfiles = savedContactProfiles.map((item) => item.id === next.id ? next : item);
        if (!updated.some((item) => item.id === next.id)) updated.push(next);
      }
      return structuredClone(updated);
    },
    async snoozeKeepInTouch(id, until) {
      const profile = savedContactProfiles.find((item) => item.id === id);
      if (!profile || profile.keepInTouch.intervalDays === null) throw new Error("Turn on keep in touch for this contact before snoozing");
      if (until !== null && !(Date.parse(until) > Date.now())) throw new Error("Choose a snooze date within the next two years");
      const next = withKeepInTouchDue({ ...profile, keepInTouch: { ...profile.keepInTouch, snoozedUntil: until, snoozedAt: until ? new Date().toISOString() : null } });
      savedContactProfiles = savedContactProfiles.map((item) => item.id === id ? next : item);
      return structuredClone(next);
    },
    async markContacted(id) {
      const saved = await ensureSavedContact(id);
      const next = withKeepInTouchDue({ ...saved, keepInTouch: { ...saved.keepInTouch, lastTouchAt: new Date().toISOString(), snoozedUntil: null, snoozedAt: null } });
      savedContactProfiles = savedContactProfiles.map((item) => item.id === next.id ? next : item);
      return structuredClone(next);
    },
    async listContactTasks(id): Promise<ThreadTask[]> {
      const threadIds = new Set((await this.contactTimeline(id, 0, 100)).map((item) => item.threadId));
      const tasks = await this.listTasks();
      return tasks.filter((task) => task.threadId && threadIds.has(task.threadId) && (task.status === "open" || task.status === "in_progress"));
    },
    async contactGroupTimeline(id, offset = 0, limit = 30, accountId) {
      const group = (await client.listContactGroups()).find((item) => item.id === id);
      const members = await Promise.all((group?.memberIds ?? []).map((memberId) => client.getContactProfile(memberId)));
      return timelineForAddresses(members.flatMap((member) => member?.addresses ?? []), offset, Math.min(100, Math.max(1, limit)), accountId);
    },
    async contactTimeline(id, offset = 0, limit = 30, accountId): Promise<ContactTimelineItem[]> {
      const profile = await client.getContactProfile(id);
      if (!profile) return [];
      return timelineForAddresses(profile.addresses, offset, limit, accountId);
    },
    async contactActivity(id): Promise<ContactActivity> {
      const profile = await client.getContactProfile(id);
      const target = new Set((profile?.addresses ?? []).map((address) => address.toLocaleLowerCase()));
      const sent: string[] = [];
      const received: string[] = [];
      const threadIds = new Set<string>();
      for (const thread of threads) {
        for (const message of (await client.getThread(thread.id)).messages) {
          const sender = parseAddress(message.sender).email.toLocaleLowerCase();
          const toTarget = message.recipients.flatMap(splitAddressList).some((raw) => target.has(parseAddress(raw).email.toLocaleLowerCase()));
          if (target.has(sender)) received.push(message.sentAt);
          else if (sender === thread.accountId.toLocaleLowerCase() && toTarget) sent.push(message.sentAt);
          else continue;
          threadIds.add(thread.id);
        }
      }
      const all = [...sent, ...received].sort();
      return {
        sentCount: sent.length,
        receivedCount: received.length,
        threadCount: threadIds.size,
        firstAt: all[0] ?? null,
        lastSentAt: sent.sort().at(-1) ?? null,
        recentReceivedAt: received.sort().reverse().slice(0, 24),
      };
    },
    /** Mirrors `Database::sender_history` over the in-memory mailbox. */
    async senderHistory(accountId, email, limit = 50): Promise<SenderHistory> {
      const target = email.trim().toLocaleLowerCase();
      const received = threads.filter((thread) => thread.accountId === accountId)
        .flatMap((thread) => messagesFor(thread)
          .filter((message) => parseAddress(message.sender).email.toLocaleLowerCase() === target)
          .map((message) => ({ thread, message })))
        .sort((left, right) => right.message.sentAt.localeCompare(left.message.sentAt));
      const listed: SenderHistory["threads"] = [];
      const inbox: string[] = [];
      for (const { thread, message } of received) {
        if (!thread.archived && !thread.trashed && !inbox.includes(thread.id)) inbox.push(thread.id);
        if (!thread.trashed && listed.length < limit && !listed.some((item) => item.threadId === thread.id)) {
          listed.push({ threadId: thread.id, subject: thread.subject, snippet: thread.snippet, sentAt: message.sentAt });
        }
      }
      const sent = threads.filter((thread) => thread.accountId === accountId).flatMap(messagesFor)
        .filter((message) => parseAddress(message.sender).email.toLocaleLowerCase() === accountId.toLocaleLowerCase()
          && message.recipients.flatMap(splitAddressList).some((raw) => parseAddress(raw).email.toLocaleLowerCase() === target))
        .map((message) => message.sentAt).sort();
      return {
        receivedCount: received.length,
        readCount: received.filter(({ message }) => !message.unread).length,
        firstAt: received.at(-1)?.message.sentAt ?? null,
        lastSentAt: sent.at(-1) ?? null,
        recentReceivedAt: received.slice(0, 24).map(({ message }) => message.sentAt),
        inboxThreadIds: inbox,
        threads: listed,
      };
    },
    async listSenderRules(): Promise<SenderRule[]> {
      return structuredClone(senderRules);
    },
    /** Mirrors `Database::mute_sender`; the preview has no sync to apply rules to new mail. */
    async muteSender(accountId, matchKind, matchValue, archiveThreadIds): Promise<MuteResult> {
      const value = matchValue.trim().toLocaleLowerCase().replace(/^@/, "");
      if (matchKind === "address" ? !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(value) : !/^[a-z0-9-]+(\.[a-z0-9-]+)+$/.test(value)) {
        throw new Error(matchKind === "address" ? "Mute needs a complete email address" : "Mute needs a domain such as example.com");
      }
      let rule = senderRules.find((item) => item.accountId === accountId && item.matchKind === matchKind && item.matchValue === value);
      if (!rule) {
        rule = { id: crypto.randomUUID(), accountId, matchKind, matchValue: value, action: "mute", createdAt: new Date().toISOString() };
        senderRules.push(rule);
      }
      const archivedThreadIds: string[] = [];
      const unreadThreadIds: string[] = [];
      for (const id of new Set(archiveThreadIds)) {
        const thread = threads.find((item) => item.id === id && item.accountId === accountId && !item.archived && !item.trashed);
        if (!thread) continue;
        if (thread.unread) unreadThreadIds.push(id);
        await client.mutateThreads([{ kind: "read", threadId: id, value: true }, { kind: "archive", threadId: id, value: true }]);
        archivedThreadIds.push(id);
      }
      return { rule: structuredClone(rule), archivedThreadIds, unreadThreadIds };
    },
    async deleteSenderRule(id) {
      senderRules = senderRules.filter((rule) => rule.id !== id);
    },
    /** The preview has no stored headers; every sample sender reads as verified. */
    async messageTrust(messageId): Promise<MessageTrust | null> {
      const message = findMessage(messageId);
      if (!message) return null;
      const domain = parseAddress(message.sender).email.split("@")[1]?.toLocaleLowerCase() ?? "";
      if (!domain) return null;
      return {
        fromDomain: domain,
        authentication: { spf: "pass", dkim: "pass", dmarc: "pass", dkimDomains: [domain], spfDomains: [domain] },
        replyTo: null,
      };
    },
    /** Read from the sample conversations and saved contacts, as the app reads its cache. */
    async senderFamiliarity(messageId, email, name): Promise<SenderFamiliarity> {
      const address = email.trim().toLocaleLowerCase();
      const own = new Set(accounts.map((account) => account.email.toLocaleLowerCase()));
      const all = threads.flatMap(messagesFor);
      const sent = all.filter((message) => own.has(parseAddress(message.sender).email.toLocaleLowerCase()));
      const toAddress = sent.filter((message) => message.recipients.some((recipient) => parseAddress(recipient).email.toLocaleLowerCase() === address))
        .sort((left, right) => left.sentAt.localeCompare(right.sentAt));
      const current = findMessage(messageId);
      const contact = savedContactProfiles.find((profile) => profile.addresses.some((item) => item.toLocaleLowerCase() === address));
      const folded = name.trim().toLocaleLowerCase();
      const knownAddresses = new Set([
        ...sent.flatMap((message) => message.recipients.map((recipient) => parseAddress(recipient).email.toLocaleLowerCase())),
        ...savedContactProfiles.flatMap((profile) => profile.addresses.map((item) => item.toLocaleLowerCase())),
      ]);
      const earlier = all
        .filter((message) => message.id !== messageId && parseAddress(message.sender).email.toLocaleLowerCase() === address && (!current || message.sentAt < current.sentAt))
        .sort((left, right) => left.sentAt.localeCompare(right.sentAt));
      return {
        sentCount: toAddress.length,
        firstSentAt: toAddress[0]?.sentAt ?? null,
        firstReceivedAt: earlier[0]?.sentAt ?? null,
        receivedBefore: all.some((message) => message.id !== messageId && parseAddress(message.sender).email.toLocaleLowerCase() === address
          && (!current || message.sentAt < current.sentAt)),
        contactName: contact?.displayName ?? null,
        nameMatches: folded.includes(" ") ? savedContactProfiles
          .filter((profile) => profile.displayName?.trim().toLocaleLowerCase() === folded)
          .flatMap((profile) => profile.addresses.map((item) => item.toLocaleLowerCase()))
          .filter((item) => item !== address).slice(0, 3) : [],
        knownDomains: [...new Set([...knownAddresses].map((item) => item.split("@")[1]).filter(Boolean))].sort(),
        deliveryPatterns: structuredClone(deliveryPatterns.filter((pattern) => pattern.accountId === threads.find((thread) => thread.id === current?.threadId)?.accountId && pattern.requester === address)),
      };
    },
    async confirmSenderDelivery(messageId, linkOrigins) {
      const message = findMessage(messageId);
      const thread = threads.find((item) => item.id === message?.threadId);
      if (!message || !thread) throw new Error("Email not found");
      const senderEmail = parseAddress(message.sender).email.toLocaleLowerCase();
      const origins = [...new Set(linkOrigins.map((origin) => new URL(origin).origin))].sort();
      if (!deliveryPatterns.some((pattern) => pattern.accountId === thread.accountId && pattern.requester === senderEmail && JSON.stringify(pattern.linkOrigins) === JSON.stringify(origins))) {
        deliveryPatterns.push({ id: crypto.randomUUID(), accountId: thread.accountId, requester: senderEmail, senderEmail, replyTo: null, linkOrigins: origins, authenticated: true, sourceMessageId: messageId, confirmedAt: new Date().toISOString() });
      }
    },
    async forgetSenderDelivery(id) {
      deliveryPatterns = deliveryPatterns.filter((pattern) => pattern.id !== id);
    },
    async contextCandidates(query) {
      const words=query.terms.map((term) => term.toLocaleLowerCase());
      const sources=query.sourceMessageId ? threads.filter((thread) => query.accountIds.includes(thread.accountId) && !thread.trashed && messagesFor(thread).some((message) => message.id===query.sourceMessageId)) : [];
      const sourceId=sources.length===1 ? sources[0]!.id : undefined;
      return threads.filter((thread) => query.accountIds.includes(thread.accountId) && !thread.trashed && !thread.labels.includes("SPAM")
        && (thread.id===query.threadId || thread.id===sourceId || words.some((term) => `${thread.subject} ${thread.snippet}`.toLocaleLowerCase().includes(term))
          || messagesFor(thread).some((message) => [message.sender,...message.recipients].some((address) => query.attendees.includes(parseAddress(address).email.toLocaleLowerCase()))))
        && (query.threadId || thread.id===sourceId || ((!query.after || thread.lastMessageAt>=query.after) && (!query.before || thread.lastMessageAt<query.before))))
        .sort((a,b) => Number(b.id===(query.threadId ?? sourceId))-Number(a.id===(query.threadId ?? sourceId)) || b.lastMessageAt.localeCompare(a.lastMessageAt) || a.id.localeCompare(b.id))
        .slice(0,120).map((thread) => ({threadId:thread.id, accountId:thread.accountId, subject:thread.subject, sentAt:thread.lastMessageAt,
          participants:messagesFor(thread).flatMap((message) => [message.sender,...message.recipients]), source:thread.id===sourceId}));
    },
    async listFiles(query) {
      const files: WorkspaceFile[]=[];
      let hiddenCalendar=0;
      for (const thread of threads) {
        if (!query.accountIds.includes(thread.accountId) || thread.trashed || thread.labels.includes("SPAM") || (query.threadId && thread.id!==query.threadId) || (query.threadIds && !query.threadIds.includes(thread.id))) continue;
        for (const message of messagesFor(thread)) {
          const direction=parseAddress(message.sender).email.toLocaleLowerCase()===thread.accountId.toLocaleLowerCase() ? "sent" : "received";
          for (const attachment of message.attachments) {
            const starred=fileStars.has(JSON.stringify([message.id,attachment.id]));
            const kind=isCalendarAttachment(attachment) ? "calendar" : attachmentKind(attachment.filename,attachment.mimeType);
            const searchable=kind==="calendar" ? `${attachment.filename}\n${thread.subject}` : attachment.filename;
            if (attachment.inline || (query.starred && !starred) || (query.search && !searchable.toLocaleLowerCase().includes(query.search.toLocaleLowerCase()))
              || (query.sender && !message.sender.toLocaleLowerCase().includes(query.sender.toLocaleLowerCase())) || (query.type && kind!==query.type)
              || (query.direction && direction!==query.direction) || (query.after && message.sentAt<query.after) || (query.before && message.sentAt>=query.before)) continue;
            if (query.excludeCalendar && kind==="calendar") { hiddenCalendar++; continue; }
            files.push({accountId:thread.accountId,messageId:message.id,threadId:thread.id,subject:thread.subject,sentAt:message.sentAt,sender:message.sender,direction,attachment,starred,availability:"unknown"});
          }
        }
      }
      files.sort((a,b) => Number(b.messageId===query.priorityMessageId)-Number(a.messageId===query.priorityMessageId) || (query.prioritizeStarred ? Number(b.starred)-Number(a.starred) : 0) || b.sentAt.localeCompare(a.sentAt) || a.messageId.localeCompare(b.messageId) || a.attachment.id.localeCompare(b.attachment.id));
      return structuredClone({files:files.slice(query.offset ?? 0,(query.offset ?? 0)+(query.limit ?? 50)),total:files.length,hiddenCalendar});
    },
    async fileStars(messageIds) { return [...fileStars].map((key) => JSON.parse(key) as [string,string]).filter(([messageId]) => messageIds.includes(messageId)); },
    async setFileStar(accountId,messageId,attachmentId,starred) {
      const thread=threads.find((thread) => (accountId===undefined || thread.accountId===accountId) && messagesFor(thread).some((message) => message.id===messageId && message.attachments.some((attachment) => attachment.id===attachmentId && !attachment.inline)));
      if (!thread) throw new Error("Attachment not found");
      const key=JSON.stringify([messageId,attachmentId]);
      if (starred) fileStars.add(key); else fileStars.delete(key);
      try { localStorage.setItem("threestrands.demo.fileStars",JSON.stringify([...fileStars])); } catch { /* Keep the session usable without storage. */ }
    },
    async contactFiles(id, limit) {
      const profile = await client.getContactProfile(id);
      const target = new Set((profile?.addresses ?? []).map((address) => address.toLocaleLowerCase()));
      const files: ContactFile[] = [];
      for (const thread of threads) {
        for (const message of (await client.getThread(thread.id)).messages) {
          if (!target.has(parseAddress(message.sender).email.toLocaleLowerCase())) continue;
          for (const attachment of message.attachments) {
            if (!attachment.inline && !isCalendarAttachment(attachment)) files.push({ messageId: message.id, threadId: thread.id, subject: thread.subject, sentAt: message.sentAt, attachment });
          }
        }
      }
      files.sort((left, right) => right.sentAt.localeCompare(left.sentAt));
      return structuredClone({ files: files.slice(0, limit), total: files.length });
    },
    async enrichContact() { return { suggestions: [], messagesReviewed: 0, hasMore: false }; },
    async pinContact(_accountId, email, displayName) {
      const normalized = email.trim().toLocaleLowerCase();
      const existing = contacts.find((contact) => contact.email === normalized);
      if (existing) {
        existing.pinned = true;
        if (displayName) existing.displayName = displayName;
      } else {
        contacts = [
          ...contacts,
          {
            email: normalized,
            displayName,
            sentCount: 0,
            receivedCount: 0,
            lastInteractedAt: new Date().toISOString(),
            pinned: true,
          },
        ];
      }
    },
    async unpinContact(_accountId, email) {
      const normalized = email.trim().toLocaleLowerCase();
      contacts = contacts
        .map((contact) => (contact.email === normalized ? { ...contact, pinned: false } : contact))
        .filter((contact) => contact.pinned || contact.sentCount > 0 || contact.receivedCount > 0);
    },
    async unsubscribe(messageId): Promise<UnsubscribeResult> {
      const methods = findMessage(messageId)?.unsubscribe?.methods ?? [];
      if (methods.length === 0) {
        throw new Error("This message has no unsubscribe option");
      }
      return methods.includes("oneClick")
        ? { method: "oneClick", outcome: "requested", httpStatus: 200 }
        : { method: methods[0]!, outcome: "opened", httpStatus: null };
    },
    async sync() {
      status.lastSuccessfulSync = new Date().toISOString();
      return { ...status };
    },
    async flushPending() {
      return { ...status };
    },
    async syncStatus() {
      return { ...status };
    },
    async mailSyncActivity() {
      return [];
    },
    async prioritizeAccount() {},
    async retryFailedMutations() {
      return { ...status };
    },
    async dismissSyncProblems() {
      return { ...status };
    },
    async recoveryStatus() {
      return null;
    },
    async googleAuthStatus() {
      return {
        configured: googleOAuthClients.length > 0,
        connected: accounts.some((account) => account.provider === "gmail"),
        calendarConnected: calendarAccounts.some((account) => account.status === "connected"),
        gmailConfigured: googleOAuthClients.length > 0,
        calendarConfigured: googleOAuthClients.length > 0,
        bundledCalendar: false,
        envOverride: false,
      };
    },
    async listGoogleOAuthClients() {
      return googleOAuthClients.map((client) => ({
        ...client,
        mailAccounts: accounts
          .filter((account) => account.provider === "gmail" && account.oauthClientId === client.clientId)
          .map((account) => account.email),
        calendarAccounts: calendarAccounts
          .filter((account) => account.oauthClientId === client.clientId)
          .map((account) => account.email),
      }));
    },
    async pickGoogleOAuthClientFile() {
      stagedOrganizationId = null;
      stagedGoogleOAuthClient = {
        clientId: `demo-${googleOAuthClients.length + 1}.apps.googleusercontent.com`,
        suggestedName: `Workspace OAuth ${googleOAuthClients.length + 1}`,
        projectId: `workspace-${googleOAuthClients.length + 1}`,
        alreadyExists: false,
      };
      return structuredClone(stagedGoogleOAuthClient);
    },
    async stageGoogleOAuthOrgCode(code) {
      const compact = code.replace(/\s+/g, "");
      if (!compact.startsWith("TSORG1-") || compact.length <= "TSORG1-".length) {
        throw new Error("This isn't a ThreeStrands organization join code.");
      }
      stagedOrganizationId = crypto.randomUUID();
      stagedGoogleOAuthClient = {
        clientId: `demo-org-${googleOAuthClients.length + 1}.apps.googleusercontent.com`,
        suggestedName: `Workspace Org ${googleOAuthClients.length + 1}`,
        projectId: `workspace-org-${googleOAuthClients.length + 1}`,
        alreadyExists: false,
      };
      return structuredClone(stagedGoogleOAuthClient);
    },
    async saveStagedGoogleOAuthClient(displayName) {
      if (!stagedGoogleOAuthClient) throw new Error("No OAuth JSON file is staged to save.");
      const trimmed = displayName.trim();
      if (!trimmed) throw new Error("Enter a name for this OAuth client.");
      const client: GoogleOAuthClientSummary = {
        clientId: stagedGoogleOAuthClient.clientId,
        displayName: trimmed,
        projectId: stagedGoogleOAuthClient.projectId,
        createdAt: new Date().toISOString(),
        secretAvailable: true,
        orgId: stagedOrganizationId,
        mailAccounts: [],
        calendarAccounts: [],
      };
      if (stagedOrganizationId) {
        organizations.push({
          orgId: stagedOrganizationId, orgName: trimmed, logoDataUrl: null,
          managesUpdates: false, receivesUpdates: false, mailAccounts: [],
        });
      }
      stagedGoogleOAuthClient = null;
      stagedOrganizationId = null;
      googleOAuthClients = [...googleOAuthClients.filter((item) => item.clientId !== client.clientId), client];
      return structuredClone(client);
    },
    async cancelStagedGoogleOAuthClient() {
      stagedGoogleOAuthClient = null;
      stagedOrganizationId = null;
    },
    async renameGoogleOAuthClient(clientId, displayName) {
      const trimmed = displayName.trim();
      if (!trimmed) throw new Error("OAuth client display name cannot be empty");
      const target = googleOAuthClients.find((item) => item.clientId === clientId);
      if (!target) throw new Error("Google OAuth client not found");
      target.displayName = trimmed;
      return structuredClone(target);
    },
    async deleteGoogleOAuthClient(clientId) {
      googleOAuthClients = googleOAuthClients.filter((item) => item.clientId !== clientId);
    },
    async exportGoogleOAuthOrgCode(clientId, orgName) {
      const target = googleOAuthClients.find((item) => item.clientId === clientId);
      if (!target) throw new Error("Google OAuth client not found.");
      if (!target.secretAvailable) {
        throw new Error(
          "The OAuth client secret is missing on this device. Re-import its JSON file before exporting an organization join code.",
        );
      }
      const label = (orgName?.trim() || target.displayName).slice(0, 24);
      return `TSORG1-demo-${encodeURIComponent(label)}`;
    },
    async listOrganizations() {
      return structuredClone(organizations.map((org) => ({
        ...org,
        managesUpdates: managedOrgChannels.some((channel) => channel.orgId === org.orgId),
        receivesUpdates: orgSubscriptions.some((sub) => sub.orgId === org.orgId),
      })));
    },
    async addOrganization(name) {
      organizations.push({
        orgId: crypto.randomUUID(), orgName: name.trim(), logoDataUrl: null,
        managesUpdates: false, receivesUpdates: false, mailAccounts: [],
      });
    },
    async removeOrganization(orgId) {
      organizations = organizations.filter((org) => org.orgId !== orgId);
    },
    async pickOrganizationLogo() {
      return null;
    },
    async chooseOrganizationLogo() {
      return false;
    },
    async removeOrganizationLogo(orgId) {
      const org = organizations.find((item) => item.orgId === orgId);
      if (org) org.logoDataUrl = null;
    },
    async setMailAccountOrganization(email, orgId) {
      if (!accounts.some((account) => account.email === email)) throw new Error("Mail account not found.");
      for (const org of organizations) {
        org.mailAccounts = org.mailAccounts.filter((accountEmail) => accountEmail !== email);
        if (org.orgId === orgId) org.mailAccounts.push(email);
      }
    },
    async listOrgSubscriptions() {
      return structuredClone(orgSubscriptions);
    },
    async pollOrgSubscriptionNow(orgId) {
      const target = orgSubscriptions.find((item) => item.orgId === orgId);
      if (!target) throw new Error("Organization subscription not found.");
      target.lastPolledAt = new Date().toISOString();
      target.lastError = null;
      return structuredClone(target);
    },
    async unsubscribeOrgChannel(orgId) {
      orgSubscriptions = orgSubscriptions.filter((item) => item.orgId !== orgId);
    },
    async listManagedOrgChannels() {
      return structuredClone(managedOrgChannels);
    },
    async createManagedOrgChannel(request) {
      const orgId = request.orgId ?? crypto.randomUUID();
      const organization = organizations.find((org) => org.orgId === orgId);
      const orgName = organization?.orgName ?? request.orgName.trim();
      const logoDataUrl = request.logoPngBase64 ? `data:image/png;base64,${request.logoPngBase64}` : null;
      if (!organization) {
        organizations.push({ orgId, orgName, logoDataUrl, managesUpdates: false, receivesUpdates: false, mailAccounts: [] });
      } else if (logoDataUrl) {
        organization.logoDataUrl = logoDataUrl;
      }
      const created: ManagedOrgChannelSummary = {
        orgId,
        orgName,
        verifyKeyHex: "11".repeat(32),
        hasReadKey: request.encrypted,
        sourceKind: request.sourceKind,
        sourceSummary:
          request.sourceKind === "https"
            ? `HTTPS · ${request.httpsUrl ?? "https://org.example/org.cbor"}`
            : request.sourceKind === "folder"
              ? `Folder · ${request.folderPath ?? "/tmp/org"}`
              : `S3 · ${request.s3Bucket ?? "org-bucket"}`,
        pollIntervalSecs: request.pollIntervalSecs ?? 3600,
        publishedRevision: 0,
        lastPublishedAt: null,
        clientIds: request.clientIds,
        createdAt: new Date().toISOString(),
      };
      managedOrgChannels = [...managedOrgChannels, created];
      return structuredClone(created);
    },
    async publishManagedOrgChannel(orgId, clientIds, rotateSigningKey) {
      const target = managedOrgChannels.find((item) => item.orgId === orgId);
      if (!target) throw new Error("Managed organization channel not found.");
      target.publishedRevision += 1;
      target.lastPublishedAt = new Date().toISOString();
      if (clientIds) target.clientIds = [...clientIds];
      if (rotateSigningKey) target.verifyKeyHex = "22".repeat(32);
      return { channel: structuredClone(target), outputPath: "/tmp/org-manifest.cbor" };
    },
    async exportManagedOrgJoinCode(orgId) {
      const target = managedOrgChannels.find((item) => item.orgId === orgId);
      if (!target) throw new Error("Managed organization channel not found.");
      return `TSORG1-live-${encodeURIComponent(target.orgId)}`;
    },
    async deleteManagedOrgChannel(orgId) {
      managedOrgChannels = managedOrgChannels.filter((item) => item.orgId !== orgId);
    },
    async connectGoogle() {
      status.lastSuccessfulSync = new Date().toISOString();
      return { ...status };
    },
    async disconnectGoogle() {},
    async listAccounts() {
      return structuredClone(accounts);
    },
    async addAccount(provider, oauthClientId) {
      const palette = ["#4285F4", "#34A853", "#EA4335", "#FBBC05", "#9C27B0", "#00ACC1", "#FF7043", "#5C6BC0"];
      const client = oauthClientId
        ? googleOAuthClients.find((item) => item.clientId === oauthClientId)
        : undefined;
      const account: Account = {
        email: `demo-${accounts.length + 1}@example.com`,
        displayName: null,
        color: palette[accounts.length % palette.length]!,
        status: "connected",
        provider,
        // Gmail has full labels; a bare demo IMAP account (added without the
        // setup flow that chooses label storage) has none.
        labelModel: provider === "gmail" ? "gmailLabels" : "imapNoUserLabels",
        sortOrder: accounts.length,
        connectedAt: new Date().toISOString(),
        lastSyncedAt: null,
        onThisDevice: true,
        oauthClientId: oauthClientId ?? null,
        oauthClientName: client?.displayName ?? null,
        oauthClientMissing: false,
      };
      accounts = [...accounts, account];
      return structuredClone(account);
    },
    async removeAccount(email) {
      accounts = accounts.filter((account) => account.email !== email);
      for (const org of organizations) org.mailAccounts = org.mailAccounts.filter((accountEmail) => accountEmail !== email);
    },
    async discoverImapSettings() {
      // The demo backend has no network; always fall through to manual setup.
      return null;
    },
    async probeImapCertificate(host) {
      // A plausible self-signed probe so the cert-trust UI can be exercised
      // in the demo without a real server.
      return {
        certificate: {
          subject: `CN=${host}`,
          issuer: `CN=${host}`,
          sha256Fingerprint:
            "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:" +
            "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99",
        },
        trustedByPlatform: false,
      };
    },
    async probeSmtpCertificate(host) {
      // A plausible self-signed probe so the cert-trust UI can be exercised
      // in the demo without a real server.
      return {
        certificate: {
          subject: `CN=${host}`,
          issuer: `CN=${host}`,
          sha256Fingerprint:
            "BB:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:" +
            "BB:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99",
        },
        trustedByPlatform: false,
      };
    },
    async testAndSaveImapAccount(request) {
      const palette = ["#6D4AFF", "#00ACC1", "#FF7043", "#5C6BC0"];
      const account: Account = {
        email: request.email,
        displayName: null,
        color: palette[accounts.length % palette.length]!,
        status: "connected",
        provider: "imap",
        // Mirror the Rust `label_model_for`: the chosen label storage decides
        // which label actions the UI offers.
        labelModel:
          request.labelStorage === "folders"
            ? "imapLabelFolders"
            : request.labelStorage === "keywords"
              ? "imapKeywords"
              : "imapNoUserLabels",
        sortOrder: accounts.length,
        connectedAt: new Date().toISOString(),
        lastSyncedAt: null,
        onThisDevice: true,
      };
      accounts = [...accounts, account];
      return structuredClone(account);
    },
    async previewGmailImapSwitch(email, _password) {
      const account = accounts.find((item) => item.email === email);
      if (account?.provider !== "gmail") throw new Error("This account is no longer set up with Gmail.");
      return { taskCount: 0, goalCount: 0, unverifiedTaskLinks: [], splitInboxes: [], labels: [] };
    },
    async switchGmailToImap(email, _password, _choices) {
      const account = accounts.find((item) => item.email === email);
      if (account?.provider !== "gmail") throw new Error("This account is no longer set up with Gmail.");
      const converted = { ...account, provider: "imap", labelModel: "imapNativeLabels" } as const;
      accounts = accounts.map((item) => item.email === email ? converted : item);
      return structuredClone(converted);
    },
    async discoverImapMailboxes(_email): Promise<ImapMailboxMapping> {
      // The demo backend has no IMAP server; return a plausible primary-account
      // layout so the mapping screen can be exercised in browser preview. The
      // roles come from attributes, like the real primary account's LIST.
      return {
        proposals: [
          { role: "sent", mailbox: "Sent", source: "special_use" },
          { role: "archive", mailbox: "Archive", source: "special_use" },
          { role: "drafts", mailbox: "Drafts", source: "special_use" },
          { role: "trash", mailbox: "Trash", source: "special_use" },
          { role: "junk", mailbox: "Spam", source: "special_use" },
          { role: "all", mailbox: "All Mail", source: "special_use" },
        ],
        labelContainers: [
          { name: "Labels", delimiter: "/", specialUse: null },
          { name: "Projects", delimiter: "/", specialUse: null },
        ],
        selectable: [
          { name: "INBOX", delimiter: "/", specialUse: null },
          { name: "Sent", delimiter: "/", specialUse: "\\Sent" },
          { name: "Archive", delimiter: "/", specialUse: "\\Archive" },
          { name: "Drafts", delimiter: "/", specialUse: "\\Drafts" },
          { name: "Trash", delimiter: "/", specialUse: "\\Trash" },
          { name: "Spam", delimiter: "/", specialUse: "\\Junk" },
          { name: "All Mail", delimiter: "/", specialUse: "\\All" },
        ],
      };
    },
    async commitImapMailboxMapping(_commit): Promise<void> {
      // The demo has no settings row to persist into; accept and no-op so the
      // confirm step completes in browser preview.
    },
    async finishImapAccountSetup(_email): Promise<void> {},
    async refreshGmailAliases(account) { return client.listIdentities(account); },
    async getImapSendingOptions(account): Promise<ImapSendingOptions> {
      // Browser preview has no real IMAP account: a single identity, no
      // override, detection not yet decided.
      return { identities: [{ address: account }], serverSavesSentOverride: false, sentCopyDetected: null };
    },
    async setImapIdentities(account, identities): Promise<SendingIdentity[]> {
      // Accept the submission in preview; the login stays first and the rest
      // echo back (no persistence).
      const rest = identities
        .filter((identity) => identity.address.trim().toLowerCase() !== account.toLowerCase())
        .map((identity) => ({ address: identity.address.trim(), displayName: identity.displayName?.trim() || undefined }));
      return [{ address: account }, ...rest];
    },
    async setImapServerSavesSent(): Promise<void> {},
    async resetImapSentCopyDetection(): Promise<void> {},
    async getImapConnectionSettings(account): Promise<ImapConnectionSettings> {
      // Browser preview has no real server; show a local Bridge-style setup.
      return {
        imapHost: "127.0.0.1", imapPort: 1143, imapSecurity: "start_tls", imapUsername: account,
        smtpHost: "127.0.0.1", smtpPort: 1025, smtpSecurity: "start_tls", smtpUsername: account,
        imapCertificatePinned: true, smtpCertificatePinned: true,
      };
    },
    async checkImapCertificateChanges(): Promise<ImapCertificateChanges> {
      // The browser preview's local servers never rotate their certificates.
      return { imap: null, smtp: null };
    },
    async updateImapConnection(update) {
      const account = accounts.find((candidate) => candidate.email === update.email);
      if (!account) throw new Error("Account not found");
      account.status = "connected";
      return structuredClone(account);
    },
    async reconnectAccount(email, oauthClientId) {
      const account = accounts.find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      account.status = "connected";
      if (oauthClientId !== undefined) {
        account.oauthClientId = oauthClientId;
        account.oauthClientName =
          googleOAuthClients.find((item) => item.clientId === oauthClientId)?.displayName ?? null;
        account.oauthClientMissing = false;
      }
      return structuredClone(account);
    },
    async setAccountDisplayName(email, displayName) {
      const account = accounts.find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      const normalized = displayName?.trim() || null;
      if (normalized && (normalized.length > 200 || Array.from(normalized).some((character) => /[\u0000-\u001f\u007f]/.test(character)))) {
        throw new Error("Sender name must be 200 characters or fewer and cannot contain control characters");
      }
      account.displayName = normalized;
    },
    async setAccountNickname(email, nickname) {
      const account = accounts.find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      const normalized = nickname?.trim() || null;
      if (normalized && (Array.from(normalized).length > 200 || /\p{Cc}/u.test(normalized))) {
        throw new Error("Account nickname must be 200 characters or fewer and cannot contain control characters");
      }
      account.nickname = normalized;
    },
    async setAccountColor(email, color) {
      const account = accounts.find((candidate) => candidate.email === email);
      if (!account) throw new Error("Account not found");
      account.color = color;
    },
    async reorderAccounts(emails) {
      accounts = emails
        .map((email, index) => {
          const account = accounts.find((candidate) => candidate.email === email);
          return account ? { ...account, sortOrder: index } : null;
        })
        .filter((account): account is Account => account !== null);
    },
    async listCalendarAccounts() {
      return structuredClone(calendarAccounts);
    },
    async addCalendarAccount(oauthClientId) {
      const email = accounts[0]?.email ?? DEMO_ACCOUNT_ID;
      const client = oauthClientId
        ? googleOAuthClients.find((item) => item.clientId === oauthClientId)
        : undefined;
      const account: CalendarAccount = {
        email,
        connectedAt: new Date().toISOString(),
        status: "connected",
        provider: "google",
        oauthClientId: oauthClientId ?? null,
        oauthClientName: client?.displayName ?? null,
        oauthClientMissing: false,
      };
      calendarAccounts = [account];
      calendarOptions = [
        {
          id: email,
          accountId: email,
          name: "My calendar",
          primary: true,
          selected: true,
          writable: true,
        },
      ];
      return structuredClone(account);
    },
    async reconnectCalendarAccount(email, options) {
      const account = calendarAccounts.find((candidate) => candidate.email === email);
      if (!account) throw new Error("Calendar account not found");
      account.status = "connected";
      if (options?.useDefaultClient) {
        account.oauthClientId = null;
        account.oauthClientName = null;
        account.oauthClientMissing = false;
      } else if (options?.oauthClientId !== undefined) {
        account.oauthClientId = options.oauthClientId;
        account.oauthClientName =
          googleOAuthClients.find((item) => item.clientId === options.oauthClientId)?.displayName ?? null;
        account.oauthClientMissing = false;
      }
      return structuredClone(account);
    },
    async removeCalendarAccount(email) {
      calendarAccounts = calendarAccounts.filter((account) => account.email !== email);
      calendarOptions = calendarOptions.filter((calendar) => calendar.accountId !== email);
    },
    async reorderCalendarAccounts(emails) {
      calendarAccounts = emails
        .map((email) => calendarAccounts.find((candidate) => candidate.email === email))
        .filter((account): account is CalendarAccount => account !== undefined);
    },
    async listCalendarOptions() {
      return structuredClone(calendarOptions);
    },
    async setAvailabilityCalendarSelection(accountId, calendarIds) {
      calendarOptions = calendarOptions.map((calendar) => calendar.accountId === accountId
        ? { ...calendar, availabilitySelected: isHolidayCalendar(calendar.id) || calendarIds.includes(calendar.id) } : calendar);
      return structuredClone(calendarOptions.filter((calendar) => calendar.accountId === accountId));
    },
    async setCalendarSelection(accountId, calendarIds) {
      const selected = new Set(calendarIds);
      calendarOptions = calendarOptions.map((calendar) =>
        calendar.accountId === accountId
          ? { ...calendar, selected: selected.has(calendar.id) }
          : calendar
      );
      return structuredClone(calendarOptions.filter((calendar) => calendar.accountId === accountId));
    },
    async listScheduleEvents(timeMin, timeMax) {
      const connected = new Set(
        calendarAccounts.filter((account) => account.status === "connected").map((account) => account.email),
      );
      return {
        events: structuredClone(scheduleEvents
          .filter((event) => connected.has(event.accountId))
          .filter((event) => {
            const [start, end] = eventRange(event);
            return end > Date.parse(timeMin) && start < Date.parse(timeMax);
          })
          .sort((a, b) => eventRange(a)[0] - eventRange(b)[0])),
        errors: [],
      };
    },
    async listEventsCreatedBetween(createdMin, createdMax) {
      // Demo events carry no creation time; pretend each meeting was set up two days before it starts. An event with guests and no RSVP is one the user organizes.
      const min = Date.parse(createdMin);
      const max = Date.parse(createdMax);
      const events: CreatedScheduleEvent[] = connectedEvents()
        .filter((event) => !event.canRespond && (event.attendees?.length ?? 0) > 0 && !event.sourceTaskId && !event.sourcePlanKey && !event.eventType)
        .map((event) => ({ ...structuredClone(event), created: new Date(eventRange(event)[0] - 2 * 86_400_000).toISOString() }))
        .filter((event) => Date.parse(event.created) >= min && Date.parse(event.created) < max)
        .sort((a, b) => b.created.localeCompare(a.created));
      const known = new Map((await client.listContactProfiles("", 5000)).flatMap((profile) => profile.displayName ? profile.addresses.map((address) => [address.toLowerCase(), profile.displayName!] as const) : []));
      for (const event of events) {
        const names = Object.fromEntries((event.attendees ?? []).flatMap((address) => known.has(address) ? [[address, known.get(address)!]] : []));
        if (Object.keys(names).length) event.attendeeNames = names;
      }
      return { events, errors: [] };
    },
    async updateCalendarResponse(event, responseStatus) {
      const current = scheduleEvents.find((item) => item.id === event.id && item.accountId === event.accountId);
      if (!current || !current.canRespond) throw new Error("This event has no RSVP for your calendar");
      current.responseStatus = responseStatus;
      return structuredClone(current);
    },
    async findCalendarInvitation(_uid) {
      return null;
    },
    async calendarSeriesRecurrence(accountId, calendarId, seriesId) {
      const known = scheduleEvents.some((event) => event.accountId === accountId && event.calendarId === calendarId && event.seriesId === seriesId);
      return known ? ["RRULE:FREQ=MONTHLY;BYDAY=3MO"] : [];
    },
    async searchEventLocations(query) {
      // Mirrors the native ranking: letters and digits decide a match, most used first.
      const key = (text: string) => text.toLocaleLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
      const needle = key(query);
      if ([...query.trim()].length < 3 || !needle) return [];
      const places = new Map<string, { text: string; count: number }>();
      for (const event of scheduleEvents) {
        const location = event.location?.trim().replace(/\s+/g, " ");
        if (!location || !key(location).includes(needle)) continue;
        const place = places.get(key(location)) ?? { text: location, count: 0 };
        place.count += 1;
        places.set(key(location), place);
      }
      return [...places.values()].sort((left, right) => right.count - left.count || left.text.localeCompare(right.text))
        .slice(0, 8).map((place) => place.text);
    },
    async defaultAppStatus() {
      return { supported: false, mail: false, calendar: false, opensSystemSettings: false };
    },
    async makeDefaultApp(_role) {
      throw new Error("Default apps can only be set from an installed copy of ThreeStrands.");
    },
    async getDownloadSettings() {
      return { customDirectory: null, effectiveDirectory: "/Users/demo/Downloads", promptEachTime: true };
    },
    async chooseDownloadDirectory() {
      return { customDirectory: "/Users/demo/Downloads", effectiveDirectory: "/Users/demo/Downloads", promptEachTime: true };
    },
    async resetDownloadDirectory() {
      return { customDirectory: null, effectiveDirectory: "/Users/demo/Downloads", promptEachTime: true };
    },
    async setDownloadPromptEachTime(prompt) {
      return { customDirectory: null, effectiveDirectory: "/Users/demo/Downloads", promptEachTime: prompt };
    },
    async createCalendarEvent(request) {
      const calendar = calendarOptions.find((option) => option.id === request.calendarId && option.accountId === request.accountId && option.writable);
      if (!calendar) throw new Error("Choose a calendar where you can create events");
      if (!calendarAccounts.some((account) => account.email === request.accountId && account.status === "connected")) {
        throw new Error("Connect this calendar account in Settings first");
      }
      if (!request.title.trim() || Date.parse(request.end) <= Date.parse(request.start)) throw new Error("Enter a valid event title and time");
      const created: ScheduleEvent = {
        id: `${calendar.id}:demo-${crypto.randomUUID()}`,
        accountId: request.accountId,
        title: request.title.trim(),
        start: request.start,
        end: request.end,
        allDay: request.allDay ?? false,
        location: request.location?.trim() || null,
        description: request.description.trim() || null,
        attendees: request.attendees.map((email) => email.toLowerCase()),
        canEdit: true,
        sourceMessageId: request.sourceMessageId ?? null,
        sourceTaskId: request.sourceTaskId ?? null,
        sourcePlanKey: request.sourcePlanKey ?? null,
      };
      scheduleEvents.push(created);
      // An event from a conversation books it, releasing its offered times.
      const message = request.sourceMessageId ? findMessage(request.sourceMessageId) : null;
      if (message) {
        demoReleaseHolds({
          threadId: message.threadId,
          reason: "booked",
          event: created.allDay ? null : { title: created.title, start: created.start, end: created.end },
        });
      }
      return structuredClone(created);
    },
    async updateCalendarEvent(request) {
      const current = scheduleEvents.find((item) => item.id === request.eventId && item.accountId === request.accountId);
      if (!current || !current.canEdit) throw new Error("Only events you organize can be changed");
      if (!request.title.trim() || request.end <= request.start) throw new Error("Enter a valid event title and time");
      const title = request.title.trim();
      const location = request.location.trim() || null;
      const description = request.description.trim() || null;
      const attendees = request.attendees.map((email) => email.toLowerCase());
      if (request.scope === "series" && current.seriesId) {
        // Every occurrence keeps its place: the same time shift, the edited fields.
        const startDelta = Date.parse(request.start) - Date.parse(current.start);
        const endDelta = Date.parse(request.end) - Date.parse(current.end);
        const shifted = (value: string, delta: number) => {
          const instant = new Date(Date.parse(value) + delta).toISOString();
          return /^\d{4}-\d{2}-\d{2}$/.test(value) ? instant.slice(0, 10) : instant;
        };
        for (const sibling of scheduleEvents) {
          if (sibling.seriesId !== current.seriesId || sibling.accountId !== current.accountId) continue;
          Object.assign(sibling, {
            title,
            start: shifted(sibling.start, startDelta),
            end: shifted(sibling.end, endDelta),
            location,
            description,
            attendees: [...attendees],
          });
        }
        return structuredClone(current);
      }
      Object.assign(current, {
        title,
        start: request.start,
        end: request.end,
        allDay: request.allDay,
        location,
        description,
        attendees,
      });
      return structuredClone(current);
    },
    async deleteCalendarEvent(event, scope = "instance") {
      const index = scheduleEvents.findIndex((item) => item.id === event.id && item.accountId === event.accountId);
      if (index === -1 || !scheduleEvents[index].canEdit) throw new Error("Only events you organize can be changed");
      if (scope === "series" && event.seriesId) {
        for (let cursor = scheduleEvents.length - 1; cursor >= 0; cursor -= 1) {
          const sibling = scheduleEvents[cursor];
          if (sibling.seriesId === event.seriesId && sibling.accountId === event.accountId) scheduleEvents.splice(cursor, 1);
        }
        return;
      }
      scheduleEvents.splice(index, 1);
    },
    async listOfferedHolds(threadId) {
      return demoActiveHolds().filter((hold) => hold.threadId === threadId);
    },
    async releaseOfferedHolds(request) {
      return demoReleaseHolds(request);
    },
    async findAvailability(request: FindAvailabilityRequest): Promise<AvailabilityResult> {
      const start = new Date(request.rangeStart);
      const end = new Date(request.rangeEnd);
      const total = calendarOptions.filter((option) => !isHolidayCalendar(option.id) && (option.availabilitySelected ?? option.primary)).length;
      const candidates: AvailabilityResult["candidates"] = [];
      const perDay = new Map<string, number>();
      const busy = demoBusyIntervals(request.preferences.driveTimeBufferMinutes);
      // A day holding the daily meeting limit offers no times, as native does.
      const dayKeyFormat = new Intl.DateTimeFormat("sv-SE", { timeZone: request.preferences.timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
      const fullDays = new Set<string>();
      if (request.preferences.maxMeetingsPerDay > 0) {
        const connected = new Set(calendarAccounts.filter((account) => account.status === "connected").map((account) => account.email));
        const counts = new Map<string, number>();
        for (const event of scheduleEvents) {
          if (event.allDay || !connected.has(event.accountId)) continue;
          const option = calendarOptions.find((candidate) => candidate.accountId === event.accountId
            && (event.calendarId ? candidate.id === event.calendarId : candidate.primary));
          if (!option || isHolidayCalendar(option.id) || !(option.availabilitySelected ?? option.primary)) continue;
          const at = Date.parse(event.start);
          if (Number.isNaN(at)) continue;
          const key = dayKeyFormat.format(at);
          counts.set(key, (counts.get(key) ?? 0) + 1);
        }
        for (const [key, count] of counts) {
          if (count >= request.preferences.maxMeetingsPerDay) fullDays.add(key);
        }
      }
      const now = Date.now();
      const earliest = earliestMeetingSuggestion(request.preferences.minimumNoticeMinutes, now);
      // Times offered in other conversations stay candidates, marked as held.
      const holds = demoActiveHolds().filter((hold) => hold.threadId !== request.threadId);
      const status = total > 0 ? (request.coworkers?.emails.length ? "partiallyChecked" : "verified") : "unverified";
      const coverage = { checkedCalendarCount: total, totalCalendarCount: total + (request.coworkers?.emails.length ?? 0), uncheckedCalendars: request.coworkers?.emails ?? [], errors: [] };
      // Named days limit the search; excluded times block without padding.
      const onlyDays = request.dates?.length ? new Set(request.dates) : null;
      const excluded = (request.excludedTimes ?? []).map((time): [number, number] => [Date.parse(time.start), Date.parse(time.end)]);
      if (request.flexibleWindows) {
        const { timeZone, workingWindows, defaultDurationMinutes, driveTimeBufferMinutes } = request.preferences;
        const dayFormat = new Intl.DateTimeFormat("sv-SE", { timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
        const padding = Math.max(request.preferences.meetingBreakMinutes, request.inPerson ? driveTimeBufferMinutes : 0) * 60_000;
        const blocked = [
          ...busy.map(([start, end]) => [start - padding, end + padding]),
          ...holds.map((hold) => [Date.parse(hold.start), Date.parse(hold.end)]),
          ...excluded,
        ].sort(([left], [right]) => left - right);
        const instant = (day: string, time: string) => {
          try { return previewScheduleChoices(`${day}T${time}`, timeZone)[0]?.scheduledAt; }
          catch { return undefined; } // A clock change can skip a boundary.
        };
        const byDay: (typeof candidates)[] = [];
        const first = Date.parse(`${dayFormat.format(start)}T00:00:00Z`);
        const last = Date.parse(`${dayFormat.format(end)}T00:00:00Z`);
        for (let day = first; day <= last; day += 86_400_000) {
          const date = new Date(day);
          const dayKey = date.toISOString().slice(0, 10);
          if ((onlyDays && !onlyDays.has(dayKey)) || fullDays.has(dayKey)) {
            byDay.push([]);
            continue;
          }
          const hours = workingWindows.filter((window) => window.weekday === date.getUTCDay())
            .sort((left, right) => left.start.localeCompare(right.start));
          const merged: { start: string; end: string }[] = [];
          for (const window of hours) {
            const previous = merged.at(-1);
            if (!previous || window.start > previous.end) merged.push({ ...window });
            else if (window.end > previous.end) previous.end = window.end;
          }
          const openings: typeof candidates = [];
          const add = (start: number, end: number) => {
            // Windows start on the quarter hour, as the native search does.
            const from = Math.ceil(start / 900_000) * 900_000;
            const to = Math.floor(end / 60_000) * 60_000;
            if (to - from >= defaultDurationMinutes * 60_000) openings.push({ start: new Date(from).toISOString(), end: new Date(to).toISOString(), status });
          };
          for (const window of merged) {
            const lower = instant(dayKey, window.start);
            const upper = instant(dayKey, window.end);
            if (lower === undefined || upper === undefined) continue;
            let cursor = Math.max(lower, start.getTime(), earliest);
            const limit = Math.min(upper, end.getTime());
            for (const [blockedStart, blockedEnd] of blocked) {
              if (blockedEnd <= cursor) continue;
              if (blockedStart >= limit) break;
              add(cursor, blockedStart);
              cursor = blockedEnd;
            }
            add(cursor, limit);
          }
          byDay.push(openings.slice(0, request.maxPerDay ?? 20));
        }
        for (let rank = 0; rank < Math.max(0, ...byDay.map((day) => day.length)); rank++) {
          candidates.push(...byDay.flatMap((day) => day[rank] ? [day[rank]] : []));
        }
        return { ...coverage, candidates: candidates.slice(0, 20).sort((left, right) => left.start.localeCompare(right.start)) };
      }
      const dayInZone = new Intl.DateTimeFormat("sv-SE", { timeZone: request.preferences.timeZone, year: "numeric", month: "2-digit", day: "2-digit" });
      for (let cursor = new Date(start); cursor < end && candidates.length < 20; cursor.setMinutes(cursor.getMinutes() + request.preferences.slotIncrementMinutes)) {
        if (onlyDays && !onlyDays.has(dayInZone.format(cursor))) continue;
        const weekday = cursor.getDay();
        const minutes = cursor.getHours() * 60 + cursor.getMinutes();
        const clock = (value: string) => {
          const [hour, minute] = value.split(":").map(Number);
          return hour * 60 + minute;
        };
        const fits = request.preferences.workingWindows.some((window) => window.weekday === weekday
          && minutes >= clock(window.start) && minutes + request.preferences.defaultDurationMinutes <= clock(window.end));
        if (!fits || cursor.getTime() <= now || cursor.getTime() < earliest) continue;
        const slotEnd = new Date(cursor.getTime() + request.preferences.defaultDurationMinutes * 60_000);
        if (fullDays.has(dayKeyFormat.format(cursor))) continue;
        const pad = Math.max(request.preferences.meetingBreakMinutes, request.inPerson ? request.preferences.driveTimeBufferMinutes : 0) * 60_000;
        if (busy.some(([busyStart, busyEnd]) => busyStart < slotEnd.getTime() + pad && busyEnd > cursor.getTime() - pad)) continue;
        if (excluded.some(([excludedStart, excludedEnd]) => excludedStart < slotEnd.getTime() && excludedEnd > cursor.getTime())) continue;
        const day = cursor.toDateString();
        if ((perDay.get(day) ?? 0) >= (request.maxPerDay ?? 20)) continue;
        // A per-day search never offers two times that overlap, as the native search does.
        if (request.maxPerDay && candidates.some((kept) => Date.parse(kept.start) < slotEnd.getTime() && Date.parse(kept.end) > cursor.getTime())) continue;
        perDay.set(day, (perDay.get(day) ?? 0) + 1);
        const heldBy = holds
          .filter((hold) => Date.parse(hold.start) < slotEnd.getTime() && Date.parse(hold.end) > cursor.getTime())
          .map((hold) => ({ threadId: hold.threadId ?? null, recipients: hold.recipients }));
        candidates.push({
          start: cursor.toISOString(),
          end: slotEnd.toISOString(),
          status,
          ...(heldBy.length ? { heldBy } : {}),
        });
      }
      return { ...coverage, candidates };
    },
    async meetingAvailability(request) {
      // Demo has no access to other people's calendars: don't invent coverage.
      const ownBusy = demoBusyIntervals(request.preferences.driveTimeBufferMinutes).map(([start, end]) => ({ start: new Date(start).toISOString(), end: new Date(end).toISOString() }));
      const result = await this.findAvailability({ ...request, maxPerDay: 3 });
      const guests = [...new Set(request.attendees.map((email) => email.toLowerCase()))]
        .filter((email) => email !== request.accountId.toLowerCase())
        .map((email) => ({ email, busy: [], checked: false }));
      return { own: { email: request.accountId, busy: ownBusy, checked: result.totalCalendarCount > 0 }, guests,
        candidates: result.candidates.map((candidate) => ({ ...candidate, status: guests.length ? "partiallyChecked" as const : candidate.status })) };
    },
    async checkProposedTimes(request) {
      return Promise.all(request.times.map(async (time) => {
        try {
          if (!time.localStart) throw new Error("Couldn’t tell the date or time; ask the sender in your reply");
          if (!time.durationMinutes) throw new Error("Meeting length needs clarification");
          const choices = previewScheduleChoices(time.localStart, time.timeZone ?? request.assumedTimeZone);
          if (choices.length !== 1) throw new Error("This clock time needs clarification because the clocks change");
          const at = choices[0].scheduledAt;
          if (at <= Date.now()) throw new Error("This proposed time has passed");
          const start = new Date(at).toISOString();
          const end = new Date(at + time.durationMinutes * 60_000).toISOString();
          const clock = new Intl.DateTimeFormat("en-GB", { timeZone: request.preferences.timeZone, hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
          const weekday = (instant: number) => ["Sun","Mon","Tue","Wed","Thu","Fri","Sat"].indexOf(new Intl.DateTimeFormat("en-US", { timeZone: request.preferences.timeZone, weekday: "short" }).format(instant));
          let outsideWorkingHours = false;
          for (let instant = at; instant < Date.parse(end); instant += 60_000) {
            const minute = clock.format(instant);
            if (!request.preferences.workingWindows.some((window) => window.weekday === weekday(instant) && window.start <= minute && minute < window.end)) { outsideWorkingHours = true; break; }
          }
          return { start, end, outsideWorkingHours, issue: null, check: await this.checkProposedTime({ start, end, timeZone: request.preferences.timeZone, driveTimeBufferMinutes: request.preferences.driveTimeBufferMinutes }) };
        } catch (reason) {
          return { start: null, end: null, outsideWorkingHours: false, check: null, issue: reason instanceof Error ? reason.message : String(reason) };
        }
      }));
    },
    async checkProposedTime(request: { start: string; end: string; timeZone: string; driveTimeBufferMinutes?: number }): Promise<ProposedTimeCheck> {
      const total = calendarOptions.filter((option) => !isHolidayCalendar(option.id) && (option.availabilitySelected ?? option.primary)).length;
      const start = Date.parse(request.start);
      const end = Date.parse(request.end);
      const conflicts = demoBusyIntervals(request.driveTimeBufferMinutes)
        .filter(([busyStart, busyEnd]) => busyStart < end && busyEnd > start)
        .map(([busyStart, busyEnd]) => ({ start: new Date(busyStart).toISOString(), end: new Date(busyEnd).toISOString() }));
      return {
        status: conflicts.length > 0 ? "conflicting" : total > 0 ? "free" : "unverified",
        conflicts,
        checkedCalendarCount: total,
        totalCalendarCount: total,
        uncheckedCalendars: [],
        errors: [],
      };
    },
    ...createDemoInboxAgents(() => ({ accounts, threads, tasks, messagesFor })),
    async listTasks(accountId, status) {
      return structuredClone(tasks
        .filter((task) => !accountId || accountId === "all" || task.accountId === accountId)
        .filter((task) => !status || task.status === status)
        .sort((left, right) => (left.dueValue ?? "9999").localeCompare(right.dueValue ?? "9999")));
    },
    async getTask(id) {
      return structuredClone(tasks.find((task) => task.id === id) ?? null);
    },
    async createTask(request: CreateTaskRequest, { completed } = { completed: false }) {
      const thread = request.threadId
        ? threads.find((candidate) => candidate.id === request.threadId)
        : null;
      if (request.threadId && !thread) throw new Error("Source thread not found");
      if (!request.title.trim()) throw new Error("Task title is required");
      ensureGoalLink(request.accountId, request.goalId);
      if (completed) {
        if (!thread || thread.accountId !== request.accountId || !messagesFor(thread).some((message) => message.id === request.sourceMessageId)) {
          throw new Error("Source message not found");
        }
        const existing = tasks.find((task) => task.threadId === thread.id && task.sourceMessageId === request.sourceMessageId && task.status === "completed");
        if (existing) return structuredClone(existing);
      }
      const now = new Date().toISOString();
      const task: ThreadTask = {
        id: `demo-task-${crypto.randomUUID()}`,
        accountId: request.accountId,
        threadId: request.threadId,
        sourceMessageId: request.sourceMessageId ?? null,
        subjectSnapshot: request.subjectSnapshot,
        title: completed ? Array.from(request.title.trim()).slice(0, 240).join("").trimEnd() : request.title.trim(),
        notes: request.notes?.trim() || null,
        kind: request.kind,
        dueKind: request.dueKind ?? "none",
        dueValue: request.dueValue ?? null,
        timeZone: request.timeZone ?? null,
        repeatIntervalDays: request.repeatIntervalDays ?? null,
        status: completed ? "completed" : "open",
        completionSource: completed ? "user" : null,
        evidenceText: request.evidenceText ?? null,
        waitAfter: thread?.lastReceivedAt ?? null,
        createdAt: now,
        updatedAt: now,
        completedAt: completed ? now : null,
        goalId: request.goalId ?? null,
      };
      tasks = [...tasks, task];
      return structuredClone(task);
    },
    async updateTask(request: UpdateTaskRequest) {
      const index = tasks.findIndex((task) => task.id === request.id);
      if (index === -1) throw new Error("Task not found");
      const current = tasks[index];
      if (request.goalId !== undefined) ensureGoalLink(current.accountId, request.goalId);
      const next: ThreadTask = {
        ...current,
        title: request.title?.trim() || current.title,
        notes: request.notes === undefined ? current.notes : request.notes?.trim() || null,
        kind: request.kind ?? current.kind,
        dueKind: request.dueKind ?? current.dueKind,
        dueValue: request.dueValue === undefined ? current.dueValue : request.dueValue,
        timeZone: request.timeZone === undefined ? current.timeZone : request.timeZone,
        repeatIntervalDays: request.repeatIntervalDays === undefined ? current.repeatIntervalDays : request.repeatIntervalDays,
        goalId: request.goalId === undefined ? current.goalId ?? null : request.goalId,
        updatedAt: new Date().toISOString(),
      };
      tasks = tasks.map((task, candidateIndex) => candidateIndex === index ? next : task);
      return structuredClone(next);
    },
    async setTaskStatus(id, status, source = "user") {
      const current = tasks.find((task) => task.id === id);
      if (!current) throw new Error("Task not found");
      const next = {
        ...current,
        status,
        completionSource: isActiveTaskStatus(status) ? null : source,
        completedAt: status === "completed" ? new Date().toISOString() : null,
        updatedAt: new Date().toISOString(),
        // Another column leaves the task unplaced at the top of it.
        boardRank: status === current.status ? current.boardRank ?? null : null,
      } satisfies ThreadTask;
      tasks = tasks.map((task) => task.id === id ? next : task);
      return structuredClone(next);
    },
    async placeTaskOnBoard(id, status, orderedIds) {
      if (!isActiveTaskStatus(status)) throw new Error("A task can only be placed in To Do or In Progress");
      if (new Set(orderedIds).size !== orderedIds.length) throw new Error("A task board order lists a task more than once");
      if (!orderedIds.includes(id)) throw new Error("A task board order must include the task being placed");
      const moved = tasks.find((task) => task.id === id);
      if (!moved) throw new Error("Task not found");
      const column = orderedIds
        .map((listed) => tasks.find((task) => task.id === listed))
        .filter((task): task is ThreadTask => task !== undefined && (task.id === id || task.status === status));
      const ranks = planBoardRanks(column, id);
      const now = new Date().toISOString();
      const moves = moved.status !== status;
      const changed = new Map<string, ThreadTask>();
      for (const task of column) {
        const rank = ranks.get(task.id);
        if (task.id === id && moves) {
          changed.set(id, {
            ...task,
            status,
            completionSource: null,
            completedAt: null,
            completedByEmail: null,
            boardRank: rank ?? task.boardRank ?? null,
            updatedAt: now,
          });
        } else if (rank !== undefined) {
          changed.set(task.id, { ...task, boardRank: rank, updatedAt: now });
        }
      }
      tasks = tasks.map((task) => changed.get(task.id) ?? task);
      return structuredClone(column
        .filter((task) => task.id === id || changed.has(task.id))
        .map((task) => changed.get(task.id) ?? task));
    },
    async findCompletedMessage(record) {
      const message = record.messageId ? findMessage(record.messageId) : undefined;
      const thread = message ? threads.find((candidate) => candidate.id === message.threadId) : undefined;
      return message && thread && thread.accountId === record.accountId ? { threadId: thread.id, messageId: message.id } : null;
    },
    async suggestTaskForOutbox() { return null; },
    async linkTaskToOutbox() { throw new Error("That message wasn't sent"); },
    async recordFollowUp(id) {
      const current = tasks.find((task) => task.id === id);
      if (!current) throw new Error("Task not found");
      if (!isActiveTaskStatus(current.status) || current.kind !== "follow_up" || !current.repeatIntervalDays) {
        throw new Error("Only active repeating follow-up tasks can be recorded");
      }
      const nextDue = current.dueValue ? new Date(current.dueValue) : new Date();
      if (current.dueKind === "date") {
        const [year, month, day] = (current.dueValue ?? "").split("-").map(Number);
        nextDue.setFullYear(year, month - 1, day);
        nextDue.setHours(12, 0, 0, 0);
      }
      nextDue.setDate(nextDue.getDate() + current.repeatIntervalDays);
      const next = {
        ...current,
        dueValue: current.dueKind === "date"
          ? nextDue.toISOString().slice(0, 10)
          : nextDue.toISOString(),
        updatedAt: new Date().toISOString(),
      } satisfies ThreadTask;
      tasks = tasks.map((task) => task.id === id ? next : task);
      return structuredClone(next);
    },
    async reconcileTasks() {
      return 0;
    },
    async listGoals(accountId) {
      return structuredClone(goals.filter((goal) => !accountId || accountId === "all" || goal.accountId === accountId));
    },
    async createGoal(request: CreateGoalRequest) {
      const now = new Date().toISOString();
      const goal: Goal = {
        id: `demo-goal-${crypto.randomUUID()}`,
        accountId: request.accountId,
        title: request.title.trim(),
        notes: request.notes?.trim() || null,
        horizon: request.horizon,
        period: request.period,
        status: "active",
        parentGoalId: request.parentGoalId ?? null,
        createdAt: now,
        updatedAt: now,
        closedAt: null,
      };
      validateGoal(goal);
      goals = [...goals, goal];
      return structuredClone(goal);
    },
    async updateGoal(request: UpdateGoalRequest) {
      const current = goals.find((goal) => goal.id === request.id);
      if (!current) throw new Error("Goal not found");
      const status = request.status ?? current.status;
      const next: Goal = {
        ...current,
        title: request.title?.trim() ?? current.title,
        notes: request.notes === undefined ? current.notes : request.notes?.trim() || null,
        horizon: request.horizon ?? current.horizon,
        period: request.period ?? current.period,
        status,
        parentGoalId: request.parentGoalId === undefined ? current.parentGoalId : request.parentGoalId,
        closedAt: status === "active" ? null : status === current.status ? current.closedAt : new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      };
      validateGoal(next);
      goals = goals.map((goal) => goal.id === next.id ? next : goal);
      return structuredClone(next);
    },
    async deleteGoal(id) {
      const now = new Date().toISOString();
      goals = goals.filter((goal) => goal.id !== id)
        .map((goal) => goal.parentGoalId === id ? { ...goal, parentGoalId: null, updatedAt: now } : goal);
      tasks = tasks.map((task) => task.goalId === id ? { ...task, goalId: null, updatedAt: now } : task);
    },
    async listLabels() {
      return structuredClone(labels);
    },
    async createLabel(name, _accountId, folder) {
      const normalized = name.trim();
      if (!normalized) throw new Error("Label name is required");
      const label: Label = {
        id: `demo-${crypto.randomUUID()}`,
        name: normalized,
        kind: folder ? "folder" : "user",
        color: null,
      };
      labels = [...labels, label];
      return structuredClone(label);
    },
    async updateLabel(id, name) {
      const label = labels.find((candidate) => candidate.id === id);
      if (!label) throw new Error("Label not found");
      label.name = name.trim();
      return structuredClone(label);
    },
    async deleteLabel(id) {
      labels = labels.filter((label) => label.id !== id || label.kind === "system");
      threads = threads.map((thread) => ({
        ...thread,
        labels: thread.labels.filter((labelId) => labelId !== id),
      }));
    },
    async listSplitInboxes() {
      return structuredClone(splitInboxes);
    },
    async createSplitInbox(name, matchKind, matchValue, accountId) {
      const normalizedName = name.trim();
      const normalizedValue = matchValue.trim();
      if (!normalizedName) throw new Error("Split inbox name cannot be empty");
      if (!normalizedValue) throw new Error("Split inbox match value cannot be empty");
      const splitInbox: SplitInbox = {
        id: `demo-${crypto.randomUUID()}`,
        name: normalizedName,
        matchKind,
        matchValue: matchKind === "label" ? normalizedValue : normalizedValue.toLocaleLowerCase(),
        sortOrder: splitInboxes.length,
        createdAt: new Date().toISOString(),
        accountId,
      };
      splitInboxes = [...splitInboxes, splitInbox];
      return structuredClone(splitInbox);
    },
    async updateSplitInbox(id, name) {
      const splitInbox = splitInboxes.find((candidate) => candidate.id === id);
      if (!splitInbox) throw new Error("Split inbox not found");
      const normalizedName = name.trim();
      if (!normalizedName) throw new Error("Split inbox name cannot be empty");
      splitInbox.name = normalizedName;
      return structuredClone(splitInbox);
    },
    async relinkSplitInboxLabel(id, labelId) {
      const splitInbox = splitInboxes.find((item) => item.id === id);
      if (splitInbox?.matchKind !== "label" ||
          !labels.some((label) => label.id === labelId && label.kind === "user")) {
        throw new Error("Choose an available label from this Split Inbox’s account.");
      }
      splitInbox.matchValue = labelId;
      return structuredClone(splitInbox);
    },
    async deleteSplitInbox(id) {
      splitInboxes = splitInboxes.filter((candidate) => candidate.id !== id);
    },
    async reorderSplitInboxes(ids) {
      splitInboxes = ids
        .map((id, index) => {
          const splitInbox = splitInboxes.find((candidate) => candidate.id === id);
          return splitInbox ? { ...splitInbox, sortOrder: index } : null;
        })
        .filter((splitInbox): splitInbox is SplitInbox => splitInbox !== null);
    },
    async listSplitInboxPage(splitInboxId, offset, limit): Promise<ThreadPage> {
      const items = visibleSplitInbox(splitInboxId);
      return { threads: structuredClone(items.slice(offset, offset + limit)), hasMore: offset + limit < items.length };
    },
    async recordingSettings() {
      return { ...recordingSettings };
    },
    async setRecordingSettings(settings) {
      recordingSettings = { ...DEFAULT_RECORDING_SETTINGS, ...settings };
    },
    ...demoSignatureClient,
    ...createDemoRecordings({
      chosenModel: () => recordingSettings.transcriptionModel,
      usingSpeechAnalyzer: () => recordingSettings.transcriptionEngine !== "whisper" && false,
      seed: import.meta.env.VITE_DEMO_DATASET === "showcase" ? [{ version: 1, kind: "event", id: "one-on-one-prev", account: SHOWCASE_WORK_ACCOUNT, calendar: SHOWCASE_WORK_ACCOUNT, series: "series-one-on-one" }] : [],
    }),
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
    async listSnippets() {
      return structuredClone(snippets);
    },
    async createSnippet(name, body) {
      const normalizedName = name.trim();
      const normalizedBody = body.trim();
      if (!normalizedName) throw new Error("Snippet name cannot be empty");
      if (!normalizedBody) throw new Error("Snippet body cannot be empty");
      const snippet: Snippet = {
        id: `demo-${crypto.randomUUID()}`,
        name: normalizedName,
        body: normalizedBody,
        createdAt: new Date().toISOString(),
      };
      snippets = [...snippets, snippet];
      return structuredClone(snippet);
    },
    async updateSnippet(id, name, body) {
      const snippet = snippets.find((candidate) => candidate.id === id);
      if (!snippet) throw new Error("Snippet not found");
      const normalizedName = name.trim();
      const normalizedBody = body.trim();
      if (!normalizedName) throw new Error("Snippet name cannot be empty");
      if (!normalizedBody) throw new Error("Snippet body cannot be empty");
      snippet.name = normalizedName;
      snippet.body = normalizedBody;
      return structuredClone(snippet);
    },
    async deleteSnippet(id) {
      snippets = snippets.filter((candidate) => candidate.id !== id);
    },
  };

  return client;
}

const NO_KEEP_IN_TOUCH: KeepInTouch = { intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null };

export type DemoSharingClient = {
  status(): Promise<SharingStatus>;
  shareAttachment(messageId: string, attachmentId: string): Promise<SharedLink>;
  reissueShareLink(id: string, days: number | null): Promise<SharedLink>;
  stopSharing(id: string): Promise<void>;
  listSharedLinks(): Promise<SharedLinkSummary[]>;
};

type DemoSharedLinkRow = SharedLinkSummary & { messageId: string; attachmentId: string };

const DEMO_DAY_MS = 86_400_000;

/**
 * In-memory share links for the browser preview and frontend tests,
 * mirroring the native contract: a second share of a stored copy issues
 * a new link without "uploading" again, reissue refuses stopped and
 * expired copies, and stopping is safe to retry.
 */
export function createDemoSharingClient(
  findAttachment: (messageId: string, attachmentId: string) => { filename: string; size: number } | undefined,
): DemoSharingClient {
  let rows: DemoSharedLinkRow[] = [];
  let nextId = 1;
  const linkFor = (row: DemoSharedLinkRow, seconds: number, linkExpiresAt: string): SharedLink => ({
    id: row.id,
    filename: row.filename,
    size: row.size,
    url: `https://demo.threestrands.local/shared/${row.id}?expires=${seconds}`,
    linkExpiresAt,
    storedUntil: row.storedUntil,
  });
  const findRow = (id: string) => rows.find((row) => row.id === id);
  return {
    async status() {
      return { state: "ready", message: null };
    },
    async shareAttachment(messageId, attachmentId) {
      const found = findAttachment(messageId, attachmentId);
      if (!found) throw new Error("Attachment not found");
      const reason = shareBlockReason(found.filename);
      if (reason) throw new Error(reason);
      const now = Date.now();
      const linkExpiresAt = new Date(now + 3 * DEMO_DAY_MS).toISOString();
      const existing = rows.find((row) => !row.deletedAt && row.messageId === messageId && row.attachmentId === attachmentId && Date.parse(row.storedUntil) > now);
      if (existing) {
        if (Date.parse(linkExpiresAt) > Date.parse(existing.storedUntil)) existing.storedUntil = linkExpiresAt;
        return linkFor(existing, 3 * 86_400, linkExpiresAt);
      }
      const row: DemoSharedLinkRow = {
        id: `demo-share-${nextId++}`,
        filename: found.filename,
        size: found.size,
        createdAt: new Date(now).toISOString(),
        storedUntil: linkExpiresAt,
        deletedAt: null,
        messageId,
        attachmentId,
      };
      rows = [...rows, row];
      return linkFor(row, 3 * 86_400, linkExpiresAt);
    },
    async reissueShareLink(id, days) {
      if (days !== null && days !== 1 && days !== 3 && days !== 7) {
        throw new Error("Choose a link lifetime of 1, 3, or 7 days.");
      }
      const row = findRow(id);
      if (!row) throw new Error("That shared link no longer exists.");
      if (row.deletedAt) {
        throw new Error("This copy has been stopped, so it no longer has a share link. Share the file again to create a new one.");
      }
      const now = Date.now();
      if (Date.parse(row.storedUntil) <= now) throw new Error("This shared link has expired.");
      const seconds = days === null ? Math.round((Date.parse(row.storedUntil) - now) / 1000) : days * 86_400;
      const linkExpiresAt = days === null ? row.storedUntil : new Date(now + seconds * 1000).toISOString();
      if (days !== null && Date.parse(linkExpiresAt) > Date.parse(row.storedUntil)) row.storedUntil = linkExpiresAt;
      return linkFor(row, seconds, linkExpiresAt);
    },
    async stopSharing(id) {
      const row = findRow(id);
      if (!row || row.deletedAt) return;
      row.deletedAt = new Date().toISOString();
    },
    async listSharedLinks() {
      const cutoff = Date.now() - 30 * DEMO_DAY_MS;
      return rows
        .filter((row) => !row.deletedAt || Date.parse(row.deletedAt) > cutoff)
        .sort((a, b) => b.createdAt.localeCompare(a.createdAt))
        .map(({ messageId: _messageId, attachmentId: _attachmentId, ...summary }) => summary);
    },
  };
}

/** The demo sharing client behind `attachmentSharingClient` in the browser
 * preview. Attachments are looked up in the same datasets the demo mail
 * client seeds from, by the message ids those datasets derive. */
export const demoSharingClient: DemoSharingClient = createDemoSharingClient((messageId, attachmentId) => {
  const datasets = import.meta.env.VITE_DEMO_DATASET === "showcase"
    ? [buildShowcaseDataset()]
    : [defaultDemoDataset()];
  for (const dataset of datasets) {
    for (const [threadId, seeds] of Object.entries(dataset.messages)) {
      const index = seeds.findIndex((_seed, position) => (position === 0 ? `${threadId}-message` : `${threadId}-message-${position + 1}`) === messageId);
      if (index < 0) continue;
      const attachment = seeds[index].attachments?.find((candidate) => candidate.id === attachmentId);
      return attachment ? { filename: attachment.filename, size: attachment.size } : undefined;
    }
  }
  return undefined;
});

/**
 * `VITE_DEMO_DATASET=showcase` swaps in the marketing dataset. Vite inlines
 * the variable at build time, so a normal build drops the showcase module.
 */
export const demoClient = /* @__PURE__ */ createDemoClient(
  import.meta.env.VITE_DEMO_DATASET === "showcase" ? buildShowcaseDataset() : defaultDemoDataset(),
);

const validDemoBirthday = (value: string) => {
  const match = /^(?:(\d{4})-)?(\d{2})-(\d{2})$/.exec(value.trim());
  if (!match) return false;
  const date = new Date(Number(match[1] ?? 2000), Number(match[2]) - 1, Number(match[3]));
  return date.getMonth() === Number(match[2]) - 1 && date.getDate() === Number(match[3]);
};

/** Mirrors `keep_in_touch_due_at` in `src-tauri/src/db/contacts.rs`. */
function withKeepInTouchDue(profile: ContactProfile): ContactProfile {
  const { intervalDays, startedAt, snoozedUntil, snoozedAt, lastTouchAt } = profile.keepInTouch;
  if (intervalDays === null) return { ...profile, keepInTouchDueAt: null };
  const touches = [profile.lastInteractedAt, lastTouchAt].flatMap((value) => value ? [Date.parse(value)] : []).filter(Number.isFinite);
  const lastTouch = touches.length ? Math.max(...touches) : null;
  if (snoozedUntil && !(lastTouch !== null && snoozedAt && lastTouch > Date.parse(snoozedAt))) return { ...profile, keepInTouchDueAt: snoozedUntil };
  const base = lastTouch ?? (startedAt ? Date.parse(startedAt) : null);
  return { ...profile, keepInTouchDueAt: base === null ? null : new Date(base + intervalDays * 86_400_000).toISOString() };
}
