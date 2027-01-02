import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import type { MailClient } from "./clientTypes";

let client: MailClient;

beforeAll(async () => {
  // The native client is chosen when the module loads.
  Object.defineProperty(window, "__TAURI_INTERNALS__", { value: {}, configurable: true });
  client = (await import("./client")).mailClient;
});

describe("native AI request payloads", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue({});
  });

  const sent = (command: string) => vi.mocked(invoke).mock.calls.find(([name]) => name === command)?.[1];

  it("passes the reviewed reply profile to the native command", async () => {
    const context = { subject: "Hello", messages: [] };
    const profile = { aboutYou: "Designer", reviewInstructions: "Be concise" };
    await client.generateReply(context, "Decline", "openai", "model", null, "default", profile);
    expect(sent("ai_generate_reply")).toEqual({ context, instruction: "Decline", profile, config: { provider: "openai", model: "model", endpoint: null, reasoning: "default", control: { requestId: expect.any(String), price: null } } });
  });

  it("reads one task by id through the native command", async () => {
    vi.mocked(invoke).mockResolvedValueOnce({ id: "task-1", title: "Send the contract" });
    expect(await client.getTask("task-1")).toEqual({ id: "task-1", title: "Send the contract" });
    expect(invoke).toHaveBeenLastCalledWith("get_task", { id: "task-1" });
    vi.mocked(invoke).mockResolvedValueOnce(null);
    expect(await client.getTask("missing-task")).toBeNull();
  });

  it("scopes a mailbox refresh to its account while keeping global refresh available", async () => {
    await client.sync({ accountId: "work@example.com" });
    expect(invoke).toHaveBeenLastCalledWith("sync_account", { accountId: "work@example.com", catchUp: false });
    await client.sync();
    expect(invoke).toHaveBeenLastCalledWith("sync_account", { accountId: undefined, catchUp: false });
  });

  it("tells the native app which account is on screen", async () => {
    await client.prioritizeAccount("work@example.com");
    expect(invoke).toHaveBeenLastCalledWith("prioritize_account", { accountId: "work@example.com" });
  });

  it("opens native single-note import without accepting a filesystem path", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(null);
    expect(await client.importNoteFile()).toBeNull();
    expect(invoke).toHaveBeenCalledWith("import_note_file", undefined);
  });

  it("routes diagnostic reads and local diagnostic controls to the native commands", async () => {
    await client.aiDiagnostics();
    await client.setAiDiagnosticCapture(true);
    await client.setAiDiagnosticCapture(false);
    await client.clearAiDiagnostics();
    await client.openLogsFolder();
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["ai_diagnostics", undefined],
      ["set_ai_diagnostic_capture", { enabled: true }],
      ["set_ai_diagnostic_capture", { enabled: false }],
      ["clear_ai_diagnostics", undefined],
      ["open_logs_folder", undefined],
    ]);
  });

  it("forwards the reasoning switch for fast-tier work", async () => {
    await client.summarizeThread("thread-1", "fireworks", "fast", null, "off");
    expect(sent("ai_summarize_thread")).toEqual({ threadId: "thread-1", config: { provider: "fireworks", model: "fast", endpoint: null, reasoning: "off", control: { requestId: expect.any(String), price: null } } });

    const context = { subject: "Hello", messages: [] };
    await client.generateReply(context, "", "fireworks", "fast", null, "off");
    expect(sent("ai_generate_reply")).toEqual({ context, instruction: "", config: { provider: "fireworks", model: "fast", endpoint: null, reasoning: "off", control: { requestId: expect.any(String), price: null } } });

    await client.enrichContact("contact-1", "fireworks", "fast", null, ["role"], false, undefined, "off");
    expect(sent("ai_enrich_contact")).toMatchObject({ id: "contact-1", emptyFields: ["role"], config: { model: "fast", reasoning: "off" } });
  });

  it("asks for the model's default reasoning when the caller does not say", async () => {
    await client.summarizeThread("thread-1", "fireworks", "model", null);
    await client.generateReply({ subject: "Hello", messages: [] }, "", "fireworks", "model", null);
    await client.enrichContact("contact-1", "fireworks", "model", null, ["role"]);
    for (const command of ["ai_summarize_thread", "ai_generate_reply", "ai_enrich_contact"]) {
      expect(sent(command)).toMatchObject({ config: { reasoning: "default" } });
    }
  });

  it("nests the meeting brief invocation options under config", async () => {
    const reference = { version: 1 as const, kind: "event" as const, id: "evt", account: "me@example.com", calendar: "work" };
    await client.prepareMeetingBrief(reference, null, null, "rev-1", "openai", "gpt-4o", null, "off");
    expect(sent("prepare_meeting_brief")).toEqual({ reference, mailScope: null, selection: null, expectedPayloadRevision: "rev-1", config: { provider: "openai", model: "gpt-4o", endpoint: null, reasoning: "off", control: { requestId: expect.any(String), price: null } } });
  });
});

