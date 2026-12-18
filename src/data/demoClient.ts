import { filterThreadsByMessageFilters, type MessageFilterKind } from "../messageFilters";
import { createDemoInboxAgents } from "./demoInboxAgents";
import { previewScheduleChoices } from "../scheduleTimes";
import { earliestMeetingSuggestion } from "../scheduling";
import { isHolidayCalendar } from "../calendarAvailability";
import type { FindAvailabilityRequest, RecordingSettings } from "../domain";
import type { CreatedScheduleEvent } from "../domain";
import { demoSignatureClient } from "./demoSignatures";
import { createDemoRecordings } from "./demoRecordings";
import { createDemoNotes } from "./demoNotes";
import { createDemoMeetings } from "./demoMeetings";
import { createDemoPlans } from "./demoPlans";
import { createDemoMail } from "./demoMail";
import { createDemoAi } from "./demoAi";
import { createDemoContacts } from "./demoContacts";
import { createDemoTasks } from "./demoTasks";
import { createDemoLabels } from "./demoLabels";
import { createDemoSnippets } from "./demoSnippets";
import { demoActiveHolds, demoCorrespondence, demoReleaseHolds } from "./demoCorrespondence";
import { shareBlockReason } from "../attachmentRisk";
import type { DemoSharingClient, MailClient, SharedLink, SharedLinkSummary } from "./clientTypes";
import { DEMO_ACCOUNT_ID, defaultDemoDataset, type DemoDataset } from "./demoDataset";
import { buildShowcaseDataset, SHOWCASE_WORK_ACCOUNT } from "./showcaseDataset";
import { parseAddress } from "../emailAddress";
import type {
  Account,
  GoogleOAuthClientSummary,
  ParsedGoogleOAuthFile,
  OrganizationSummary,
  OrgSubscriptionSummary,
  ManagedOrgChannelSummary,
  AvailabilityResult,
  CalendarAccount,
  ImapMailboxMapping,
  ImapSendingOptions,
  ImapCertificateChanges,
  ImapConnectionSettings,
  SendingIdentity,
  Message,
  ScheduleEvent,
  SplitInbox,
  SyncStatus,
  Thread,
  ThreadDetail,
  ProposedTimeCheck,
  ThreadPage,
  ThreadMutation,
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
  let labels = seed.labels;
  let splitInboxes = seed.splitInboxes;
  let tasks = seed.tasks;
  let goals = seed.goals ?? [];
  const snoozes = new Map<string, import("../domain").ConversationSnooze>();
  let recordingSettings: RecordingSettings = { ...DEFAULT_RECORDING_SETTINGS };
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
    ...demoTasks,
    ...demoLabels,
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
    ...demoSnippets,
  };

  return client;
}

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

