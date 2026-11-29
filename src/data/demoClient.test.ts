import { afterEach, describe, expect, it, vi } from "vitest";
import { createDemoClient, DEMO_ACCOUNT_ID, demoClient } from "./demoClient";
import { defaultDemoDataset } from "./demoDataset";
import { buildShowcaseDataset, SHOWCASE_WORK_ACCOUNT } from "./showcaseDataset";
import { DEFAULT_AVAILABILITY_PREFERENCES } from "../settings";
import { goalIsStale, goalsToReview } from "../goals";

const OTHER_ACCOUNT_ID = "other@example.com";

describe("demoClient account nicknames", () => {
  it("saves, validates, and clears nicknames independently of sender names", async () => {
    const client = createDemoClient(defaultDemoDataset());
    await client.setAccountDisplayName(DEMO_ACCOUNT_ID, "Sam Rivera");
    await client.setAccountNickname(DEMO_ACCOUNT_ID, "  Work  ");
    expect((await client.listAccounts())[0]).toMatchObject({ nickname: "Work", displayName: "Sam Rivera" });
    await client.setAccountNickname(DEMO_ACCOUNT_ID, "é".repeat(200));
    for (const invalid of ["é".repeat(201), "Work\nPersonal", "Work\u0085Personal"]) {
      await expect(client.setAccountNickname(DEMO_ACCOUNT_ID, invalid)).rejects.toThrow("Account nickname");
    }
    await client.setAccountNickname(DEMO_ACCOUNT_ID, "   ");
    expect((await client.listAccounts())[0]).toMatchObject({ nickname: null, displayName: "Sam Rivera" });
    await expect(client.setAccountNickname(OTHER_ACCOUNT_ID, "Personal")).rejects.toThrow("Account not found");
  });
});

describe("demoClient recording settings", () => {
  it("starts at the native defaults and round-trips a change", async () => {
    const client = createDemoClient(defaultDemoDataset());
    expect(await client.recordingSettings()).toEqual({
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
      cloudTranscriptionDiarize: true,
    });
    const settings = { ...(await client.recordingSettings()), recordMeetings: true, keepAudio: "untilDeleted" as const };
    await client.setRecordingSettings(settings);
    expect(await client.recordingSettings()).toEqual(settings);
    expect(await createDemoClient(defaultDemoDataset()).recordingSettings()).toMatchObject({ recordMeetings: false });
  });
});

describe("demoClient meeting recording", () => {
  const eventRef = { version: 1 as const, kind: "event" as const, id: "evt", account: "me@example.com", calendar: "work" };

  it("records, pauses, resumes and stops in memory, then lists the recording under its event", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-11-27T15:00:00Z"));
      const client = createDemoClient(defaultDemoDataset());
      expect(await client.recordingCapabilities()).toEqual({ supported: true, systemAudio: { kind: "available" }, speechAnalyzer: false });
      expect(await client.recordingStatus()).toMatchObject({ state: "idle", recordingId: null });
      const started = await client.startRecording({ eventRef, title: "Weekly Sync" });
      expect(started).toMatchObject({ state: "recording", title: "Weekly Sync", eventRef });
      await expect(client.startRecording({ eventRef: null, title: "Again" })).rejects.toThrow("already in progress");
      vi.setSystemTime(new Date("2026-11-27T15:10:00Z"));
      expect((await client.pauseRecording())).toMatchObject({ state: "paused", elapsedMs: 600_000 });
      vi.setSystemTime(new Date("2026-11-27T15:20:00Z"));
      expect((await client.recordingStatus()).elapsedMs).toBe(600_000);
      expect((await client.resumeRecording()).state).toBe("recording");
      vi.setSystemTime(new Date("2026-11-27T15:25:00Z"));
      expect(await client.stopRecording()).toMatchObject({ state: "idle" });
      const [recording] = await client.listRecordings(eventRef);
      expect(recording).toMatchObject({ title: "Weekly Sync", state: "recorded", durationMs: 900_000 });
      expect(await client.listRecordings({ ...eventRef, id: "other" })).toEqual([]);
      expect(await client.recordingsUsage()).toMatchObject({ recordings: 1 });
    } finally {
      vi.useRealTimers();
    }
  });

  it("deletes one recording's audio, one recording, then everything", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-11-27T15:00:00Z"));
      const client = createDemoClient(defaultDemoDataset());
      for (const title of ["One", "Two"]) {
        await client.startRecording({ eventRef, title });
        // Each recording starts at a distinct instant, so "newer" is well defined.
        vi.setSystemTime(new Date(Date.now() + 60_000));
        await client.stopRecording();
        vi.setSystemTime(new Date(Date.now() + 60_000));
      }
      const [newer] = await client.listRecordings(eventRef);
      await client.deleteRecordingAudio(newer!.id);
      expect(await client.listRecordings(eventRef)).toHaveLength(2);
      await client.deleteRecording(newer!.id);
      expect(await client.listRecordings(eventRef)).toHaveLength(1);
      await client.deleteAllRecordingAudio();
      expect(await client.recordingsUsage()).toEqual({ recordings: 1, audioBytes: 0 });
      await client.deleteAllRecordings();
      expect(await client.recordingsUsage()).toEqual({ recordings: 0, audioBytes: 0 });
    } finally {
      vi.useRealTimers();
    }
  });

  it("grants the microphone and stops on quit", async () => {
    const client = createDemoClient(defaultDemoDataset());
    expect(await client.requestRecordingPermissions()).toEqual({ microphone: "granted" });
    await client.startRecording({ eventRef: null, title: "Meeting at 3:04 PM" });
    await client.confirmRecordingQuit();
    expect((await client.recordingStatus()).state).toBe("idle");
  });
});

describe("demoClient split inbox exclusion", () => {
  afterEach(async () => {
    const splits = await demoClient.listSplitInboxes();
    await Promise.all(splits.map((split) => demoClient.deleteSplitInbox(split.id)));
  });

  it("keeps starred follow-ups across read, archived, and split views with scoped totals", async () => {
    const dataset = defaultDemoDataset();
    const base = dataset.threads[0]!;
    dataset.threads = [
      { ...base, id: "read", starred: true, unread: false, archived: false, trashed: false, labels: [] },
      { ...base, id: "archived", starred: true, unread: true, archived: true, trashed: false, labels: [] },
      { ...base, id: "spam", starred: true, trashed: false, labels: ["SPAM"] },
      { ...base, id: "trash", starred: true, trashed: true, labels: [] },
      { ...base, id: "plain", starred: false, trashed: false, labels: [] },
    ];
    const client = createDemoClient(dataset);
    const page = await client.listStarredPage(DEMO_ACCOUNT_ID, 0, 1);
    expect(page.threads).toHaveLength(1);
    expect(page.hasMore).toBe(true);
    const next = await client.listStarredPage(DEMO_ACCOUNT_ID, 1, 1);
    expect(next.threads).toHaveLength(1);
    expect(next.hasMore).toBe(false);
    expect(new Set([...page.threads, ...next.threads].map((thread) => thread.id))).toEqual(new Set(["read", "archived"]));
    expect((await client.mailboxUnreadCounts(DEMO_ACCOUNT_ID)).starred).toBe(2);
    expect((await client.mailboxUnreadCounts(OTHER_ACCOUNT_ID)).starred).toBe(0);
    const split = await client.createSplitInbox("Follow-up sender", "pattern", base.participants[0]!, DEMO_ACCOUNT_ID);
    expect((await client.listSplitInboxPage(split.id, 0, 50)).threads.map((thread) => thread.id)).toContain("read");
    expect((await client.listStarredPage(undefined, 0, 50)).threads.map((thread) => thread.id).sort()).toEqual(["archived", "read"]);
  });

  it("pulls a split-matched thread out of the Inbox listing", async () => {
    const before = await demoClient.listThreads();
    expect(before.some((thread) => thread.id === "roadmap")).toBe(true);

    await demoClient.createSplitInbox("Product", "pattern", "product", DEMO_ACCOUNT_ID);

    const after = await demoClient.listThreads();
    expect(after.some((thread) => thread.id === "roadmap")).toBe(false);
    expect(after.some((thread) => thread.id === "welcome")).toBe(true);
  });

  it("keeps split-matched unread mail in Today, which lists all unread", async () => {
    const before = await demoClient.listTodayMail();
    expect(before.threads.every((item) => item.thread.unread && !item.thread.archived && !item.thread.trashed)).toBe(true);
    expect(before.total).toBe(Object.values(await demoClient.listUnreadCounts()).reduce((sum, count) => sum + count, 0));

    await demoClient.createSplitInbox("ThreeStrands", "pattern", "threestrands", DEMO_ACCOUNT_ID);
    const after = await demoClient.listTodayMail();
    expect(after.threads.map((item) => item.thread.id)).toEqual(before.threads.map((item) => item.thread.id));
  });

  it("still surfaces the split-matched thread from its own split inbox page", async () => {
    const split = await demoClient.createSplitInbox("Product", "pattern", "product", DEMO_ACCOUNT_ID);
    const page = await demoClient.listSplitInboxPage(split.id, 0, 10);
    expect(page.threads.map((thread) => thread.id)).toContain("roadmap");
  });

  it("moves a matched unread thread's count from the Inbox bucket into its split", async () => {
    const before = await demoClient.mailboxUnreadCounts();
    expect(before.inbox).toBeGreaterThan(0);
    expect(before.splits).toEqual({});

    // "welcome" (unread, participant "ThreeStrands") is the only seeded thread this rule matches.
    const split = await demoClient.createSplitInbox("ThreeStrands", "pattern", "threestrands", DEMO_ACCOUNT_ID);
    const after = await demoClient.mailboxUnreadCounts();
    expect(after.inbox).toBe(before.inbox - 1);
    expect(after.splits[split.id]).toBe(1);
  });

  it("never excludes or counts a match belonging to a different account", async () => {
    const before = await demoClient.listThreads();
    const beforeCounts = await demoClient.mailboxUnreadCounts();

    // Matches "roadmap" and "welcome" respectively, but the rules are owned
    // by an account with no threads, so neither should have any effect.
    const productSplit = await demoClient.createSplitInbox("Product", "pattern", "product", OTHER_ACCOUNT_ID);
    await demoClient.createSplitInbox("ThreeStrands", "pattern", "threestrands", OTHER_ACCOUNT_ID);

    const after = await demoClient.listThreads();
    expect(after.map((thread) => thread.id)).toEqual(before.map((thread) => thread.id));

    const afterCounts = await demoClient.mailboxUnreadCounts();
    expect(afterCounts.inbox).toBe(beforeCounts.inbox);
    expect(afterCounts.splits[productSplit.id]).toBeUndefined();

    const page = await demoClient.listSplitInboxPage(productSplit.id, 0, 10);
    expect(page.threads).toEqual([]);
  });
});

