import { afterEach, describe, expect, it, vi } from "vitest";
import { createDemoClient, DEMO_ACCOUNT_ID, demoClient } from "./demoClient";
import { defaultDemoDataset } from "./demoDataset";
import { buildShowcaseDataset, SHOWCASE_WORK_ACCOUNT } from "./showcaseDataset";
import { goalIsStale, goalsToReview } from "../goals";
import type { ScheduleEvent } from "../domain";

describe("demo client state", () => {
  it("reflects account removal in Mail without changing another preview", async () => {
    const seed = defaultDemoDataset();
    const preview = createDemoClient(seed);
    const other = createDemoClient(seed);
    const originalThreads = await other.listThreads(DEMO_ACCOUNT_ID);
    expect(originalThreads.length).toBeGreaterThan(0);

    await preview.removeAccount(DEMO_ACCOUNT_ID);

    expect(await preview.listThreads(DEMO_ACCOUNT_ID)).toEqual([]);
    expect(await other.listThreads(DEMO_ACCOUNT_ID)).toEqual(originalThreads);
  });

  it("offers a simulated signing certificate and round-trips signing preferences", async () => {
    const preview = createDemoClient(defaultDemoDataset());
    const identities = await preview.signingIdentities("ME@example.com");
    expect(identities.storeAvailable).toBe(true);
    // The demo imitates an OS store, so it never manages identities
    // itself and the import/remove calls are unavailable.
    expect(identities.managesIdentities).toBe(false);
    await expect(preview.chooseSigningIdentityFile()).rejects.toThrow("isn't available in the demo");
    await expect(preview.importSigningIdentity("token", "password")).rejects.toThrow("isn't available in the demo");
    await expect(preview.removeSigningIdentity("fingerprint")).rejects.toThrow("isn't available in the demo");
    expect(identities.candidates).toHaveLength(1);
    const candidate = identities.candidates[0];
    if (!candidate) throw new Error("expected a signing identity candidate");
    expect(candidate.subject).toContain("me@example.com");
    expect(candidate.fingerprint).toMatch(/^[0-9a-f]{64}$/);
    expect(await preview.getSigningPreferences(DEMO_ACCOUNT_ID, "me@example.com")).toMatchObject({
      signByDefault: false,
      certificateFingerprint: null,
    });
    await preview.setSigningPreferences(DEMO_ACCOUNT_ID, "me@example.com", true, candidate.fingerprint);
    await expect(preview.getSigningPreferences(DEMO_ACCOUNT_ID, "ME@example.com")).resolves.toMatchObject({
      signByDefault: true,
      certificateFingerprint: candidate.fingerprint,
    });
  });

  it("supports detached promise verification and contact group lookups", async () => {
    const preview = createDemoClient(defaultDemoDataset());
    const { verifyOpenPromises, listContactGroupRecipients } = preview;
    await expect(verifyOpenPromises(DEMO_ACCOUNT_ID, {
      provider: "openai", model: "gpt-4o-mini", endpoint: null, reasoning: "off",
    })).resolves.toEqual([]);
    await expect(listContactGroupRecipients()).resolves.toEqual([]);
  });

  it("resolves new calendar events from Notes until the calendar is disconnected", async () => {
    const seed = defaultDemoDataset();
    const preview = createDemoClient(seed);
    const other = createDemoClient(seed);
    const calendar = await preview.addCalendarAccount();
    const event = await preview.createCalendarEvent({
      accountId: calendar.email, calendarId: calendar.email, title: "Design review",
      start: "2026-11-17T14:00:00Z", end: "2026-11-17T14:30:00Z",
      description: "", attendees: [],
    });
    const reference = {
      version: 1, kind: "event", id: event.id, account: event.accountId, calendar: event.calendarId,
    } as const;

    expect(await preview.resolveNoteEvent(reference)).toEqual(event);
    expect(await other.resolveNoteEvent(reference)).toBeNull();
    await preview.removeCalendarAccount(calendar.email);
    expect(await preview.resolveNoteEvent(reference)).toBeNull();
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
      cloudTranscriptionCustomEndpointId: null,
      cloudTranscriptionDiarize: true,
    });
    const settings = { ...(await client.recordingSettings()), recordMeetings: true, keepAudio: "untilDeleted" as const };
    await client.setRecordingSettings(settings);
    expect(await client.recordingSettings()).toEqual(settings);
    expect(await createDemoClient(defaultDemoDataset()).recordingSettings()).toMatchObject({ recordMeetings: false });
  });
});