describe("native account requests", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue({});
  });

  it("passes optional contextual ranking separately from legacy autocomplete and group mutations", async () => {
    await client.listContactSuggestions("me@example.com", "bob", 8);
    expect(invoke).toHaveBeenLastCalledWith("list_contact_suggestions", { accountId: "me@example.com", query: "bob", limit: 8 });
    const context = { seeds: ["alice@example.com"], excluded: ["alice@example.com"] };
    await client.listContactSuggestions("me@example.com", "bob", 8, context);
    expect(invoke).toHaveBeenLastCalledWith("list_contact_suggestions", { accountId: "me@example.com", query: "bob", limit: 8, ...context });
    await client.rankContactGroupCandidates("team", ["alice"], ["new@example.com"]);
    expect(invoke).toHaveBeenLastCalledWith("rank_contact_group_candidates", { groupId: "team", selectedIds: ["alice"], emails: ["new@example.com"] });
  });

  it("reads and saves device-local recording settings through their own commands", async () => {
    await client.recordingSettings();
    expect(invoke).toHaveBeenLastCalledWith("recording_settings", undefined);
    const settings = {
      recordMeetings: true, microphoneDeviceUid: null, transcriptionEngine: "auto" as const, transcriptionModel: "accurate" as const, transcriptionLanguage: null, transcribeDuringMeetings: false, keepAudio: "days30" as const, offerToRecord: true, showUpcomingMeetingsInTray: true, trayNextMeetingTitle: "titleAndTime" as const, remindToTell: false, summarizeWithAi: false, includeMyNotes: false, attachTranscript: false, consentAcknowledged: true,
      customVocabulary: [], cloudTranscriptionEnabled: false, cloudTranscriptionDisclosureAcknowledged: false, cloudTranscriptionDefault: false, cloudTranscriptionProvider: null, cloudTranscriptionModel: "microsoft/mai-transcribe-2", cloudTranscriptionEndpoint: null, cloudTranscriptionDiarize: true,
    };
    await client.setRecordingSettings(settings);
    expect(invoke).toHaveBeenLastCalledWith("set_recording_settings", { settings });
  });

  it("calls each meeting recording command with the native contract's names and arguments", async () => {
    const eventRef = { version: 1 as const, kind: "event" as const, id: "evt", account: "me@example.com", calendar: "work" };
    const calls: [() => Promise<unknown>, string, Record<string, unknown> | undefined][] = [
      [() => client.recordingCapabilities(), "recording_capabilities", undefined],
      [() => client.recordingInputDevices(), "recording_input_devices", undefined],
      [() => client.openSystemAudioSettings(), "open_system_audio_settings", undefined],
      [() => client.recordingStatus(), "recording_status", undefined],
      [() => client.startRecording({ eventRef, title: "Weekly Sync" }), "recording_start", { eventRef, title: "Weekly Sync" }],
      [() => client.startRecording({ eventRef: null, title: "Meeting at 3:04 PM" }), "recording_start", { eventRef: null, title: "Meeting at 3:04 PM" }],
      [() => client.continueRecording("r1"), "recording_continue", { recordingId: "r1" }],
      [() => client.pauseRecording(), "recording_pause", undefined],
      [() => client.resumeRecording(), "recording_resume", undefined],
      [() => client.stopRecording(), "recording_stop", undefined],
      [() => client.listRecordings(eventRef), "list_recordings", { eventRef }],
      [() => client.deleteRecording("r1"), "delete_recording", { id: "r1" }],
      [() => client.dismissRecordingReview("r1"), "dismiss_recording_review", { id: "r1" }],
      [() => client.deleteRecordingAudio("r1"), "delete_recording_audio", { id: "r1" }],
      [() => client.recordingsUsage(), "recordings_usage", undefined],
      [() => client.deleteAllRecordingAudio(), "delete_all_recording_audio", undefined],
      [() => client.deleteAllRecordings(), "delete_all_recordings", undefined],
      [() => client.requestRecordingPermissions(), "request_recording_permissions", undefined],
      [() => client.confirmRecordingQuit(), "recording_confirm_quit", undefined],
      [() => client.suggestRecordingVocabulary(), "suggest_recording_vocabulary", undefined],
      [() => client.cloudTranscribeRecording("r1", "openrouter", "microsoft/mai-transcribe-2", null, true), "cloud_transcribe_recording", { id: "r1", provider: "openrouter", model: "microsoft/mai-transcribe-2", endpoint: null, diarize: true }],
    ];
    for (const [call, command, args] of calls) {
      await call();
      expect(invoke).toHaveBeenLastCalledWith(command, args);
    }
  });

  it("reads meeting preparation context with an optional mail scope", async () => {
    const reference = { version: 1 as const, kind: "event" as const, id: "evt", account: "me@example.com", calendar: "work" };
    await client.meetingContext(reference);
    expect(invoke).toHaveBeenLastCalledWith("meeting_context", { reference, mailScope: null });
    await client.meetingContext(reference, ["other@example.com"]);
    expect(invoke).toHaveBeenLastCalledWith("meeting_context", { reference, mailScope: ["other@example.com"] });
    await client.meetingReadiness([reference]);
    expect(invoke).toHaveBeenLastCalledWith("meeting_readiness", { references: [reference], mailScope: null });
    const entry = { event: reference, time: "3:00pm", attendees: [], name: "Sync", linkNote: false };
    await client.reserveMeetingPrep("2026-11-16", "v1", entry);
    expect(invoke).toHaveBeenLastCalledWith("reserve_meeting_prep", { date: "2026-11-16", expected: "v1", entry });
    const accepted = { date: "2026-11-16", meeting: "Sync", items: [{ kind: "task" as const, text: "Send" }] };
    await client.saveMeetingFollowThrough(reference, { noteId: "n" }, "v1", "op", accepted);
    expect(invoke).toHaveBeenLastCalledWith("save_meeting_follow_through", { reference, destination: { noteId: "n" }, expectedRevision: "v1", operationId: "op", accepted });
    await client.undoMeetingFollowThrough("op");
    expect(invoke).toHaveBeenLastCalledWith("undo_meeting_follow_through", { operationId: "op" });
    const handoff = { handoffId: "h", account: "me@example.com", mode: "new" as const, sourceId: null, to: "a@example.org", cc: "", subject: "S", body: "B" };
    await client.draftHandoff(handoff);
    expect(invoke).toHaveBeenLastCalledWith("draft_handoff", { handoff });
    await client.draftHandoffStatus("h");
    expect(invoke).toHaveBeenLastCalledWith("draft_handoff_status", { handoffId: "h" });
    await client.dailyPlan("2026-11-16");
    // The plan's day starts at local midnight, so check-ins count from then.
    expect(invoke).toHaveBeenLastCalledWith("daily_plan", { date: "2026-11-16", dayStart: new Date(2026, 10, 16).toISOString() });
    // A suggestion after sending reads the user's local day the same way.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 10, 16, 15, 30));
    try { await client.suggestTaskForOutbox("send-1"); } finally { vi.useRealTimers(); }
    expect(invoke).toHaveBeenLastCalledWith("suggest_task_for_outbox", { outboxId: "send-1", date: "2026-11-16", dayStart: new Date(2026, 10, 16).toISOString() });
    await client.linkTaskToOutbox("send-1", "t1");
    expect(invoke).toHaveBeenLastCalledWith("link_task_to_outbox", { outboxId: "send-1", taskId: "t1" });
    const additions = [{ kind: "newTask" as const, title: "Draft memo" }];
    const addition = additions[0];
    if (!addition) throw new Error("expected a daily plan addition");
    await client.addToDailyPlan("2026-11-16", null, additions);
    expect(invoke).toHaveBeenLastCalledWith("add_to_daily_plan", { date: "2026-11-16", expected: null, additions });
    await client.removeFromDailyPlan("2026-11-16", "v2", "key");
    expect(invoke).toHaveBeenLastCalledWith("remove_from_daily_plan", { date: "2026-11-16", expected: "v2", key: "key" });
    const changes = { items: [{ kind: "add" as const, addition, carried: "2026-11-13" }], remove: ["task:t1"], notToday: [] };
    await client.saveDailyPlan("2026-11-16", "v3", "op-1", changes);
    expect(invoke).toHaveBeenLastCalledWith("save_daily_plan", { date: "2026-11-16", expected: "v3", operationId: "op-1", changes });
    await client.undoDailyPlanSave("2026-11-16", "op-1");
    expect(invoke).toHaveBeenLastCalledWith("undo_daily_plan_save", { date: "2026-11-16", operationId: "op-1" });
    await client.planSources("2026-11-16", "starredMail");
    expect(invoke).toHaveBeenLastCalledWith("plan_sources", { date: "2026-11-16", source: "starredMail", accountId: null, cursor: null });
    await client.planSources("2026-11-16", "tasks", "me@example.com", "50");
    expect(invoke).toHaveBeenLastCalledWith("plan_sources", { date: "2026-11-16", source: "tasks", accountId: "me@example.com", cursor: "50" });
  });

  it("checks meeting guests through the event's calendar account", async () => {
    const request = { eventId: "meeting", accountId: "work@example.com", calendarId: "team", attendees: ["guest@example.com"],
      rangeStart: "2099-09-21T00:00:00Z", rangeEnd: "2099-09-28T00:00:00Z",
      preferences: { timeZone: "UTC", workingWindows: [], defaultDurationMinutes: 30, slotIncrementMinutes: 15, driveTimeBufferMinutes: 0, minimumNoticeMinutes: 60, meetingBreakMinutes: 0, maxMeetingsPerDay: 0 } };
    await client.meetingAvailability(request);
    expect(invoke).toHaveBeenCalledWith("meeting_availability", { request });
  });

  it("reads Gmail signatures and saves the reviewed import through distinct commands", async () => {
    await client.listGmailSignatures("me@example.com");
    const signature = { id: "gmail", name: "Gmail", html: "<p>Alex</p>", text: "Alex" };
    await client.importGmailSignature("me@example.com", signature, true);
    expect(invoke).toHaveBeenCalledWith("list_gmail_signatures", { account: "me@example.com" });
    expect(invoke).toHaveBeenCalledWith("import_gmail_signature", { account: "me@example.com", signature, useAsDefault: true });
  });

  it("probes each mail endpoint through its own certificate command", async () => {
    await client.probeImapCertificate("incoming.example.com", 993, "implicit_tls");
    await client.probeSmtpCertificate("outgoing.example.com", 587, "start_tls");
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["probe_imap_certificate", { host: "incoming.example.com", port: 993, security: "implicit_tls" }],
      ["probe_smtp_certificate", { host: "outgoing.example.com", port: 587, security: "start_tls" }],
    ]);
  });

  it("forwards independent IMAP and SMTP pins on test and save", async () => {
    const request = {
      email: "me@example.com", imapHost: "incoming.example.com", imapPort: 993,
      imapSecurity: "implicit_tls" as const, imapUsername: "incoming", imapPassword: "secret",
      smtpHost: "outgoing.example.com", smtpPort: 587, smtpSecurity: "start_tls" as const,
      smtpUsername: "outgoing", smtpPassword: null, imapPinnedFingerprint: "incoming-pin",
      smtpPinnedFingerprint: "outgoing-pin", labelStorage: "folders" as const, labelContainer: "Labels",
    };
    await client.testAndSaveImapAccount(request);
    expect(vi.mocked(invoke)).toHaveBeenCalledWith("test_and_save_imap_account", { request });
  });

  it("names the mail provider a new account signs in through", async () => {
    await client.addAccount("gmail");
    expect(vi.mocked(invoke).mock.calls.find(([name]) => name === "add_account")?.[1]).toEqual({ provider: "gmail" });
    await client.addAccount("gmail", "org-client-1");
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === "add_account")[1]?.[1]).toEqual({
      provider: "gmail",
      oauthClientId: "org-client-1",
    });
  });

  it("routes Google OAuth client management and calendar client bindings to native commands", async () => {
    vi.mocked(invoke).mockClear();
    await client.listGoogleOAuthClients();
    await client.pickGoogleOAuthClientFile();
    await client.saveStagedGoogleOAuthClient("Acme");
    await client.cancelStagedGoogleOAuthClient();
    await client.renameGoogleOAuthClient("cid", "Acme 2");
    await client.deleteGoogleOAuthClient("cid");
    await client.addCalendarAccount("cid");
    await client.reconnectCalendarAccount("me@example.com", { useDefaultClient: true });

    expect(invoke).toHaveBeenCalledWith("list_google_oauth_clients", undefined);
    expect(invoke).toHaveBeenCalledWith("pick_google_oauth_client_file", undefined);
    expect(invoke).toHaveBeenCalledWith("save_staged_google_oauth_client", { displayName: "Acme" });
    expect(invoke).toHaveBeenCalledWith("cancel_staged_google_oauth_client", undefined);
    expect(invoke).toHaveBeenCalledWith("rename_google_oauth_client", { clientId: "cid", displayName: "Acme 2" });
    expect(invoke).toHaveBeenCalledWith("delete_google_oauth_client", { clientId: "cid" });
    expect(invoke).toHaveBeenCalledWith("add_calendar_account", { oauthClientId: "cid" });
    expect(invoke).toHaveBeenCalledWith("reconnect_calendar_account", {
      email: "me@example.com",
      useDefaultClient: true,
    });
  });

  it("names the Microsoft calendar provider when adding a calendar account", async () => {
    vi.mocked(invoke).mockClear();
    await client.addCalendarAccount(undefined, "microsoft");
    await client.addCalendarAccount("ms-cid", "microsoft");
    expect(invoke).toHaveBeenCalledWith("add_calendar_account", { provider: "microsoft" });
    expect(invoke).toHaveBeenCalledWith("add_calendar_account", { oauthClientId: "ms-cid", provider: "microsoft" });
  });

  it("activates the saved IMAP account through its setup completion command", async () => {
    await client.finishImapAccountSetup("me@example.com");
    expect(invoke).toHaveBeenCalledWith("finish_imap_account_setup", { email: "me@example.com" });
  });
});