describe("demoClient default dataset messages", () => {
  it("lists the contact address on recent mail instead of the mailbox address", async () => {
    const dataset = defaultDemoDataset();
    dataset.contacts.push({ email: "hello@threestrands.local", displayName: "ThreeStrands", sentCount: 0, receivedCount: 1, lastInteractedAt: "2026-03-05T16:30:00Z", pinned: false });
    const client = createDemoClient(dataset);
    const timeline = await client.contactTimeline("derived:hello@threestrands.local");
    expect(timeline).toContainEqual(expect.objectContaining({
      threadId: "welcome",
      accountId: DEMO_ACCOUNT_ID,
      contactEmail: "hello@threestrands.local",
    }));
  });

  it("keeps unsubscribe limited to messages that advertise it", async () => {
    const client = createDemoClient(defaultDemoDataset());
    await expect(client.unsubscribe("welcome-message")).resolves.toMatchObject({ method: "oneClick", outcome: "requested" });
    await expect(client.unsubscribe("roadmap-message")).rejects.toThrow("no unsubscribe option");
  });
});

describe("showcase dataset", () => {
  const now = new Date("2026-09-22T17:24:00Z");
  const RESERVED_DOMAIN = /(^|\.)(example|test|invalid)$|^example\.(com|net|org)$/;

  it("initializes the showcase client with reminder defaults on a fresh module import", async () => {
    vi.stubEnv("VITE_DEMO_DATASET", "showcase");
    vi.resetModules();
    try {
      const { demoClient: showcase } = await import("./demoClient");
      const profile = await showcase.getContactProfile("contact:priya@harborlight.example");
      expect(profile).toMatchObject({ keepInTouch: { intervalDays: null }, keepInTouchDueAt: null });
      expect((await showcase.listAccounts()).map((account) => account.email)).toContain(SHOWCASE_WORK_ACCOUNT);
    } finally {
      vi.unstubAllEnvs();
      vi.resetModules();
    }
  });

  it("lists the showcase's fictional promise from its latest sent message, scoped by account", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const [promise] = await client.listOpenPromises(SHOWCASE_WORK_ACCOUNT);
    expect(promise).toMatchObject({
      thread: { id: "interview-notes", accountId: SHOWCASE_WORK_ACCOUNT },
      messageId: "interview-notes-message-2",
      recipients: ["Daniel Kim <daniel@harborlight.example>"],
      excerpt: expect.stringContaining("I'll send over the interview notes"),
    });
    expect(await client.listOpenPromises("maya.chen@example.com")).toEqual([]);
    expect(await createDemoClient(defaultDemoDataset()).listOpenPromises()).toEqual([]);
  });

  it("lists the conversations the user sent in during a range, start inclusive and end exclusive, scoped by account", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const [promise] = await client.listOpenPromises(SHOWCASE_WORK_ACCOUNT);
    const at = Date.parse(promise.sentAt);
    const iso = (offset: number) => new Date(at + offset).toISOString();
    const ids = async (start: number, end: number, account: string | undefined = SHOWCASE_WORK_ACCOUNT) => (await client.listSentBetween(account, iso(start), iso(end))).map((item) => item.thread.id);
    expect(await ids(-1000, 1000)).toContain("interview-notes");
    expect(await ids(0, 1000)).toContain("interview-notes");
    expect(await ids(-1000, 0)).not.toContain("interview-notes");
    expect(await ids(1, 1000)).not.toContain("interview-notes");
    expect(await ids(-1000, 1000, "maya.chen@example.com")).not.toContain("interview-notes");
    const [found] = (await client.listSentBetween(SHOWCASE_WORK_ACCOUNT, iso(-1000), iso(1000))).filter((item) => item.thread.id === "interview-notes");
    expect(found).toMatchObject({ lastSentAt: promise.sentAt, sentCount: 1 });
    expect(found.recipients).toEqual(promise.recipients);
  });

  it("keeps a promise tracked after its task is completed or cancelled", async () => {
    for (const status of ["completed", "cancelled"] as const) {
      const client = createDemoClient(buildShowcaseDataset(now));
      const [promise] = await client.listOpenPromises(SHOWCASE_WORK_ACCOUNT);
      const task = await client.createTask({
        accountId: promise.thread.accountId, threadId: promise.thread.id,
        sourceMessageId: promise.messageId, subjectSnapshot: promise.thread.subject,
        title: promise.excerpt, kind: "action", evidenceText: promise.excerpt,
      });
      expect(await client.listOpenPromises(SHOWCASE_WORK_ACCOUNT)).toEqual([]);
      await client.setTaskStatus(task.id, status);
      expect(await client.listOpenPromises(SHOWCASE_WORK_ACCOUNT)).toEqual([]);
    }
  });

  it("returns bundled raster pictures for showcase image attachments and refuses everything else", async () => {
    const dataset = buildShowcaseDataset(now);
    const client = createDemoClient(dataset);
    const imageAttachments = Object.values(dataset.messages).flat()
      .flatMap((message) => message.attachments ?? [])
      .filter((attachment) => attachment.mimeType.startsWith("image/"));
    expect(imageAttachments.map((attachment) => attachment.id).sort()).toEqual(Object.keys(dataset.attachmentImages ?? {}).sort());
    for (const attachment of imageAttachments) {
      const image = await client.fetchAttachmentImage("any-message", attachment.id);
      expect(image).toMatch(new RegExp(`^data:${attachment.mimeType};base64,`));
    }
    await expect(client.fetchAttachmentImage("any-message", "launch-plan-pdf")).rejects.toThrow("unavailable in browser preview");
    await expect(createDemoClient(defaultDemoDataset()).fetchAttachmentImage("welcome-message", "regional-rollout")).rejects.toThrow("unavailable in browser preview");
  });

  it("provides newsletter history and an overdue contact for the marketing workflows", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(now);
    try {
      const client = createDemoClient(buildShowcaseDataset(now));
      const history = await client.senderHistory("maya.chen@example.com", "issues@weekendreader.example", 10);
      expect(history.inboxThreadIds).toEqual(expect.arrayContaining(["reader", "reader-previous"]));
      const reminders = await client.listKeepInTouch();
      const sofia = reminders.find((profile) => profile.id === "contact:sofia@cedargrove.example");
      expect(sofia?.keepInTouchDueAt).toBeTruthy();
      expect(Date.parse(sofia!.keepInTouchDueAt!)).toBeLessThan(now.getTime());
      const warning = await client.getThread("payment-check");
      expect(warning.thread.archived).toBe(true);
      expect(warning.messages[0].bodyHtml).toContain('href="https://cloudline-payments.example/verify"');
      expect(warning.messages[0].bodyHtml).toContain(">https://cloudline.example/account</a>");
    } finally {
      vi.useRealTimers();
    }
  });

  it("remembers explicit sender feedback and lets the user forget it", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const message = (await client.getThread("welcome")).messages[0];
    const sender = message.sender.match(/<([^>]+)>/)?.[1] ?? message.sender;
    expect((await client.senderFamiliarity(message.id, sender, "")).deliveryPatterns).toEqual([]);
    await client.confirmSenderDelivery(message.id, ["https://portal.example", "https://portal.example/"]);
    const patterns = (await client.senderFamiliarity(message.id, sender.toLocaleLowerCase(), "")).deliveryPatterns!;
    expect(patterns).toHaveLength(1);
    expect(patterns[0]).toMatchObject({ sourceMessageId: message.id, linkOrigins: ["https://portal.example"], authenticated: true });
    await client.forgetSenderDelivery(patterns[0].id);
    expect((await client.senderFamiliarity(message.id, sender, "")).deliveryPatterns).toEqual([]);
  });

  it("only contains addresses and links on reserved domains", () => {
    const serialized = JSON.stringify(buildShowcaseDataset(now));
    const domains = [
      ...[...serialized.matchAll(/[\w.+-]+@([\w-]+(?:\.[\w-]+)+)/g)].map((match) => match[1]!),
      ...[...serialized.matchAll(/https?:\/\/([\w-]+(?:\.[\w-]+)+)/g)].map((match) => match[1]!),
    ];
    expect(domains.length).toBeGreaterThan(20);
    expect(domains.filter((domain) => !RESERVED_DOMAIN.test(domain.toLocaleLowerCase()))).toEqual([]);
  });

  it("links work tasks to current goals that need no review and are not stale", async () => {
    const dataset = buildShowcaseDataset(now);
    const goals = dataset.goals ?? [];
    const goalIds = new Set(goals.map((goal) => goal.id));
    expect(goals.length).toBeGreaterThan(0);
    expect(goals.every((goal) => goal.accountId === SHOWCASE_WORK_ACCOUNT)).toBe(true);
    const linked = (dataset.tasks ?? []).filter((task) => task.goalId);
    expect(linked.length).toBeGreaterThan(0);
    expect(linked.every((task) => task.accountId === SHOWCASE_WORK_ACCOUNT && goalIds.has(task.goalId!))).toBe(true);
    expect(goalsToReview(goals, now)).toEqual([]);
    expect(goals.filter((goal) => goalIsStale(goal, goals, dataset.tasks ?? [], now))).toEqual([]);
    const client = createDemoClient(dataset);
    expect((await client.listGoals(SHOWCASE_WORK_ACCOUNT)).map((goal) => goal.id).sort()).toEqual([...goalIds].sort());
  });

  it("produces reproducible AI fixtures with evidence from the fictional mailbox", async () => {
    const dataset = buildShowcaseDataset(now);
    expect(dataset.aiFixtures).toEqual(buildShowcaseDataset(now).aiFixtures);
    const client = createDemoClient(dataset);
    const tasksBefore = await client.listTasks();
    const brief = await client.briefThread("renewal", "UTC", "openai", "fictional-model", null);
    expect(brief.summary.summary).toContain("pricing for 35 seats");
    expect(brief.analysis.proposals).toHaveLength(1);
    const detail = await client.getThread("renewal");
    for (const proposal of brief.analysis.proposals) {
      const source = detail.messages.find((message) => message.id === proposal.evidence.sourceMessageId);
      expect(source?.bodyText).toContain(proposal.evidence.excerpt);
    }
    expect(detail.thread.summary).toBe(brief.summary.summary);
    expect(await client.listTasks()).toEqual(tasksBefore);
    brief.analysis.proposals[0]!.title = "An edit to the returned copy";
    const again = await client.analyzeThread("renewal", "UTC", "openai", "fictional-model", null);
    expect(again.proposals[0]?.title).toBe("Send Marcus pricing for 35 seats");
  });

  it("keeps a handled suggestion out of saved suggestions until a brief asks again", async () => {
    const dataset = defaultDemoDataset();
    const client = createDemoClient(dataset);
    const thread = dataset.threads[0]!;
    const [suggestion] = (await client.analyzeThread(thread.id, "UTC", "openai", "fictional-model", null)).proposals;

    expect(await client.removeThreadSuggestion(thread.id, "2000-01-01T00:00:00Z", suggestion!)).toBe(false);
    expect(await client.removeThreadSuggestion(thread.id, thread.lastMessageAt, { ...suggestion!, title: "Never saved" })).toBe(false);
    expect(await client.removeThreadSuggestion(thread.id, thread.lastMessageAt, suggestion!)).toBe(true);
    expect((await client.analyzeThread(thread.id, "UTC", "openai", "fictional-model", null)).proposals).toEqual([]);

    // A brief always asks again and replaces what was saved.
    const brief = await client.briefThread(thread.id, "UTC", "openai", "fictional-model", null);
    expect(brief.analysis.proposals).toHaveLength(1);
    expect((await client.analyzeThread(thread.id, "UTC", "openai", "fictional-model", null)).proposals).toHaveLength(1);
  });

  it("shares only selected attachments and returns other-mail sources only for a requested search", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const request = {
      threadId: "launch-plan", question: "What changed in onboarding and how will we roll it out?",
      history: [], searchMailbox: true, includeProposals: false, contactId: null, userTimeZone: "UTC",
      attachments: [{ messageId: "launch-plan-message", attachmentId: "launch-plan-pdf" }],
    };
    const searched = await client.threadChat(request, "openai", "fictional-model", null);
    expect(searched.answer).toContain("EU and APAC following 48 hours later");
    expect(searched.attachments).toEqual([{ ...request.attachments[0], filename: "Q4-launch-plan-v7.pdf", truncated: false }]);
    expect(searched.sources).toHaveLength(1);
    expect(searched.searched).toEqual(searched.sources);
    const source = await client.getThread(searched.sources[0]!.threadId);
    expect(source.thread.subject).toBe(searched.sources[0]?.subject);
    expect(source.messages[0]?.bodyText).toContain("after the first inbox connects");
    const local = await client.threadChat({ ...request, searchMailbox: false, attachments: [] }, "openai", "fictional-model", null);
    expect(local.sources).toEqual([]);
    expect(local.searched).toEqual([]);
    expect(local.attachments).toEqual([]);
    expect(local.answer).not.toContain("asks for the team name");
  });

  it("keeps the default demo's generic AI behavior and opt-in fixtures independent", async () => {
    const dataset = defaultDemoDataset();
    expect(dataset.aiFixtures).toBeUndefined();
    const client = createDemoClient(dataset);
    const thread = dataset.threads[0]!;
    const analysis = await client.analyzeThread(thread.id, "UTC", "openai", "fictional-model", null);
    expect(analysis.proposals[0]?.title).toBe(`Review: ${thread.subject}`);
    const summary = await client.summarizeThread(thread.id, "openai", "fictional-model", null);
    expect(summary.summary).toContain(thread.subject);
    expect(summary.summary).not.toContain("Brightwater");
  });

  it("dates mail relative to now and schedules the current week", () => {
    const dataset = buildShowcaseDataset(now);
    const newest = Math.max(...dataset.threads.map((thread) => Date.parse(thread.lastMessageAt)));
    expect(newest).toBeLessThanOrEqual(now.getTime());
    expect(now.getTime() - newest).toBeLessThan(60 * 60_000);
    const timed = dataset.scheduleEvents.filter((event) => !event.allDay);
    expect(timed.some((event) => new Date(event.start).toDateString() === now.toDateString())).toBe(true);
  });

  it("seeds a week of notes whose every link resolves to showcase data", async () => {
    const dataset = buildShowcaseDataset(now);
    const client = createDemoClient(dataset);
    const notes = await client.listRecentNotes(50);
    expect(notes.map((note) => note.title)).toEqual(["2026-09-22", "Q4 launch", "2026-09-21", "Roadmap sync", "2026-09-18", "1:1 Daniel / Maya"]);
    const kinds = new Set<string>();
    for (const summary of notes) {
      expect((await client.noteLinks(summary.id)).unlinked).toEqual([]);
      for (const { reference } of (await client.noteDocument(summary.id)).links) {
        kinds.add(reference.kind);
        if (reference.kind === "event") expect(await client.resolveNoteEvent(reference)).not.toBeNull();
        if (reference.kind === "contact") expect(await client.resolveNoteContact(reference)).not.toBeNull();
        if (reference.kind === "conversation") expect(await client.resolveNoteConversation(reference)).not.toBeNull();
        if (reference.kind === "task") expect(dataset.tasks.map((task) => task.id)).toContain(reference.id);
      }
    }
    expect([...kinds].sort()).toEqual(["contact", "conversation", "event", "task"]);
    expect(await client.listDailyNoteDates("2026-09-14", "2026-09-27")).toEqual(["2026-09-18", "2026-09-21", "2026-09-22"]);
    // Series links include the daily entry and its dedicated meeting note;
    // Marcus's contact lists the note that mentions him.
    const series = await client.noteBacklinks({ version: 1, kind: "event", id: "series-one-on-one", account: SHOWCASE_WORK_ACCOUNT, calendar: SHOWCASE_WORK_ACCOUNT });
    expect(series.map((row) => row.title).sort()).toEqual(["1:1 Daniel / Maya", "2026-09-18"]);
    const marcus = await client.noteBacklinks({ version: 1, kind: "contact", id: "marcus@brightwater.example" });
    expect(marcus.map((row) => row.title)).toEqual(["2026-09-21"]);
    expect((await client.listNoteTasks()).map((task) => task.title).sort()).toEqual(["Draft the onboarding v3 release notes", expect.stringMatching(/^Share the EU rollout plan with Daniel Kim/)]);
  });

  it("serves multi-message threads whose later messages resolve for replies", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const detail = await client.getThread("launch-plan");
    expect(detail.messages.map((message) => message.id)).toEqual(["launch-plan-message", "launch-plan-message-2", "launch-plan-message-3"]);
    expect(detail.messages.filter((message) => message.unread)).toHaveLength(1);
    expect(detail.thread.participants).toContain(`Maya Chen <${SHOWCASE_WORK_ACCOUNT}>`);

    const draft = await client.createDraft("reply", "launch-plan-message-3");
    expect(draft.account).toBe(SHOWCASE_WORK_ACCOUNT);
    expect(draft.to).toContain("priya@harborlight.example");
    const context = await client.replyAssistContext(draft.id);
    expect(context.messages).toHaveLength(3);
    await client.discardDraft(draft.id);
  });

  it("preserves the HTML alternative when creating and restoring a forward", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const detail = await client.getThread("launch-plan");
    const source = detail.messages[0];
    const forwarded = await client.createDraft("forward", source.id);
    expect(forwarded.body).toBe("");
    expect(forwarded.forwardedContent?.html).toContain(source.bodyHtml);
    expect(forwarded.forwardedContent?.text).toContain(source.bodyText);
    expect(forwarded.to).toBe("");
    expect(forwarded.threadId).toBeTruthy();
    expect(forwarded.replyId).toBe(`${source.id}@threestrands.local`);
    const saved = await client.saveDraft({ ...forwarded, body: "See below", bodyHtml: "<b>See below</b>" });
    expect(await client.createDraft("forward", source.id)).toEqual(saved);
    await client.discardDraft(saved.id);
  });

  it("edits a sent message as a new, unaddressed message and refuses anyone else's", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const [received, sent] = (await client.getThread("launch-plan")).messages;
    const copy = await client.createDraftFromSent(sent.id, SHOWCASE_WORK_ACCOUNT);
    expect(copy).toMatchObject({ mode: "new", to: "", cc: "", bcc: "", sourceId: null, threadId: null, replyId: null, account: SHOWCASE_WORK_ACCOUNT });
    expect(copy.subject).toBe("Q4 launch plan — final review");
    expect(copy.bodyHtml).toBe(sent.bodyHtml);
    const second = await client.createDraftFromSent(sent.id, SHOWCASE_WORK_ACCOUNT);
    expect(second.id).not.toBe(copy.id);
    await expect(client.createDraftFromSent(received.id, SHOWCASE_WORK_ACCOUNT)).rejects.toThrow("Edit as New works only on messages you sent");
    await client.discardDraft(copy.id);
    await client.discardDraft(second.id);
  });

  it("claims notification mail for its split inbox and keeps it out of the Inbox tab", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const inbox = await client.listThreads(SHOWCASE_WORK_ACCOUNT);
    expect(inbox.some((thread) => thread.id === "ci-pr")).toBe(false);
    const page = await client.listSplitInboxPage("split-notifications", 0, 10);
    expect(page.threads.map((thread) => thread.id)).toEqual(expect.arrayContaining(["ci-pr", "ci-deploy"]));
  });

  it("returns only schedule events overlapping the requested range, including all-day events", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const dayStart = new Date(now);
    dayStart.setHours(0, 0, 0, 0);
    const dayEnd = new Date(dayStart);
    dayEnd.setDate(dayEnd.getDate() + 1);
    const { events } = await client.listScheduleEvents(dayStart.toISOString(), dayEnd.toISOString(), "UTC");
    expect(events.length).toBeGreaterThan(0);
    expect(events.every((event) => event.allDay || (Date.parse(event.end) > dayStart.getTime() && Date.parse(event.start) < dayEnd.getTime()))).toBe(true);
    expect(events.some((event) => event.id === "offsite")).toBe(false);

    const nextWeek = new Date(dayStart);
    nextWeek.setDate(nextWeek.getDate() + 14);
    const wide = await client.listScheduleEvents(dayStart.toISOString(), nextWeek.toISOString(), "UTC");
    expect(wide.events.some((event) => event.id === "offsite")).toBe(true);
  });

  it("lists meetings the user organizes with others by when they were set up", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const from = new Date(now.getTime() - 30 * 86_400_000).toISOString();
    const to = new Date(now.getTime() + 30 * 86_400_000).toISOString();
    const { events, errors } = await client.listEventsCreatedBetween(from, to, "UTC");
    expect(errors).toEqual([]);
    expect(events.length).toBeGreaterThan(0);
    expect(events.every((event) => !event.canRespond && event.attendees?.length && !event.sourceTaskId && !event.eventType
      && event.created >= from && event.created < to)).toBe(true);
    expect(events.map((event) => event.created)).toEqual(events.map((event) => event.created).sort().reverse());
    const named = events.flatMap((event) => Object.entries(event.attendeeNames ?? {}).map(([address, name]) => ({ event, address, name })));
    expect(named.length).toBeGreaterThan(0);
    expect(named.every(({ event, address, name }) => event.attendees?.includes(address) && name.trim() && name !== address)).toBe(true);
    const [first] = events;
    const exact = await client.listEventsCreatedBetween(first!.created, new Date(Date.parse(first!.created) + 1).toISOString(), "UTC");
    expect(exact.events.map((event) => event.id)).toContain(first!.id);
    expect((await client.listEventsCreatedBetween(new Date(Date.parse(first!.created) + 1).toISOString(), to, "UTC")).events.map((event) => event.id)).not.toContain(first!.id);
  });

  it("suggests event locations that contain the typed text, ignoring spacing and case", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    expect(await client.searchEventLocations("STUDIO")).toEqual(["Riverside Studio", "Studio"]);
    expect(await client.searchEventLocations("room4")).toEqual(["Room 4B"]);
    expect(await client.searchEventLocations("ro")).toEqual([]);
    expect(await client.searchEventLocations("nowhere")).toEqual([]);
  });

  it("creates a meeting on a writable calendar and includes it in the schedule", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const calendar = (await client.listCalendarOptions()).find((option) => option.accountId === SHOWCASE_WORK_ACCOUNT && option.primary)!;
    const start = new Date(now.getTime() + 60 * 60_000).toISOString();
    const end = new Date(now.getTime() + 2 * 60 * 60_000).toISOString();
    const created = await client.createCalendarEvent({
      accountId: SHOWCASE_WORK_ACCOUNT, calendarId: calendar.id, title: "Planning",
      start, end, description: "Agenda", attendees: ["guest@example.com"],
    });
    expect(created).toMatchObject({ title: "Planning", start, end, description: "Agenda", attendees: ["guest@example.com"] });
    const schedule = await client.listScheduleEvents(start, end, "UTC");
    expect(schedule.events).toContainEqual(created);
    await expect(client.createCalendarEvent({
      accountId: SHOWCASE_WORK_ACCOUNT, calendarId: "unknown", title: "Nope",
      start, end, description: "", attendees: [],
    })).rejects.toThrow("Choose a calendar");
  });

  it("updates the response to a demo invitation and rejects events without an RSVP", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const start = new Date(now.getTime() - 7 * 86_400_000).toISOString();
    const end = new Date(now.getTime() + 14 * 86_400_000).toISOString();
    const schedule = await client.listScheduleEvents(start, end, "UTC");
    const invitation = schedule.events.find((event) => event.id === "crit")!;
    expect(invitation.responseStatus).toBe("needsAction");
    expect((await client.updateCalendarResponse(invitation, "declined")).responseStatus).toBe("declined");
    expect((await client.listScheduleEvents(start, end, "UTC")).events.find((event) => event.id === "crit")?.responseStatus).toBe("declined");
    await expect(client.updateCalendarResponse(schedule.events.find((event) => event.id === "focus-1")!, "accepted"))
      .rejects.toThrow("no RSVP");
  });

  it("edits and deletes only demo events the user organizes", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const start = new Date(now.getTime() - 7 * 86_400_000).toISOString();
    const end = new Date(now.getTime() + 14 * 86_400_000).toISOString();
    const schedule = await client.listScheduleEvents(start, end, "UTC");
    const focus = schedule.events.find((event) => event.id === "focus-1")!;
    const invitation = schedule.events.find((event) => event.id === "crit")!;
    expect(focus.canEdit).toBe(true);
    expect(invitation.canEdit).toBeFalsy();
    const edit = (event: typeof focus) => ({
      accountId: event.accountId, calendarId: "primary", eventId: event.id, title: " Deep work ",
      start: event.start, end: event.end, allDay: false, location: "Library", description: "", attendees: ["Guest@Example.com"],
    });
    const updated = await client.updateCalendarEvent(edit(focus));
    expect(updated).toMatchObject({ id: "focus-1", title: "Deep work", location: "Library", description: null, attendees: ["guest@example.com"] });
    expect((await client.listScheduleEvents(start, end, "UTC")).events.find((event) => event.id === "focus-1")?.title).toBe("Deep work");
    await expect(client.updateCalendarEvent(edit(invitation))).rejects.toThrow("Only events you organize");
    await expect(client.deleteCalendarEvent(invitation)).rejects.toThrow("Only events you organize");

    await client.deleteCalendarEvent(focus);
    expect((await client.listScheduleEvents(start, end, "UTC")).events.some((event) => event.id === "focus-1")).toBe(false);
  });

  it("unsubscribes through the first advertised method", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    await expect(client.unsubscribe("reader-message")).resolves.toMatchObject({ method: "oneClick" });
    await expect(client.unsubscribe("ci-pr-message")).resolves.toEqual({ method: "web", outcome: "opened", httpStatus: null });
    await expect(client.unsubscribe("dinner-message")).rejects.toThrow("no unsubscribe option");
  });
});

