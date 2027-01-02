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
import type { GoogleOAuthClientSummary, MicrosoftOAuthClientSummary, SigningPreference, TaskAttachment, ThreadDetail } from "../domain";

/** One simulated signable certificate for the browser preview. */
function demoSigningCandidate(address: string) {
  const normalized = address.trim().toLowerCase();
  let hash = 0;
  for (let index = 0; index < normalized.length; index += 1) {
    hash = (hash * 31 + normalized.charCodeAt(index)) >>> 0;
  }
  let fingerprint = "";
  let state = hash || 1;
  while (fingerprint.length < 64) {
    state = (state * 1664525 + 1013904223) >>> 0;
    fingerprint += state.toString(16).padStart(8, "0");
  }
  const now = Date.now();
  const day = 24 * 60 * 60 * 1000;
  return {
    fingerprint: fingerprint.slice(0, 64),
    subject: `emailAddress=${normalized}`,
    issuer: "CN=Demo Signing CA",
    notBefore: new Date(now - 30 * day).toISOString(),
    notAfter: new Date(now + 365 * day).toISOString(),
    keyKind: "rsa" as const,
  };
}

export { DEMO_ACCOUNT_ID };
export { createDemoSharingClient, demoSharingClient } from "./demoSharing";

/** Builds an in-memory browser-preview client that starts from its own copy of `dataset`. */
export function createDemoClient(dataset: DemoDataset): MailClient {
  const seed = structuredClone(dataset);
  let accounts = seed.accounts;
  let calendarAccounts = seed.calendarAccounts;
  let googleOAuthClients: GoogleOAuthClientSummary[] = [];
  let microsoftOAuthClients: MicrosoftOAuthClientSummary[] = [];
  let calendarOptions = seed.calendarOptions;
  let labels = seed.labels;
  let splitInboxes = seed.splitInboxes;
  let tasks = seed.tasks;
  let goals = seed.goals ?? [];
  let taskAttachments: TaskAttachment[] = [];
  const scheduleEvents = seed.scheduleEvents;
  const signingPreferences = new Map<string, SigningPreference>();
  const signingPreferenceKey = (account: string, address: string) =>
    `${account}\n${address.trim().toLowerCase()}`;

  const mail = createDemoMail(seed, {
    accounts: () => accounts,
    tasks: () => tasks,
    splitInboxes: () => splitInboxes,
    listOpenPromises: (accountId) => client.listOpenPromises(accountId),
  });
  const { threads, setThreads, messagesFor, findMessage } = mail;

  function threadForMessage(messageId: string): Promise<ThreadDetail> {
    const message = findMessage(messageId);
    if (!message) return Promise.reject(new Error("Message not found"));
    return client.getThread(message.threadId);
  }

  const connectedEvents = () => scheduleEvents.filter((event) => calendarAccounts.some((account) => account.email === event.accountId && account.status === "connected"));
  const listContactProfiles = () => client.listContactProfiles("", 5000);
  const demoNotes = createDemoNotes({ threads, tasks: () => tasks, contacts: listContactProfiles, events: connectedEvents }, seed.notes);
  const demoAi = createDemoAi({
    threads,
    setThreads,
    aiFixtures: seed.aiFixtures,
    getThread: (id) => client.getThread(id),
    threadForMessage,
    listDrafts: () => client.listDrafts(),
  });
  const demoContacts = createDemoContacts({
    threads,
    messagesFor,
    findMessage,
    accounts: () => accounts,
    getThread: (id) => client.getThread(id),
    getContactProfile: (id) => client.getContactProfile(id),
    addContactGroupMembers: (...args) => client.addContactGroupMembers(...args),
    listContactGroups: () => client.listContactGroups(),
    saveContactProfile: (request) => client.saveContactProfile(request),
    mutateThreads: (mutations) => client.mutateThreads(mutations),
    listTasks: () => client.listTasks(),
    listAccounts: () => client.listAccounts(),
  }, { contacts: seed.contacts, contactProfiles: seed.contactProfiles, contactGroups: seed.contactGroups });
  const demoTasks = createDemoTasks({
    threads,
    messagesFor,
    findMessage,
    tasks: () => tasks,
    setTasks: (next) => { tasks = next; },
    goals: () => goals,
    setGoals: (next) => { goals = next; },
    taskAttachments: () => taskAttachments,
    setTaskAttachments: (next) => { taskAttachments = next; },
  });
  const demoLabels = createDemoLabels({
    labels: () => labels,
    setLabels: (next) => { labels = next; },
    splitInboxes: () => splitInboxes,
    setSplitInboxes: (next) => { splitInboxes = next; },
    threads,
    setThreads,
  });
  const demoSnippets = createDemoSnippets(seed.snippets);
  const client: MailClient = {
    ...demoCorrespondence(threadForMessage, () => accounts[0]?.email ?? DEMO_ACCOUNT_ID, (account) => seed.sendingIdentities?.[account] ?? [{ address: account }]),
    ...mail.client,
    ...demoAi,
    ...demoContacts,
    ...createDemoAccounts({
      accounts: () => accounts,
      setAccounts: (next) => { accounts = next; },
      calendarAccounts: () => calendarAccounts,
      googleOAuthClients: () => googleOAuthClients,
      setGoogleOAuthClients: (next) => { googleOAuthClients = next; },
      microsoftOAuthClients: () => microsoftOAuthClients,
      setMicrosoftOAuthClients: (next) => { microsoftOAuthClients = next; },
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
      microsoftOAuthClients: () => microsoftOAuthClients,
      connectedEvents,
      findMessage,
      listContactProfiles,
    }),
    ...createDemoSystemSettings(),
    ...createDemoInboxAgents(() => ({ accounts, threads: threads(), tasks, messagesFor })),
    ...demoTasks,
    ...demoLabels,
    ...demoSignatureClient,
    ...createDemoRecordingClient(
      import.meta.env.VITE_DEMO_DATASET === "showcase"
        ? [{ version: 1, kind: "event", id: "one-on-one-prev", account: SHOWCASE_WORK_ACCOUNT, calendar: SHOWCASE_WORK_ACCOUNT, series: "series-one-on-one" }]
        : [],
    ),
    ...demoNotes,
    ...createDemoPlans({
      tasks: () => tasks,
      goals: () => goals,
      contacts: listContactProfiles,
      notes: demoNotes,
      threads,
      latestMessageId: (id) => {
        const thread = threads().find((candidate) => candidate.id === id);
        return thread ? messagesFor(thread).at(-1)?.id ?? null : null;
      },
      events: connectedEvents,
      promises: (accountId) => client.listOpenPromises(accountId),
    }),
    ...createDemoMeetings({
      events: connectedEvents,
      threads,
      tasks: () => tasks,
      mailAccounts: () => accounts.map((account) => account.email),
      ownAddresses: () => [...accounts.map((account) => account.email), ...calendarAccounts.map((account) => account.email)],
      threadForMessage: (id) => findMessage(id)?.threadId ?? null,
      addTask: (task) => { tasks = [...tasks, task]; },
      updateTask: (next) => { tasks = tasks.map((task) => task.id === next.id ? next : task); },
      notes: demoNotes,
    }),
    ...demoSnippets,
    // The demo has no OS key store, so it offers one simulated signing
    // certificate per address (like its simulated delivery), with
    // preferences kept in memory like the rest of the demo state.
    signingIdentities: (address) => Promise.resolve({ storeAvailable: true, managesIdentities: false, candidates: [demoSigningCandidate(address)] }),
    // The demo imitates an OS store, so it never manages identities
    // itself: importing or removing a file is unavailable here.
    chooseSigningIdentityFile: () => Promise.reject(new Error("Importing a signing certificate isn't available in the demo.")),
    importSigningIdentity: () => Promise.reject(new Error("Importing a signing certificate isn't available in the demo.")),
    removeSigningIdentity: () => Promise.reject(new Error("Removing a signing certificate isn't available in the demo.")),
    getSigningPreferences: (account, address) =>
      Promise.resolve(
        signingPreferences.get(signingPreferenceKey(account, address)) ?? {
          accountId: account,
          address: address.trim().toLowerCase(),
          signByDefault: false,
          certificateFingerprint: null,
        },
      ),
    setSigningPreferences: (account, address, signByDefault, certificateFingerprint) => {
      const preference: SigningPreference = {
        accountId: account,
        address: address.trim().toLowerCase(),
        signByDefault,
        certificateFingerprint,
      };
      signingPreferences.set(signingPreferenceKey(account, address), preference);
      return Promise.resolve(preference);
    },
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