describe("native inbox-assistants contract", () => {
  it("routes inbox assistant reads, configuration, runs, and proposal resolutions to registered native commands", async () => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue({});
    const config = {
      agentId: "stale_reads" as const,
      enabled: true,
      ageDays: 7,
      maxThreadsPerRun: 15,
      includeStarred: false,
      accountId: null,
      scheduleHours: 24,
    };
    const aiConfig = { provider: "openai" as const, model: "gpt-4o", fastModel: "gpt-4o-mini", endpoint: null, reasoning: "default" as const };
    await client.getInboxAgentsSnapshot("you@example.com");
    await client.setInboxAgentRunnerEnabled(false);
    await client.updateInboxAgentConfig(config);
    await client.runInboxAgent("stale_reads", aiConfig, "you@example.com");
    await client.runEnabledInboxAgents(aiConfig, "you@example.com");
    await client.resolveInboxAgentProposal("prop-1", "accepted");
    await client.syncInboxAgentAiConfig(aiConfig);
    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["get_inbox_agents_snapshot", { accountId: "you@example.com" }],
      ["set_inbox_agent_runner_enabled", { enabled: false }],
      ["update_inbox_agent_config", { config }],
      ["run_inbox_agent", { agentId: "stale_reads", aiConfig, accountId: "you@example.com" }],
      ["run_enabled_inbox_agents", { aiConfig, accountId: "you@example.com" }],
      ["resolve_inbox_agent_proposal", { id: "prop-1", stateValue: "accepted" }],
      ["sync_inbox_agent_ai_config", { aiConfig }],
    ]);
  });

  it("forwards meeting recap and ad-hoc follow-through calls to native commands", async () => {
    await client.latestTranscribedRecording();
    await client.recordingReviewContext("rec-1");
    await client.saveAdhocFollowThrough("2026-11-16", "2:15 PM", "r1", "op-1", {
      date: "2026-11-16",
      meeting: "Ad-hoc chat",
      summary: "Aligned.",
      items: [{ kind: "decision", text: "Ship" }],
      recordingId: "rec-1",
      attachTranscript: true,
    });
    await client.summarizeRecording("rec-1", "openai", "gpt-4o", null, "default", true, { startMs: 0, endMs: 60_000 }, "Lead with decisions.");

    const calls = vi.mocked(invoke).mock.calls;
    expect(calls.slice(0, 3)).toEqual([
      ["latest_transcribed_recording", undefined],
      ["recording_review_context", { id: "rec-1" }],
      ["save_adhoc_follow_through", {
        date: "2026-11-16",
        timeLabel: "2:15 PM",
        expectedRevision: "r1",
        operationId: "op-1",
        accepted: {
          date: "2026-11-16",
          meeting: "Ad-hoc chat",
          summary: "Aligned.",
          items: [{ kind: "decision", text: "Ship" }],
          recordingId: "rec-1",
          attachTranscript: true,
        },
      }],
    ]);
    expect(calls[3]?.[0]).toBe("summarize_recording");
    expect(calls[3]?.[1]).toEqual({
      id: "rec-1",
      options: {
        includeMyNotes: true,
        range: { startMs: 0, endMs: 60_000 },
        summaryInstructions: "Lead with decisions.",
      },
      config: {
        provider: "openai",
        model: "gpt-4o",
        endpoint: null,
        reasoning: "default",
        control: { requestId: expect.any(String), price: null },
      },
    });

    await client.saveAdhocFollowThrough("2026-11-16", "2:15 PM", null, "op-2", {
      date: "2026-11-16",
      meeting: "Ad-hoc chat",
      items: [{ kind: "decision", text: "Ship" }],
    }, true);
    expect(calls[4]).toEqual(["save_adhoc_follow_through", {
      date: "2026-11-16",
      timeLabel: "2:15 PM",
      expectedRevision: null,
      operationId: "op-2",
      accepted: {
        date: "2026-11-16",
        meeting: "Ad-hoc chat",
        items: [{ kind: "decision", text: "Ship" }],
      },
      linkNote: true,
    }]);
  });

  it("forwards organization join code stage and export calls to native OAuth commands", async () => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValueOnce({
      clientId: "org-1.apps.googleusercontent.com",
      suggestedName: "Acme Org",
      projectId: "acme",
      alreadyExists: false,
      channelNotice: null,
    });
    vi.mocked(invoke).mockResolvedValueOnce("TSORG1-exported");

    await client.stageGoogleOAuthOrgCode("TSORG1-sample");
    await client.exportGoogleOAuthOrgCode("org-1.apps.googleusercontent.com");
    await client.exportGoogleOAuthOrgCode("org-1.apps.googleusercontent.com", "Acme");

    vi.mocked(invoke).mockResolvedValue([]);
    await client.listOrgSubscriptions();
    await client.pollOrgSubscriptionNow("org-1");
    await client.unsubscribeOrgChannel("org-1");
    await client.listManagedOrgChannels();
    vi.mocked(invoke).mockResolvedValueOnce("c3ludGhldGlj");
    const logoPngBase64 = await client.pickOrganizationLogo();
    expect(logoPngBase64).toBe("c3ludGhldGlj");
    await client.createManagedOrgChannel({
      orgName: "Acme",
      logoPngBase64: logoPngBase64 ?? undefined,
      clientIds: ["c1"],
      encrypted: true,
      sourceKind: "https",
      httpsUrl: "https://config.acme.example/org.cbor",
    });
    await client.publishManagedOrgChannel("org-1", ["c1"], true);
    await client.exportManagedOrgJoinCode("org-1", true);
    await client.exportManagedOrgJoinCode("org-1", false);
    await client.deleteManagedOrgChannel("org-1");

    expect(vi.mocked(invoke).mock.calls).toEqual([
      ["stage_google_oauth_org_code", { code: "TSORG1-sample" }],
      ["export_google_oauth_org_code", { clientId: "org-1.apps.googleusercontent.com" }],
      ["export_google_oauth_org_code", { clientId: "org-1.apps.googleusercontent.com", orgName: "Acme" }],
      ["list_org_subscriptions", undefined],
      ["poll_org_subscription_now", { orgId: "org-1" }],
      ["unsubscribe_org_channel", { orgId: "org-1" }],
      ["list_managed_org_channels", undefined],
      ["pick_organization_logo", undefined],
      [
        "create_managed_org_channel",
        {
          request: {
            orgName: "Acme",
            logoPngBase64: "c3ludGhldGlj",
            clientIds: ["c1"],
            encrypted: true,
            sourceKind: "https",
            httpsUrl: "https://config.acme.example/org.cbor",
          },
        },
      ],
      ["publish_managed_org_channel", { orgId: "org-1", clientIds: ["c1"], rotateSigningKey: true }],
      ["export_managed_org_join_code", { orgId: "org-1", includeInlineOauth: true }],
      ["export_managed_org_join_code", { orgId: "org-1", includeInlineOauth: false }],
      ["delete_managed_org_channel", { orgId: "org-1" }],
    ]);
  });
});