describe("demoClient goals", () => {
  it("links tasks only to goals in their own account and unlinks them when the goal is deleted", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const year = await client.createGoal({ accountId: DEMO_ACCOUNT_ID, title: "Grow", horizon: "year", period: "2026" });
    const quarter = await client.createGoal({ accountId: DEMO_ACCOUNT_ID, title: "Ship", horizon: "quarter", period: "2026-Q4", parentGoalId: year.id });
    await expect(client.createGoal({ accountId: DEMO_ACCOUNT_ID, title: "Wrong", horizon: "quarter", period: "2026" })).rejects.toThrow("matches the goal's horizon");
    await expect(client.createGoal({ accountId: DEMO_ACCOUNT_ID, title: "Next year", horizon: "quarter", period: "2027-Q1", parentGoalId: year.id })).rejects.toThrow("longer-term goal");

    const task = await client.createTask({ accountId: DEMO_ACCOUNT_ID, threadId: null, subjectSnapshot: null, title: "Draft", kind: "action", goalId: year.id });
    expect(task.goalId).toBe(year.id);
    await expect(client.createTask({ accountId: OTHER_ACCOUNT_ID, threadId: null, subjectSnapshot: null, title: "Elsewhere", kind: "action", goalId: year.id }))
      .rejects.toThrow("its own account");
    expect((await client.updateTask({ id: task.id, title: "Draft plan" })).goalId).toBe(year.id);

    const achieved = await client.updateGoal({ id: quarter.id, status: "achieved" });
    expect(achieved.closedAt).not.toBeNull();
    expect((await client.updateGoal({ id: quarter.id, status: "active" })).closedAt).toBeNull();

    await client.deleteGoal(year.id);
    expect((await client.listGoals()).map((goal) => [goal.id, goal.parentGoalId])).toEqual([[quarter.id, null]]);
    expect((await client.listTasks()).find((candidate) => candidate.id === task.id)?.goalId).toBeNull();
  });
});