describe("demoClient task lookup", () => {
  it("reads one task by id and reports a missing task as null", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask({
      accountId: "demo@example.com", threadId: null, subjectSnapshot: null,
      title: "Send the contract", kind: "action",
    });
    expect(await client.getTask(task!.id)).toEqual(task);
    expect(await client.getTask("missing-task")).toBeNull();

    // The lookup is a copy, so editing it cannot change the demo dataset.
    const found = await client.getTask(task!.id);
    found!.title = "Changed";
    expect((await client.getTask(task!.id))?.title).toBe(task!.title);
  });
});

describe("demoClient task attachments", () => {
  const guide = { messageId: "welcome-message", attachmentId: "demo-guide" };
  const threadRequest = (attachments?: typeof guide[]) => ({
    accountId: DEMO_ACCOUNT_ID,
    threadId: "welcome",
    sourceMessageId: null,
    subjectSnapshot: "Welcome",
    title: "Read the guide",
    kind: "action" as const,
    ...(attachments ? { attachments } : {}),
  });

  it("copies a mail file onto a new task and lists it with its source", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask(threadRequest([guide]));
    const attached = await client.listTaskAttachments(task.id);
    expect(attached).toHaveLength(1);
    const attachment = attached[0];
    if (!attachment) throw new Error("expected an attached file");
    expect(attachment).toMatchObject({
      taskId: task.id,
      name: "threestrands-shortcuts.txt",
      mimeType: "text/plain",
      size: 94,
      image: false,
      available: true,
      sourceMessageId: "welcome-message",
      sourceAttachmentId: "demo-guide",
    });
    expect(attachment.createdAt).toEqual(expect.any(String));
    expect(await client.listTaskAttachments()).toEqual(attached);
    expect(await client.listTaskAttachments("another-task")).toEqual([]);
  });

  it("deduplicates a mail file picked twice", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask(threadRequest([guide, guide]));
    expect(await client.listTaskAttachments(task.id)).toHaveLength(1);
  });

  it("refuses mail files on a standalone task and creates nothing", async () => {
    const client = createDemoClient(defaultDemoDataset());
    await expect(client.createTask({
      accountId: DEMO_ACCOUNT_ID, threadId: null, subjectSnapshot: null,
      title: "Loose task", kind: "action", attachments: [guide],
    })).rejects.toThrow("standalone");
    expect(await client.listTasks()).toEqual([]);
    expect(await client.listTaskAttachments()).toEqual([]);
  });

  it("refuses a file from another conversation and creates nothing", async () => {
    const client = createDemoClient(defaultDemoDataset());
    await expect(client.createTask(threadRequest([
      { messageId: "roadmap-message", attachmentId: "demo-guide" },
    ]))).rejects.toThrow("isn't part of this conversation");
    expect(await client.listTasks()).toEqual([]);
  });

  it("refuses more than twenty unique mail files", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const attachments = Array.from({ length: 21 }, (_, index) => ({
      messageId: "welcome-message", attachmentId: `part-${index}`,
    }));
    await expect(client.createTask(threadRequest(attachments))).rejects.toThrow("at most 20");
    expect(await client.listTasks()).toEqual([]);
  });

  it("attaches a mail file to an existing conversation task", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask(threadRequest());
    const attached = await client.attachMessageFileToTask(task.id, guide.messageId, guide.attachmentId);
    expect(attached.name).toBe("threestrands-shortcuts.txt");
    expect(await client.listTaskAttachments(task.id)).toEqual([attached]);

    const standalone = await client.createTask({
      accountId: DEMO_ACCOUNT_ID, threadId: null, subjectSnapshot: null,
      title: "Loose task", kind: "action",
    });
    await expect(client.attachMessageFileToTask(standalone.id, guide.messageId, guide.attachmentId))
      .rejects.toThrow("isn't linked to a conversation");
    await expect(client.attachMessageFileToTask(task.id, "roadmap-message", "demo-guide"))
      .rejects.toThrow("isn't part of this conversation");
    await expect(client.attachMessageFileToTask("missing-task", guide.messageId, guide.attachmentId))
      .rejects.toThrow("Task not found");
  });

  it("stores a dropped file, removing it only once", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask(threadRequest());
    const file = new File(["hello"], "notes.txt", { type: "text/plain" });
    const attached = await client.addTaskAttachment(task.id, file);
    expect(attached).toMatchObject({ taskId: task.id, name: "notes.txt", mimeType: "text/plain", size: 5, available: true });
    expect(attached.sourceMessageId).toBeUndefined();

    await expect(client.addTaskAttachment("missing-task", file)).rejects.toThrow("Task not found");
    const oversized = new File([new Uint8Array(20 * 1024 * 1024 + 1)], "big.bin");
    await expect(client.addTaskAttachment(task.id, oversized)).rejects.toThrow("larger than 20 MB");

    expect(await client.removeTaskAttachment(attached.id)).toBe(true);
    expect(await client.removeTaskAttachment(attached.id)).toBe(false);
    expect(await client.listTaskAttachments(task.id)).toEqual([]);
  });

  it("opens and saves a held file, and reports one that hasn't arrived", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask(threadRequest([guide]));
    const [attached] = await client.listTaskAttachments(task.id);
    await expect(client.openTaskAttachment(attached!.id)).resolves.toBeUndefined();
    await expect(client.saveTaskAttachment(attached!.id)).resolves.toBeUndefined();
    await expect(client.openTaskAttachment("missing-file"))
      .rejects.toThrow("hasn't reached this device yet");
    await expect(client.saveTaskAttachment("missing-file"))
      .rejects.toThrow("hasn't reached this device yet");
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

  it("keeps split-matched unread mail in Today, which lists all unread", async () => {
    const before = await demoClient.listTodayMail();
    expect(before.threads.every((item) => item.thread.unread && !item.thread.archived && !item.thread.trashed)).toBe(true);
    expect(before.total).toBe(Object.values(await demoClient.listAccountInboxCounts()).reduce((sum, count) => sum + count.unread, 0));

    await demoClient.createSplitInbox("ThreeStrands", "pattern", "threestrands", DEMO_ACCOUNT_ID);
    const after = await demoClient.listTodayMail();
    expect(after.threads.map((item) => item.thread.id)).toEqual(before.threads.map((item) => item.thread.id));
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

  it("keeps a checked-off email starred and offers its task again after reopening", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const starred = () => client.planSources("2026-11-17", "starredMail", DEMO_ACCOUNT_ID, null);
    const [candidate] = (await starred()).candidates;
    if (!candidate) throw new Error("Expected starred mail with a source message");
    const action = candidate.action;
    if (action.kind !== "taskForm" || !action.messageId) throw new Error("Expected starred mail with a source message");
    const request = {
      accountId: action.accountId, threadId: action.threadId, sourceMessageId: action.messageId,
      title: candidate.title, subjectSnapshot: candidate.title, kind: "action" as const,
    };
    const done = await client.createTask(request, { completed: true });
    expect(done).toMatchObject({ status: "completed", completionSource: "user", completedAt: expect.any(String) });
    expect(await client.createTask(request, { completed: true })).toEqual(done);
    expect((await starred()).candidates).not.toContainEqual(expect.objectContaining({ threadId: action.threadId }));
    expect((await client.getThread(action.threadId)).thread).toMatchObject({ starred: true, archived: false });

    await client.setTaskStatus(done.id, "open");
    expect((await starred()).candidates).toContainEqual(expect.objectContaining({ taskId: done.id }));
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

  it("keeps a promise tracked after its task is completed or cancelled", async () => {
    for (const status of ["completed", "cancelled"] as const) {
      const client = createDemoClient(buildShowcaseDataset(now));
      const [promise] = await client.listOpenPromises(SHOWCASE_WORK_ACCOUNT);
      if (!promise) throw new Error("Expected an open promise");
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
      const warningMessage = warning.messages[0];
      if (!warningMessage) throw new Error("Expected a warning message");
      expect(warningMessage.bodyHtml).toContain('href="https://cloudline-payments.example/verify"');
      expect(warningMessage.bodyHtml).toContain(">https://cloudline.example/account</a>");
    } finally {
      vi.useRealTimers();
    }
  });

  it("remembers explicit sender feedback and lets the user forget it", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const message = (await client.getThread("welcome")).messages[0];
    if (!message) throw new Error("Expected a welcome message");
    const sender = message.sender.match(/<([^>]+)>/)?.[1] ?? message.sender;
    expect((await client.senderFamiliarity(message.id, sender, "")).deliveryPatterns).toEqual([]);
    await client.confirmSenderDelivery(message.id, ["https://portal.example", "https://portal.example/"]);
    const patterns = (await client.senderFamiliarity(message.id, sender.toLocaleLowerCase(), "")).deliveryPatterns!;
    expect(patterns).toHaveLength(1);
    const pattern = patterns[0];
    if (!pattern) throw new Error("Expected a delivery pattern");
    expect(pattern).toMatchObject({ sourceMessageId: message.id, linkOrigins: ["https://portal.example"], authenticated: true });
    await client.forgetSenderDelivery(pattern.id);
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
    expect(notes.map((note) => note.title)).toEqual(["2026-09-22", "Q4 launch", "2026-09-21", "Roadmap sync - September 21st, 2026", "2026-09-18", "1:1 Daniel / Maya - September 18th, 2026"]);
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
    expect(series.map((row) => row.title).sort()).toEqual(["1:1 Daniel / Maya - September 18th, 2026", "2026-09-18"]);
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
    expect(context.messages.map((message) => message.id)).toEqual(detail.messages.map((message) => message.id));
    expect(context.sourceMessageId).toBe("launch-plan-message-3");
    await client.discardDraft(draft.id);
  });

  it("preserves the HTML alternative when creating and restoring a forward", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const detail = await client.getThread("launch-plan");
    const source = detail.messages[0];
    if (!source) throw new Error("Expected a source message");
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
    if (!received || !sent) throw new Error("Expected received and sent messages");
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

  it("creates a meeting on a writable calendar and includes it in the schedule", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    const calendar = (await client.listCalendarOptions()).calendars.find((option) => option.accountId === SHOWCASE_WORK_ACCOUNT && option.primary)!;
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

  it("unsubscribes through the first advertised method", async () => {
    const client = createDemoClient(buildShowcaseDataset(now));
    await expect(client.unsubscribe("reader-message")).resolves.toMatchObject({ method: "oneClick" });
    await expect(client.unsubscribe("ci-pr-message")).resolves.toEqual({ method: "web", outcome: "opened", httpStatus: null });
    await expect(client.unsubscribe("dinner-message")).rejects.toThrow("no unsubscribe option");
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

describe("demoClient series scope", () => {
  const seriesClient = () => {
    const dataset = defaultDemoDataset();
    dataset.calendarAccounts = [{ email: DEMO_ACCOUNT_ID, connectedAt: "2026-01-01T00:00:00Z", status: "connected" }];
    const occurrence = (id: string, day: string, seriesId: string): ScheduleEvent => ({
      id, seriesId, accountId: DEMO_ACCOUNT_ID, calendarId: "primary", title: "Standup",
      start: `${day}T09:00:00.000Z`, end: `${day}T09:30:00.000Z`, allDay: false, canEdit: true,
      location: "Old room", attendees: ["jane@example.com"],
    });
    dataset.scheduleEvents = [
      occurrence("w1", "2026-10-05", "series-1"),
      occurrence("w2", "2026-10-12", "series-1"),
      occurrence("other", "2026-10-06", "series-2"),
    ];
    return createDemoClient(dataset);
  };
  const listed = async (client: ReturnType<typeof createDemoClient>) =>
    (await client.listScheduleEvents("2026-10-01T00:00:00Z", "2026-11-01T00:00:00Z", "UTC")).events;
  const byId = (events: ScheduleEvent[], id: string) => events.find((event) => event.id === id)!;

  it("series update applies the edited fields and time shift to every occurrence, instance update only one", async () => {
    const client = seriesClient();
    const saved = await client.updateCalendarEvent({
      accountId: DEMO_ACCOUNT_ID, calendarId: "primary", eventId: "w1", title: "Standup moved",
      start: "2026-10-05T10:00:00.000Z", end: "2026-10-05T10:45:00.000Z", allDay: false,
      location: "New room", description: "Bring notes", attendees: ["bob@example.com"], scope: "series",
    });
    expect(saved.id).toBe("w1");
    const events = await listed(client);
    expect(byId(events, "w1")).toMatchObject({ title: "Standup moved", start: "2026-10-05T10:00:00.000Z", end: "2026-10-05T10:45:00.000Z", location: "New room", description: "Bring notes", attendees: ["bob@example.com"] });
    expect(byId(events, "w2")).toMatchObject({ title: "Standup moved", start: "2026-10-12T10:00:00.000Z", end: "2026-10-12T10:45:00.000Z", location: "New room", attendees: ["bob@example.com"] });
    expect(byId(events, "other")).toMatchObject({ title: "Standup", start: "2026-10-06T09:00:00.000Z", location: "Old room" });

    await client.updateCalendarEvent({
      accountId: DEMO_ACCOUNT_ID, calendarId: "primary", eventId: "w2", title: "Only this week",
      start: "2026-10-12T10:00:00.000Z", end: "2026-10-12T10:45:00.000Z", allDay: false,
      location: "New room", description: "Bring notes", attendees: ["bob@example.com"],
    });
    const afterInstance = await listed(client);
    expect(byId(afterInstance, "w2").title).toBe("Only this week");
    expect(byId(afterInstance, "w1").title).toBe("Standup moved");
  });

  it("series recurrence returns the demo monthly rule for a known series and nothing otherwise", async () => {
    const client = seriesClient();
    await expect(client.calendarSeriesRecurrence(DEMO_ACCOUNT_ID, "primary", "series-1"))
      .resolves.toEqual(["RRULE:FREQ=MONTHLY;BYDAY=3MO"]);
    await expect(client.calendarSeriesRecurrence(DEMO_ACCOUNT_ID, "primary", "series-unknown"))
      .resolves.toEqual([]);
    await expect(client.calendarSeriesRecurrence(DEMO_ACCOUNT_ID, "other-calendar", "series-1"))
      .resolves.toEqual([]);
  });

  it("series delete removes every occurrence of the series, instance delete only one", async () => {
    const client = seriesClient();
    const events = await listed(client);
    await client.deleteCalendarEvent(byId(events, "w1"), "series");
    expect((await listed(client)).map((event) => event.id)).toEqual(["other"]);
    await client.deleteCalendarEvent(byId(await listed(client), "other"));
    expect(await listed(client)).toEqual([]);
  });

  it("following delete removes the chosen and later occurrences while keeping earlier ones", async () => {
    const dataset = defaultDemoDataset();
    dataset.calendarAccounts = [{ email: DEMO_ACCOUNT_ID, connectedAt: "2026-01-01T00:00:00Z", status: "connected" }];
    const occurrence = (id: string, day: string, seriesId: string): ScheduleEvent => ({
      id, seriesId, accountId: DEMO_ACCOUNT_ID, calendarId: "primary", title: "Standup",
      start: `${day}T09:00:00.000Z`, end: `${day}T09:30:00.000Z`, allDay: false, canEdit: true,
    });
    dataset.scheduleEvents = [
      occurrence("w1", "2026-10-05", "series-1"),
      occurrence("w2", "2026-10-12", "series-1"),
      occurrence("w3", "2026-10-19", "series-1"),
      occurrence("other", "2026-10-15", "series-2"),
    ];
    const client = createDemoClient(dataset);
    await client.deleteCalendarEvent(byId(await listed(client), "w2"), "following");
    expect((await listed(client)).map((event) => event.id)).toEqual(["w1", "other"]);
  });
});

describe("demoClient contact groups", () => {
  it("seeds the showcase with a group of saved contacts", async () => {
    const client = createDemoClient(buildShowcaseDataset(new Date("2026-10-07T12:00:00Z")));
    const [group] = await client.listContactGroups();
    if (!group) throw new Error("Expected a contact group");
    expect(group.name).toBe("Key accounts");
    expect(group.memberIds).toEqual(["contact:marcus@brightwater.example", "contact:priya@harborlight.example"]);
  });
});

describe("demoClient contact group styles", () => {
  it("creates and updates a group's color and icon, mirroring the backend's checks", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const plain = await client.createContactGroup("Plain");
    expect(plain).toMatchObject({ color: null, icon: null });

    const created = await client.createContactGroup("Board", [], [], { color: "teal", icon: "briefcase" });
    expect(created).toMatchObject({ name: "Board", color: "teal", icon: "briefcase" });

    const updated = await client.updateContactGroup(created.id, { name: "Directors", color: "", icon: "crown" });
    expect(updated).toMatchObject({ name: "Directors", color: null, icon: "crown" });
    expect((await client.listContactGroupRecipients()).find((group) => group.id === created.id)).toMatchObject({ color: null, icon: "crown" });

    await expect(client.updateContactGroup(created.id, { name: "Directors", color: "#ff0000", icon: null })).rejects.toThrow("color");
    await expect(client.createContactGroup("Odd", [], [], { icon: "users" })).rejects.toThrow("icon");
    expect((await client.listContactGroups()).map((group) => group.name)).not.toContain("Odd");
  });
});

describe("demoClient task attachment edge cases", () => {
  it("treats empty string taskId as a literal filter instead of all tasks", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const task = await client.createTask({
      accountId: DEMO_ACCOUNT_ID, threadId: null, subjectSnapshot: null, title: "File", kind: "action",
    });
    await client.addTaskAttachment(task.id, new File(["hi"], "hi.txt", { type: "text/plain" }));
    expect(await client.listTaskAttachments()).toHaveLength(1);
    expect(await client.listTaskAttachments("")).toEqual([]);
  });

  it("does not duplicate attachments when retrying an already-completed email task", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const req = {
      accountId: DEMO_ACCOUNT_ID, threadId: "welcome", sourceMessageId: "welcome-message",
      subjectSnapshot: "Welcome", title: "Reviewed", kind: "action" as const,
      attachments: [{ messageId: "welcome-message", attachmentId: "demo-guide" }],
    };
    const first = await client.createTask(req, { completed: true });
    const second = await client.createTask(req, { completed: true });
    expect(second.id).toBe(first.id);
    expect(await client.listTaskAttachments(first.id)).toHaveLength(1);
  });
});

describe("demo Microsoft calendars", () => {
  it("adds a Microsoft calendar alongside a Google calendar", async () => {
    const client = createDemoClient(defaultDemoDataset());

    const microsoft = await client.addCalendarAccount(undefined, "microsoft");
    expect(microsoft.provider).toBe("microsoft");
    expect(microsoft.email).toBe("demo-outlook@outlook.com");

    const google = await client.addCalendarAccount();
    expect(google.provider).toBe("google");

    const accounts = await client.listCalendarAccounts();
    expect(accounts.map((account) => account.email)).toEqual(
      expect.arrayContaining([microsoft.email, google.email]),
    );
    const options = (await client.listCalendarOptions()).calendars;
    expect(options).toEqual(expect.arrayContaining([
      expect.objectContaining({
        id: `ms-cal-${microsoft.email}`, accountId: microsoft.email, name: "Calendar",
        primary: true, selected: true, writable: true,
      }),
      expect.objectContaining({ id: google.email, accountId: google.email, primary: true, selected: true }),
    ]));
  });

  it("lists Microsoft calendar usage and protects an in-use Entra client from deletion", async () => {
    const client = createDemoClient(defaultDemoDataset());
    const saved = await client.saveMicrosoftOAuthClient("ms-client-1", "common", "Contoso Entra");
    expect(saved.calendarAccounts).toEqual([]);

    const microsoft = await client.addCalendarAccount("ms-client-1", "microsoft");
    expect(microsoft.oauthClientName).toBe("Contoso Entra");

    const clients = await client.listMicrosoftOAuthClients();
    expect(clients.find((client) => client.clientId === "ms-client-1")?.calendarAccounts)
      .toEqual([microsoft.email]);
    await expect(client.deleteMicrosoftOAuthClient("ms-client-1")).rejects.toThrow("still used by");

    await client.removeCalendarAccount(microsoft.email);
    await client.deleteMicrosoftOAuthClient("ms-client-1");
    expect(await client.listMicrosoftOAuthClients()).toEqual([]);
  });

  it("reconnects a Microsoft calendar with the Entra client name, then back to the default", async () => {
    const client = createDemoClient(defaultDemoDataset());
    await client.saveMicrosoftOAuthClient("ms-client-1", "common", "Contoso Entra");
    const microsoft = await client.addCalendarAccount(undefined, "microsoft");
    expect(microsoft.oauthClientName).toBeNull();

    const reconnected = await client.reconnectCalendarAccount(microsoft.email, { oauthClientId: "ms-client-1" });
    expect(reconnected.oauthClientName).toBe("Contoso Entra");

    const cleared = await client.reconnectCalendarAccount(microsoft.email, { useDefaultClient: true });
    expect(cleared.oauthClientId).toBeNull();
    expect(cleared.oauthClientName).toBeNull();
  });
});