describe("native task attachment requests", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    vi.mocked(invoke).mockResolvedValue({});
  });

  it("splits mail attachment refs out of create_task's request body", async () => {
    const attachments = [{ messageId: "m1", attachmentId: "a1" }];
    await client.createTask({
      accountId: "you@example.com", threadId: "t1", sourceMessageId: "m1", subjectSnapshot: "Board",
      title: "Review minutes", kind: "action", attachments,
    });
    expect(invoke).toHaveBeenLastCalledWith("create_task", {
      request: {
        accountId: "you@example.com", threadId: "t1", sourceMessageId: "m1", subjectSnapshot: "Board",
        title: "Review minutes", kind: "action",
      },
      attachments,
    });

    await client.createTask({
      accountId: "you@example.com", threadId: null, subjectSnapshot: null,
      title: "Standalone", kind: "action", attachments: [],
    });
    expect(invoke).toHaveBeenLastCalledWith("create_task", {
      request: {
        accountId: "you@example.com", threadId: null, subjectSnapshot: null,
        title: "Standalone", kind: "action",
      },
    });
  });

  it("sends raw bytes and percent-encoded headers for task_attachment_add", async () => {
    const file = new File([new Uint8Array([1, 2, 3])], "Draft — Q4.pdf", { type: "application/pdf" });
    await client.addTaskAttachment("task/1", file);
    expect(invoke).toHaveBeenLastCalledWith(
      "task_attachment_add",
      new Uint8Array([1, 2, 3]),
      {
        headers: {
          "x-task-id": encodeURIComponent("task/1"),
          "x-file-name": encodeURIComponent("Draft — Q4.pdf"),
          "x-file-type": encodeURIComponent("application/pdf"),
        },
      },
    );
  });
});