describe("demoClient task board order", () => {
  it("places tasks in a column, moves them between columns, and clears the place on a status change", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const create = (title: string) => client.createTask({ accountId: DEMO_ACCOUNT_ID, threadId: null, subjectSnapshot: null, title, kind: "action" });
    const first = await create("First");
    const second = await create("Second");
    const rankOf = async (id: string) => (await client.listTasks()).find((task) => task.id === id)?.boardRank ?? null;

    const placed = await client.placeTaskOnBoard(second.id, "open", ["stale-id", second.id, first.id]);
    expect(placed.map((task) => [task.id, task.boardRank])).toEqual([[second.id, 1024], [first.id, 2048]]);

    const moved = await client.placeTaskOnBoard(first.id, "in_progress", [first.id]);
    expect(moved).toMatchObject([{ id: first.id, status: "in_progress", boardRank: 2048 }]);

    expect((await client.setTaskStatus(second.id, "open")).boardRank).toBe(1024);
    expect((await client.setTaskStatus(second.id, "completed")).boardRank).toBeNull();
    expect(await rankOf(second.id)).toBeNull();

    await expect(client.placeTaskOnBoard(first.id, "completed" as "open", [first.id])).rejects.toThrow("To Do or In Progress");
    await expect(client.placeTaskOnBoard(first.id, "open", [second.id])).rejects.toThrow("must include");
    await expect(client.placeTaskOnBoard(first.id, "open", [first.id, first.id])).rejects.toThrow("more than once");
  });
});

describe("demoClient keep in touch", () => {
  const saved = (name: string, email: string) => ({ id: null, displayName: name, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: [email], birthday: null });

  it("mirrors the backend: saves derived contacts, keeps reminders across form saves, and lists by due date", async () => {
    const dataset = defaultDemoDataset();
    const recent = new Date(Date.now() - 86_400_000).toISOString();
    dataset.contacts.push({ email: "pat@example.com", displayName: "Pat", sentCount: 2, receivedCount: 1, lastInteractedAt: recent, pinned: false });
    const client = createDemoClient(dataset);
    const [pat] = await client.setKeepInTouch(["derived:pat@example.com"], 7);
    expect(pat.id).not.toMatch(/^derived:/);
    expect(pat.keepInTouchDueAt).toBe(new Date(Date.parse(recent) + 7 * 86_400_000).toISOString());

    const sam = await client.saveContactProfile({ ...saved("Sam", "sam@example.com"), birthday: "07-04" });
    await expect(client.setKeepInTouch([sam.id], 0)).rejects.toThrow("1 to 730");
    await expect(client.saveContactProfile({ ...saved("Sam", "sam@example.com"), id: sam.id, birthday: "02-30" })).rejects.toThrow("MM-DD");

    const resaved = await client.saveContactProfile({ ...saved("Pat Lee", "pat@example.com"), id: pat.id });
    expect(resaved.keepInTouch.intervalDays).toBe(7);
    expect((await client.listKeepInTouch()).map((item) => item.id)).toEqual([pat.id, sam.id]);

    await expect(client.snoozeKeepInTouch(sam.id, new Date(Date.now() + 86_400_000).toISOString())).rejects.toThrow("Turn on keep in touch");
    const until = new Date(Date.now() + 10 * 86_400_000).toISOString();
    expect((await client.snoozeKeepInTouch(pat.id, until)).keepInTouchDueAt).toBe(until);
    const touched = await client.markContacted(pat.id);
    expect(touched.keepInTouch.snoozedUntil).toBeNull();
    expect(Date.parse(touched.keepInTouchDueAt ?? "")).toBeGreaterThan(Date.now() + 6 * 86_400_000);

    const [off] = await client.setKeepInTouch([pat.id], null);
    expect(off.keepInTouchDueAt).toBeNull();
    expect((await client.listKeepInTouch()).map((item) => item.id)).toEqual([sam.id]);
  });
});

describe("demoClient contact groups", () => {
  const save = (client: ReturnType<typeof createDemoClient>, name: string, email: string) =>
    client.saveContactProfile({ id: null, displayName: name, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: [email], birthday: null });

  it("combines member history before paging and follows membership and account scope", async () => {
    const dataset = buildShowcaseDataset(new Date("2026-10-07T12:00:00Z"));
    const client = createDemoClient(dataset);
    const profiles = await client.listContactProfiles("", 5000);
    const group = await client.createContactGroup("Everyone", profiles.map(profile => profile.id));
    const histories = await Promise.all(group.memberIds.map(id => client.contactTimeline(id, 0, 100)));
    const expected = [...new Map(histories.flat().sort((a,b) => a.sentAt.localeCompare(b.sentAt)).map(item => [item.threadId, item])).values()].sort((a,b) => b.sentAt.localeCompare(a.sentAt));
    const all = await client.contactGroupTimeline(group.id, 0, 100);
    expect(all.length).toBeGreaterThan(1);
    expect(all.map(item => item.threadId)).toEqual(expected.map(item => item.threadId));
    expect(await client.contactGroupTimeline(group.id, 1, 1)).toEqual(all.slice(1,2));
    expect(await client.contactGroupTimeline(group.id, 0, 100, "missing-account")).toEqual([]);
    await client.removeContactGroupMembers(group.id, group.memberIds);
    expect(await client.contactGroupTimeline(group.id)).toEqual([]);
    expect(await client.contactGroupTimeline("missing-group")).toEqual([]);
  });

  it("seeds the showcase with a group of saved contacts", async () => {
    const client = createDemoClient(buildShowcaseDataset(new Date("2026-10-07T12:00:00Z")));
    const [group] = await client.listContactGroups();
    expect(group.name).toBe("Key accounts");
    expect(group.memberIds).toEqual(["contact:marcus@brightwater.example", "contact:priya@harborlight.example"]);
  });

  it("creates, renames, and lists groups by name with unique names ignoring case", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const board = await client.createContactGroup("  Board ");
    expect(board.name).toBe("Board");
    await client.createContactGroup("alpha");
    expect((await client.listContactGroups()).map((group) => group.name)).toEqual(["alpha", "Board"]);
    await expect(client.createContactGroup("BOARD")).rejects.toThrow("already exists");
    await expect(client.createContactGroup(" ")).rejects.toThrow("between 1 and 100");
    await expect(client.createContactGroup("x".repeat(101))).rejects.toThrow("between 1 and 100");
    expect((await client.createContactGroup("y".repeat(100))).name).toHaveLength(100);
    await expect(client.renameContactGroup(board.id, "Alpha")).rejects.toThrow("already exists");
    expect((await client.renameContactGroup(board.id, "board")).name).toBe("board");
  });

  it("resolves typed addresses to saved contacts and drops members whose contact is deleted", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const ada = await save(client, "Ada", "ada@example.com");
    const group = await client.createContactGroup("Board", [ada.id], [" ADA@example.com ", "new@example.com"]);
    expect(group.memberIds).toHaveLength(2);
    expect(group.memberIds).toContain(ada.id);
    expect(await client.getContactProfile("contact:new@example.com")).not.toBeNull();
    await expect(client.addContactGroupMembers(group.id, [], ["not an address"])).rejects.toThrow("isn't a valid email address");
    await client.deleteContactProfile(ada.id);
    expect((await client.listContactGroups())[0].memberIds).toEqual(["contact:new@example.com"]);
    const removed = await client.removeContactGroupMembers(group.id, ["contact:new@example.com"]);
    expect(removed.memberIds).toEqual([]);
    await client.deleteContactGroup(group.id);
    expect(await client.listContactGroups()).toEqual([]);
    expect(await client.getContactProfile("contact:new@example.com")).not.toBeNull();
  });

  it("bounds membership at the limit and rolls back a group whose first members fail", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const group = await client.createContactGroup("Everyone");
    const emails = Array.from({ length: 500 }, (_, index) => `person${index}@example.com`);
    expect((await client.addContactGroupMembers(group.id, [], emails)).memberIds).toHaveLength(500);
    await expect(client.addContactGroupMembers(group.id, [], ["one-more@example.com"])).rejects.toThrow("at most 500 members");
    await expect(client.createContactGroup("Broken", [], ["nope"])).rejects.toThrow();
    expect((await client.listContactGroups()).map((item) => item.name)).toEqual(["Everyone"]);
  });
});

describe("demoClient contact group recipients", () => {
  it("resolves each member's primary address and skips members without a saved contact", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const ada = await client.saveContactProfile({ id: null, displayName: "Ada", role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses: ["ada@home.example", "ada@work.example"], birthday: null });
    const group = await client.createContactGroup("Board", [ada.id]);
    await client.createContactGroup("Empty");
    const directory = await client.listContactGroupRecipients();
    expect(directory.map((item) => item.name)).toEqual(["Board", "Empty"]);
    expect(directory[0]).toEqual({ id: group.id, name: "Board", members: [{ contactId: ada.id, displayName: "Ada", email: "ada@home.example", addresses: ["ada@home.example", "ada@work.example"] }] });
    await client.deleteContactProfile(ada.id);
    expect((await client.listContactGroupRecipients())[0].members).toEqual([]);
  });
});

describe("demoClient availability", () => {
  afterEach(() => vi.useRealTimers());

  it("marks demo guests unknown rather than inventing their availability", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2099-09-20T12:00:00-04:00"));
    const dataset = defaultDemoDataset();
    dataset.calendarAccounts = [{ email: DEMO_ACCOUNT_ID, connectedAt: "2099-09-20T12:00:00-04:00", status: "connected" }];
    dataset.calendarOptions = [{ id: DEMO_ACCOUNT_ID, accountId: DEMO_ACCOUNT_ID, name: "Personal", primary: true, selected: true, writable: true }];
    dataset.scheduleEvents = [];
    const result = await createDemoClient(dataset).meetingAvailability({ eventId: "meeting", accountId: DEMO_ACCOUNT_ID, calendarId: DEMO_ACCOUNT_ID,
      attendees: ["guest@example.com", "GUEST@example.com"], rangeStart: "2099-09-21T13:00:00-04:00", rangeEnd: "2099-09-21T16:00:00-04:00",
      preferences: { ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "America/New_York" } });
    expect(result.guests).toEqual([{ email: "guest@example.com", busy: [], checked: false }]);
    expect(result.candidates.length).toBeGreaterThan(0);
    expect(result.candidates.every((candidate) => candidate.status === "partiallyChecked")).toBe(true);
  });

  it("uses primary availability even when hidden, and saves extra availability choices independently", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2099-09-20T12:00:00-04:00"));
    const dataset = defaultDemoDataset();
    dataset.calendarAccounts = [{ email: DEMO_ACCOUNT_ID, connectedAt: "2099-09-20T12:00:00-04:00", status: "connected" }];
    dataset.calendarOptions = [
      { id: DEMO_ACCOUNT_ID, accountId: DEMO_ACCOUNT_ID, name: "Primary", primary: true, selected: false, writable: true },
      { id: "team", accountId: DEMO_ACCOUNT_ID, name: "Team", primary: false, selected: true, writable: true },
    ];
    dataset.scheduleEvents = [
      { id: "own", accountId: DEMO_ACCOUNT_ID, calendarId: DEMO_ACCOUNT_ID, title: "Busy", allDay: false, start: "2099-09-21T14:00:00-04:00", end: "2099-09-21T14:30:00-04:00" },
      { id: "shared", accountId: DEMO_ACCOUNT_ID, calendarId: "team", title: "Busy", allDay: false, start: "2099-09-21T15:00:00-04:00", end: "2099-09-21T15:30:00-04:00" },
    ];
    const client = createDemoClient(dataset);
    const check = (hour: number) => client.checkProposedTime({ start: `2099-09-21T${hour}:00:00-04:00`, end: `2099-09-21T${hour}:30:00-04:00`, timeZone: "America/New_York" });
    expect((await check(14)).status).toBe("conflicting");
    expect((await check(15)).status).toBe("free");
    const calendars = await client.setAvailabilityCalendarSelection(DEMO_ACCOUNT_ID, ["team"]);
    expect(calendars.map((calendar) => calendar.selected)).toEqual([false, true]);
    expect((await check(14)).status).toBe("free");
    expect((await check(15)).status).toBe("conflicting");
    await client.setCalendarSelection(DEMO_ACCOUNT_ID, [DEMO_ACCOUNT_ID]);
    expect((await check(15)).status).toBe("conflicting");
  });

  it("checks offered alternatives exactly across DST, independently of working hours, with buffers", async () => {
    vi.useFakeTimers({toFake:["Date"]}); vi.setSystemTime(new Date("2026-10-28T12:00:00Z"));
    const dataset = defaultDemoDataset();
    dataset.calendarOptions = [{id:DEMO_ACCOUNT_ID,accountId:DEMO_ACCOUNT_ID,name:"Primary",primary:true,selected:false,writable:true}];
    dataset.calendarAccounts = [{email:DEMO_ACCOUNT_ID,connectedAt:"2026-10-28T12:00:00Z",status:"connected"}];
    dataset.scheduleEvents = [{location:"Office",id:"conflict",accountId:DEMO_ACCOUNT_ID,calendarId:DEMO_ACCOUNT_ID,title:"Later appointment",allDay:false,start:"2026-11-01T17:10:00-05:00",end:"2026-11-01T18:00:00-05:00"}];
    const locals = ["2026-10-31T14:00","2026-10-31T19:00","2026-11-01T16:00","2026-11-01T19:00","2026-11-02T19:00","2026-11-03T19:00","2026-11-04T19:00"];
    const request = {times:locals.map((localStart) => ({sourceText:localStart,localStart,durationMinutes:60,timeZone:null})), assumedTimeZone:"America/New_York", preferences:{...DEFAULT_AVAILABILITY_PREFERENCES,timeZone:"America/New_York",driveTimeBufferMinutes:15}};
    const client = createDemoClient(dataset);
    const rows = await client.checkProposedTimes(request);
    expect(rows).toHaveLength(7);
    expect(rows[0].start).toBe("2026-10-31T18:00:00.000Z");
    expect(rows[2].start).toBe("2026-11-01T21:00:00.000Z");
    expect(rows[2].check?.status).toBe("conflicting");
    expect(rows.every((row) => row.outsideWorkingHours)).toBe(true);
    expect((await client.checkProposedTimes({...request,preferences:{...request.preferences,driveTimeBufferMinutes:0}}))[2].check?.status).toBe("free");
    const explicit = await client.checkProposedTimes({...request,times:[{...request.times[0],timeZone:"Europe/London"}, {...request.times[0],localStart:"2026-11-01T01:30"}, {...request.times[0],durationMinutes:null}]});
    expect(explicit[0].start).toBe("2026-10-31T14:00:00.000Z");
    expect(explicit[1].issue).toMatch(/clarification/);
    expect(explicit[2].issue).toMatch(/length/);
  });

  it("always avoids available holiday dates and has no warning when there is no holiday subscription", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2099-09-20T12:00:00-04:00"));
    const dataset = defaultDemoDataset();
    const holiday = "en.usa#holiday@group.v.calendar.google.com";
    dataset.calendarAccounts = [{ email: DEMO_ACCOUNT_ID, connectedAt: "2099-09-20T12:00:00-04:00", status: "connected" }];
    dataset.calendarOptions = [
      { id: DEMO_ACCOUNT_ID, accountId: DEMO_ACCOUNT_ID, name: "Primary", primary: true, selected: false, writable: true },
      { id: holiday, accountId: DEMO_ACCOUNT_ID, name: "Holidays", primary: false, selected: false, writable: false, availabilitySelected: false },
    ];
    dataset.scheduleEvents = [{ id: "holiday", accountId: DEMO_ACCOUNT_ID, calendarId: holiday, title: "Holiday", allDay: true, start: "2099-09-21", end: "2099-09-22" }];
    const request = { start:"2099-09-21T14:00:00-04:00",end:"2099-09-21T14:30:00-04:00",timeZone:"America/New_York" };
    const result = await createDemoClient(dataset).checkProposedTime(request);
    expect(result.status).toBe("conflicting");
    expect(result.errors).toEqual([]);
    expect(result.totalCalendarCount).toBe(1);
    dataset.calendarOptions = dataset.calendarOptions.filter((calendar) => calendar.primary);
    const without = await createDemoClient(dataset).checkProposedTime(request);
    expect(without.status).toBe("free");
    expect(without.errors).toEqual([]);
    expect(without.uncheckedCalendars).toEqual([]);
  });

  it("reports coworker calendars as unknown in Find Times", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2099-09-20T12:00:00-04:00"));
    const dataset = defaultDemoDataset();
    dataset.calendarOptions = [{ id: DEMO_ACCOUNT_ID, accountId: DEMO_ACCOUNT_ID, name: "Personal", primary: true, selected: true, writable: true }];
    dataset.scheduleEvents = [];
    const result = await createDemoClient(dataset).findAvailability({
      rangeStart: "2099-09-21T13:00:00-04:00", rangeEnd: "2099-09-21T16:00:00-04:00",
      preferences: { ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "America/New_York" },
      coworkers: { accountId: DEMO_ACCOUNT_ID, emails: ["coworker@example.com"] },
    });
    expect(result.uncheckedCalendars).toEqual(["coworker@example.com"]);
    expect(result.checkedCalendarCount).toBe(1);
    expect(result.totalCalendarCount).toBe(2);
    expect(result.candidates.length).toBeGreaterThan(0);
    expect(result.candidates.every((slot) => slot.status === "partiallyChecked")).toBe(true);
  });

  it("leaves drive time before and after located events for both checks and suggestions", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2099-09-20T12:00:00-04:00"));
    const dataset = defaultDemoDataset();
    dataset.calendarAccounts = [{ email: DEMO_ACCOUNT_ID, connectedAt: "2099-09-20T12:00:00-04:00", status: "connected" }];
    dataset.calendarOptions = [{ id: DEMO_ACCOUNT_ID, accountId: DEMO_ACCOUNT_ID, name: "Personal", primary: true, selected: true, writable: true }];
    dataset.scheduleEvents = [{ id: "haircut", accountId: DEMO_ACCOUNT_ID, title: "Haircut", location: "123 Main Street", allDay: false, start: "2099-09-21T14:00:00-04:00", end: "2099-09-21T15:00:00-04:00" }];
    const client = createDemoClient(dataset);
    const preferences = { ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "America/New_York", workingWindows: [{ weekday: 1, start: "13:00", end: "16:00" }], slotIncrementMinutes: 30, driveTimeBufferMinutes: 30 };
    const result = await client.findAvailability({ rangeStart: "2099-09-21T13:00:00-04:00", rangeEnd: "2099-09-21T16:00:00-04:00", preferences });
    expect(result.candidates.map((slot) => slot.start)).toEqual(["2099-09-21T17:00:00.000Z", "2099-09-21T19:30:00.000Z"]);
    const request = { start: "2099-09-21T15:00:00-04:00", end: "2099-09-21T15:30:00-04:00", timeZone: "America/New_York" };
    expect((await client.checkProposedTime({ ...request, driveTimeBufferMinutes: 30 })).status).toBe("conflicting");
    expect((await client.checkProposedTime({ ...request, driveTimeBufferMinutes: 0 })).status).toBe("free");
    dataset.scheduleEvents[0].location = " ";
    expect((await createDemoClient(dataset).checkProposedTime({ ...request, driveTimeBufferMinutes: 30 })).status).toBe("free");
  });
});

describe("demo co-recipient suggestions", () => {
  it("uses visible sent recipients before truncation and respects account scope and exclusions", async () => {
    vi.useFakeTimers(); vi.setSystemTime(new Date("2026-11-01T12:00:00Z"));
    try {
      const seed = defaultDemoDataset();
      const account = seed.accounts[0].email;
      const template = seed.threads[0];
      seed.threads = [{ ...template, id: "pairs", accountId: account, labels: ["SENT"] }];
      seed.messages = { pairs: [0, 1].map((n) => ({ sender: account, recipients: ["Alice <alice@example.com>"], cc: ["Bob <bob@example.com>"], sentAt: `2026-10-${29+n}T12:00:00Z`, bodyHtml: "", bodyText: "" })) };
      seed.contacts = [{ email: "frequent@example.com", displayName: "Frequent", sentCount: 100, receivedCount: 0, lastInteractedAt: "", pinned: false }];
      const client = createDemoClient(seed);
      const context = { seeds: ["alice@example.com"], excluded: ["alice@example.com"] };
      const suggestions = await client.listContactSuggestions(account, "", 1, context);
      expect(suggestions[0]).toMatchObject({ email: "bob@example.com", relatedTo: ["alice@example.com"] });
      expect(await client.listContactSuggestions("other@example.com", "bob", 8, context)).toEqual([]);
      expect(await client.listContactSuggestions(account, "bob", 8, { ...context, excluded: ["bob@example.com"] })).toEqual([]);
      expect(await client.listContactSuggestions(account, "unrelated", 8, context)).toEqual([]);
    } finally { vi.useRealTimers(); }
  });

  it("prefers contacts seen with more of the current recipients on the same message", async () => {
    vi.useFakeTimers(); vi.setSystemTime(new Date("2026-11-01T12:00:00Z"));
    try {
      const seed = defaultDemoDataset();
      const account = seed.accounts[0].email;
      const template = seed.threads[0];
      const day = (n: number) => `2026-10-${String(n).padStart(2, "0")}T12:00:00Z`;
      seed.threads = [
        { ...template, id: "with-alice", accountId: account, labels: ["SENT"] },
        { ...template, id: "with-dave", accountId: account, labels: ["SENT"] },
        { ...template, id: "joint", accountId: account, labels: ["SENT"] },
      ];
      seed.messages = {
        "with-alice": [1, 2, 3, 4].map((n) => ({ sender: account, recipients: ["Alice <alice@example.com>", "Bob <bob@example.com>"], sentAt: day(n), bodyHtml: "", bodyText: "" })),
        "with-dave": [1, 2, 3, 4].map((n) => ({ sender: account, recipients: ["Dave <dave@example.com>", "Bob <bob@example.com>"], sentAt: day(n), bodyHtml: "", bodyText: "" })),
        joint: [1, 2].map((n) => ({ sender: account, recipients: ["Alice <alice@example.com>", "Dave <dave@example.com>", "Carol <carol@example.com>"], sentAt: day(n), bodyHtml: "", bodyText: "" })),
      };
      seed.contacts = [];
      const client = createDemoClient(seed);
      const suggestions = await client.listContactSuggestions(account, "", 8, {
        seeds: ["alice@example.com", "dave@example.com"],
        excluded: ["alice@example.com", "dave@example.com"],
      });
      expect(suggestions.map((item) => item.email)).toEqual(["carol@example.com", "bob@example.com"]);
      expect(suggestions[0].relatedTo).toEqual(["alice@example.com", "dave@example.com"]);
    } finally { vi.useRealTimers(); }
  });

  it("counts a group member's several addresses as one person when suggesting members", async () => {
    vi.useFakeTimers(); vi.setSystemTime(new Date("2026-11-01T12:00:00Z"));
    try {
      const seed = defaultDemoDataset();
      const account = seed.accounts[0].email;
      const template = seed.threads[0];
      const send = (recipients: string[], day: number) => ({ sender: account, recipients, sentAt: `2026-10-${String(day).padStart(2, "0")}T12:00:00Z`, bodyHtml: "", bodyText: "" });
      seed.threads = ["with-alice", "with-team"].map((id) => ({ ...template, id, accountId: account, labels: ["SENT"] }));
      // Zed has more mail, but only ever with one member (at two addresses).
      seed.messages = {
        "with-alice": [1, 2, 3].map((n) => send(["alice@work.example", "alice@home.example", "zed@example.com"], n)),
        "with-team": [1, 2].map((n) => send(["alice@work.example", "dave@example.com", "yan@example.com"], n)),
      };
      seed.contacts = [];
      const client = createDemoClient(seed);
      const profile = (name: string, addresses: string[]) => client.saveContactProfile({ id: null, displayName: name, role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null, favorite: false, addresses, birthday: null });
      const alice = await profile("Alice", ["alice@work.example", "alice@home.example"]);
      const dave = await profile("Dave", ["dave@example.com"]);
      const zed = await profile("Zed", ["zed@example.com"]);
      const yan = await profile("Yan", ["yan@example.com"]);
      const group = await client.createContactGroup("Team", [alice.id, dave.id]);
      const ranked = await client.rankContactGroupCandidates(group.id, [], []);
      expect(ranked.map((item) => item.id)).toEqual([yan.id, zed.id]);
    } finally { vi.useRealTimers(); }
  });

  it("needs two recent joint messages before ranking a contact above stronger pairwise history", async () => {
    vi.useFakeTimers(); vi.setSystemTime(new Date("2026-11-01T12:00:00Z"));
    try {
      const seed = defaultDemoDataset();
      const account = seed.accounts[0].email;
      const template = seed.threads[0];
      const at = (daysAgo: number) => new Date(Date.parse("2026-11-01T12:00:00Z") - daysAgo * 86_400_000).toISOString();
      const send = (recipients: string[], daysAgo: number) => ({ sender: account, recipients, sentAt: at(daysAgo), bodyHtml: "", bodyText: "" });
      const rank = async (joint: number[]) => {
        seed.threads = ["with-alice", "with-dave", "joint"].map((id) => ({ ...template, id, accountId: account, labels: ["SENT"] }));
        seed.messages = {
          "with-alice": [
            ...[1, 2, 3, 4, 5, 6].map((n) => send(["alice@example.com", "bob@example.com"], n)),
            ...[200, 201].map((n) => send(["alice@example.com", "carol@example.com"], n)),
          ],
          "with-dave": [
            ...[1, 2, 3, 4, 5, 6].map((n) => send(["dave@example.com", "bob@example.com"], n)),
            ...[200, 201].map((n) => send(["dave@example.com", "carol@example.com"], n)),
          ],
          joint: joint.map((n) => send(["alice@example.com", "dave@example.com", "carol@example.com"], n)),
        };
        seed.contacts = [];
        const suggestions = await createDemoClient(seed).listContactSuggestions(account, "", 8, {
          seeds: ["alice@example.com", "dave@example.com"],
          excluded: ["alice@example.com", "dave@example.com"],
        });
        return suggestions.map((item) => item.email);
      };
      expect(await rank([1])).toEqual(["bob@example.com", "carol@example.com"]);
      expect(await rank([300, 301])).toEqual(["bob@example.com", "carol@example.com"]);
      expect(await rank([1, 90])).toEqual(["carol@example.com", "bob@example.com"]);
      expect(await rank([1, 91])).toEqual(["bob@example.com", "carol@example.com"]);
    } finally { vi.useRealTimers(); }
  });

  it("puts saved contacts first while typing and suggests invitees from the calendar's account", async () => {
    const seed = defaultDemoDataset();
    const account = seed.accounts[0].email;
    seed.contacts = [{ email: "sam.busy@example.com", displayName: "Sam Busy", sentCount: 100, receivedCount: 0, lastInteractedAt: "", pinned: false }];
    const client = createDemoClient(seed);
    await client.saveContactProfile({ id: null, displayName: "Sam Saved", role: null, company: null, location: null, bio: null, notes: null,
      links: [], photoData: null, favorite: false, addresses: ["sam.saved@elsewhere.test"], birthday: null });
    expect((await client.listContactSuggestions(account, "sam", 8)).map((item) => item.email)).toEqual(["sam.saved@elsewhere.test", "sam.busy@example.com"]);
    expect((await client.listContactSuggestions(account, "", 8)).findIndex((item) => item.email === "sam.busy@example.com")).toBe(0);
    // A calendar-only account uses the primary mail account; invitees and the organizer are never offered.
    const invitees = await client.listInviteeSuggestions("calendar-only@example.com", "sam", 8, ["sam.busy@example.com"]);
    expect(invitees.map((item) => item.email)).toEqual(["sam.saved@elsewhere.test"]);
    expect(await client.listInviteeSuggestions("sam.saved@elsewhere.test", "sam", 8, ["sam.busy@example.com"])).toEqual([]);
  });
});

describe("demoClient offered-time holds", () => {
  afterEach(() => { vi.useRealTimers(); localStorage.clear(); });

  it("holds a sent reply's offered times, marks them elsewhere, and releases them", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2099-09-20T12:00:00-04:00"));
    localStorage.clear();
    const dataset = defaultDemoDataset();
    dataset.calendarOptions = [{ id: DEMO_ACCOUNT_ID, accountId: DEMO_ACCOUNT_ID, name: "Personal", primary: true, selected: true, writable: true }];
    dataset.scheduleEvents = [];
    const client = createDemoClient(dataset);
    const lunch = { start: "2099-09-21T17:00:00.000Z", end: "2099-09-21T17:30:00.000Z" };
    const created = await client.createDraft("new", undefined, DEMO_ACCOUNT_ID);
    const saved = await client.saveDraft({ ...created, to: "Stan <stan@example.com>", subject: "Lunch", threadId: "stan-thread", offeredTimes: [lunch] });
    await client.queueDraft(saved.id, saved.revision);
    expect(await client.listOfferedHolds("stan-thread"), "nothing is held before it leaves").toEqual([]);
    vi.setSystemTime(new Date("2099-09-20T12:01:00-04:00"));
    await client.listOutbox();
    const [hold] = await client.listOfferedHolds("stan-thread");
    expect(hold).toMatchObject({ ...lunch, recipients: [{ email: "stan@example.com", name: "Stan" }] });

    const preferences = { ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "America/New_York", workingWindows: [{ weekday: 1, start: "13:00", end: "14:00" }], slotIncrementMinutes: 30, defaultDurationMinutes: 30 };
    const request = { rangeStart: "2099-09-21T13:00:00-04:00", rangeEnd: "2099-09-21T14:00:00-04:00", preferences };
    const elsewhere = await client.findAvailability({ ...request, threadId: "ana-thread" });
    expect(elsewhere.candidates[0].heldBy).toEqual([{ threadId: "stan-thread", recipients: hold.recipients }]);
    const own = await client.findAvailability({ ...request, threadId: "stan-thread" });
    expect(own.candidates.every((slot) => !slot.heldBy)).toBe(true);

    expect(await client.releaseOfferedHolds({ threadId: "stan-thread", reason: "manual" })).toHaveLength(1);
    expect(await client.listOfferedHolds("stan-thread")).toEqual([]);
  });
});
