import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saveAiModel, saveAiProvider } from "./aiSettings";
import { mailClient } from "./data/client";
import type { MeetingRecording, RecordingSettings, RecordingStatus, ScheduleEvent } from "./domain";
import type { NoteReference } from "./noteEntities";
import type { RecordingEvents } from "./recordingEvents";
import { RECORDING_REMINDER } from "./recordingPolicy";
import { useMeetingRecording } from "./useMeetingRecording";

const bus = vi.hoisted(() => {
  const handlers = new Map<string, Set<(payload: unknown) => void>>();
  return {
    handlers,
    emit(name: string, payload: unknown) { for (const handler of handlers.get(name) ?? []) handler(payload); },
  };
});
vi.mock("./recordingEvents", async (original) => ({
  ...(await original<typeof import("./recordingEvents")>()),
  listenForRecordingEvent: (name: string, handler: (payload: unknown) => void) => {
    const set = bus.handlers.get(name) ?? new Set();
    set.add(handler);
    bus.handlers.set(name, set);
    return () => set.delete(handler);
  },
}));
const emit = <K extends keyof RecordingEvents>(name: K, payload: RecordingEvents[K]) => act(() => bus.emit(name, payload));

const settings = (overrides: Partial<RecordingSettings> = {}): RecordingSettings => ({
  recordMeetings: true, microphoneDeviceUid: null, transcriptionEngine: "auto", transcriptionModel: "fast", transcriptionLanguage: null, transcribeDuringMeetings: true, keepAudio: "days7", offerToRecord: true, showUpcomingMeetingsInTray: true, trayNextMeetingTitle: "titleAndTime", remindToTell: true,
  summarizeWithAi: false, includeMyNotes: false, attachTranscript: false, consentAcknowledged: true,
  customVocabulary: [], cloudTranscriptionEnabled: false, cloudTranscriptionDisclosureAcknowledged: false, cloudTranscriptionDefault: false,
  cloudTranscriptionProvider: null, cloudTranscriptionModel: "microsoft/mai-transcribe-2", cloudTranscriptionEndpoint: null, cloudTranscriptionDiarize: true,
  ...overrides,
});
const status = (overrides: Partial<RecordingStatus> = {}): RecordingStatus => ({
  state: "recording", recordingId: "r1", title: "Meeting at 3:04 PM", eventRef: null, elapsedMs: 0, tracks: [],
  systemAudio: { kind: "available" }, systemAudioSilentWarning: false, lastStopReason: null, ...overrides,
});
const idle = status({ state: "idle", recordingId: null, title: null });
const eventRef: NoteReference = { version: 1, kind: "event", id: "evt", account: "me@example.com", calendar: "work" };
const continuableRow = (overrides: Partial<MeetingRecording> = {}): MeetingRecording => ({
  id: "r-continued", eventRef, title: "Weekly Sync", startedAt: "2026-11-27T15:00:00Z", endedAt: "2026-11-27T15:18:00Z",
  durationMs: 18 * 60_000, state: "interrupted", error: null, audioDeleted: false, transcriptionPercent: null, continuable: true,
  tracks: [
    { track: "mic", state: "active", deviceName: "Mic", firstFrameOffsetMs: 0, error: null },
    { track: "system", state: "active", deviceName: null, firstFrameOffsetMs: 0, error: null },
  ],
  ...overrides,
});

function setup(saved: RecordingSettings = settings(), supported = true) {
  vi.spyOn(mailClient, "recordingCapabilities").mockResolvedValue({ supported, systemAudio: { kind: "available" }, speechAnalyzer: false });
  vi.spyOn(mailClient, "recordingStatus").mockResolvedValue(idle);
  vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(saved);
  const setSettings = vi.spyOn(mailClient, "setRecordingSettings").mockResolvedValue(undefined);
  const startRecording = vi.spyOn(mailClient, "startRecording").mockResolvedValue(status());
  const continueRecording = vi.spyOn(mailClient, "continueRecording").mockResolvedValue(status({ recordingId: "r-continued", eventRef, title: "Weekly Sync" }));
  const listRecordings = vi.spyOn(mailClient, "listRecordings").mockResolvedValue([]);
  const onNotice = vi.fn();
  const onOpenSettings = vi.fn();
  const onOpenMeeting = vi.fn();
  const hook = renderHook(() => useMeetingRecording({ onNotice, onOpenSettings, onOpenMeeting }));
  return { ...hook, onNotice, onOpenSettings, onOpenMeeting, setSettings, startRecording, continueRecording, listRecordings };
}

describe("useMeetingRecording", () => {
  beforeEach(() => bus.handlers.clear());
  afterEach(() => vi.restoreAllMocks());

  it("is unsupported and offers nothing where the device cannot record", async () => {
    const { result } = setup(settings(), false);
    await waitFor(() => expect(result.current.capabilities).not.toBeNull());
    expect(result.current.supported).toBe(false);
    expect(result.current.enabled).toBe(false);
    expect(bus.handlers.size).toBe(0);
    expect(mailClient.recordingStatus).not.toHaveBeenCalled();
  });

  it("is enabled only when Record Meetings is on", async () => {
    const off = setup(settings({ recordMeetings: false }));
    await waitFor(() => expect(off.result.current.supported).toBe(true));
    await waitFor(() => expect(mailClient.recordingSettings).toHaveBeenCalled());
    expect(off.result.current.enabled).toBe(false);
    off.unmount();
    const on = setup();
    await waitFor(() => expect(on.result.current.enabled).toBe(true));
  });

  it("starts an ad-hoc recording with no event and reminds participants", async () => {
    const { result, startRecording, onNotice } = setup();
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.startAdHoc());
    expect(startRecording).toHaveBeenCalledWith({ eventRef: null, title: expect.stringMatching(/^Meeting at \d{1,2}:\d{2}/) });
    expect(onNotice).toHaveBeenCalledWith({ message: RECORDING_REMINDER });
    expect(result.current.status.state).toBe("recording");
  });

  it("shows no reminder when Remind Me to Tell Participants is off", async () => {
    const { result, startRecording, onNotice } = setup(settings({ remindToTell: false }));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.startAdHoc());
    expect(startRecording).toHaveBeenCalled();
    expect(onNotice).not.toHaveBeenCalled();
  });

  it("asks for consent before the first start, and starts only once it is accepted", async () => {
    const { result, startRecording, setSettings, onNotice } = setup(settings({ consentAcknowledged: false }));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.startAdHoc());
    expect(result.current.consentPending).toBe(true);
    expect(startRecording).not.toHaveBeenCalled();

    await act(() => result.current.acceptConsent());
    expect(setSettings).toHaveBeenCalledWith(expect.objectContaining({ consentAcknowledged: true, recordMeetings: true }));
    expect(startRecording).toHaveBeenCalledOnce();
    expect(result.current.consentPending).toBe(false);
    expect(onNotice).toHaveBeenCalledWith({ message: RECORDING_REMINDER });
  });

  it("starts nothing when consent is cancelled", async () => {
    const { result, startRecording, setSettings } = setup(settings({ consentAcknowledged: false }));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.startAdHoc());
    act(() => result.current.cancelConsent());
    expect(result.current.consentPending).toBe(false);
    expect(startRecording).not.toHaveBeenCalled();
    expect(setSettings).not.toHaveBeenCalled();
  });

  it("opens Settings instead of starting while Record Meetings is off", async () => {
    const { result, startRecording, onOpenSettings } = setup(settings({ recordMeetings: false }));
    await waitFor(() => expect(result.current.supported).toBe(true));
    await act(() => result.current.startAdHoc());
    expect(onOpenSettings).toHaveBeenCalledOnce();
    expect(startRecording).not.toHaveBeenCalled();
  });

  it("reports a failed start", async () => {
    const { result, startRecording, onNotice } = setup();
    startRecording.mockRejectedValue(new Error("Microphone is busy"));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.startAdHoc());
    expect(onNotice).toHaveBeenCalledWith({ message: "Microphone is busy" });
    expect(result.current.status.state).toBe("idle");
  });

  it("follows the recorder's state events, and reads Recording rows again when one ends", async () => {
    const { result } = setup();
    await waitFor(() => expect(result.current.supported).toBe(true));
    await waitFor(() => expect(bus.handlers.get("recording-state")?.size).toBe(1));
    emit("recording-state", status({ elapsedMs: 5000 }));
    expect(result.current.status).toMatchObject({ state: "recording", elapsedMs: 5000 });
    const version = result.current.recordingsVersion;
    emit("recording-state", idle);
    expect(result.current.recordingsVersion).toBe(version + 1);
    emit("recordings-changed", { recordingId: "r1" });
    expect(result.current.recordingsVersion).toBe(version + 2);
  });

  it("explains a recording the app ended on its own", async () => {
    const { result, onNotice } = setup();
    await waitFor(() => expect(bus.handlers.get("recording-state")?.size).toBe(1));
    emit("recording-state", status());
    emit("recording-state", { ...idle, lastStopReason: "lowDisk" });
    expect(onNotice).toHaveBeenCalledWith({ message: expect.stringContaining("disk space") });
    expect(result.current.status.state).toBe("idle");
  });

  it("pauses, resumes, and stops through the recorder", async () => {
    const { result } = setup();
    await waitFor(() => expect(result.current.enabled).toBe(true));
    vi.spyOn(mailClient, "pauseRecording").mockResolvedValue(status({ state: "paused" }));
    vi.spyOn(mailClient, "resumeRecording").mockResolvedValue(status());
    vi.spyOn(mailClient, "stopRecording").mockResolvedValue(idle);
    await act(() => result.current.pause());
    expect(result.current.status.state).toBe("paused");
    await act(() => result.current.resume());
    expect(result.current.status.state).toBe("recording");
    await act(() => result.current.stop());
    expect(result.current.status.state).toBe("idle");
  });

  it("handles menu bar commands: start runs the start flow, openSettings opens Settings, openMeeting opens the meeting", async () => {
    const { result, startRecording, onOpenSettings, onOpenMeeting } = setup(settings({ consentAcknowledged: false }));
    await waitFor(() => expect(bus.handlers.get("recording-tray-command")?.size).toBe(1));
    emit("recording-tray-command", { command: "openSettings" });
    expect(onOpenSettings).toHaveBeenCalledOnce();
    const meetingEvent: ScheduleEvent = {
      id: "m1",
      seriesId: null,
      uid: null,
      accountId: "me@example.com",
      calendarId: "work",
      title: "Coffee Chat",
      start: "2026-11-27T15:30:00Z",
      end: "2026-11-27T16:00:00Z",
      allDay: false,
      location: null,
      description: null,
      conferenceUrl: null,
      attendees: ["ann@example.org"],
      attendeeResponses: {},
      responseStatus: "accepted",
      canRespond: true,
      canEdit: false,
      sourceMessageId: null,
      sourceTaskId: null,
      sourcePlanKey: null,
      eventType: null,
      workingLocationType: null,
    };
    emit("recording-tray-command", { command: "openMeeting", meetingEvent });
    expect(onOpenMeeting).toHaveBeenCalledWith(meetingEvent);
    emit("recording-tray-command", { command: "start" });
    await waitFor(() => expect(result.current.consentPending).toBe(true));
    expect(startRecording).not.toHaveBeenCalled();
  });

  it("asks before quitting, and stops the recording only when confirmed", async () => {
    const { result } = setup();
    const confirm = vi.spyOn(mailClient, "confirmRecordingQuit").mockResolvedValue(undefined);
    await waitFor(() => expect(bus.handlers.get("recording-quit-requested")?.size).toBe(1));
    emit("recording-quit-requested", null);
    expect(result.current.quitRequested).toBe(true);
    act(() => result.current.cancelQuit());
    expect(result.current.quitRequested).toBe(false);
    expect(confirm).not.toHaveBeenCalled();
    emit("recording-quit-requested", null);
    await act(() => result.current.confirmQuit());
    expect(confirm).toHaveBeenCalledOnce();
    expect(result.current.quitRequested).toBe(false);
  });

  it("reads the settings again when Settings saves them", async () => {
    const { result } = setup(settings({ recordMeetings: false }));
    await waitFor(() => expect(result.current.supported).toBe(true));
    vi.mocked(mailClient.recordingSettings).mockResolvedValue(settings());
    const { announceRecordingSettingsChanged } = await import("./recordingEvents");
    act(() => announceRecordingSettingsChanged());
    await waitFor(() => expect(result.current.enabled).toBe(true));
  });

  it("prompts to continue a continuable recording for the event, and Continue calls continueRecording", async () => {
    const { result, startRecording, continueRecording, listRecordings, onNotice } = setup();
    const row = continuableRow();
    listRecordings.mockResolvedValue([row]);
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef, title: "Weekly Sync" }));
    expect(listRecordings).toHaveBeenCalledWith(eventRef);
    expect(result.current.continuePending).toEqual(row);
    expect(startRecording).not.toHaveBeenCalled();
    expect(continueRecording).not.toHaveBeenCalled();

    await act(() => result.current.continueInterrupted());
    expect(continueRecording).toHaveBeenCalledExactlyOnceWith("r-continued");
    expect(startRecording).not.toHaveBeenCalled();
    expect(result.current.continuePending).toBeNull();
    expect(result.current.status.state).toBe("recording");
    expect(onNotice).toHaveBeenCalledWith({ message: RECORDING_REMINDER });
  });

  it("Start New Instead starts the held request normally", async () => {
    const { result, startRecording, continueRecording, listRecordings } = setup();
    listRecordings.mockResolvedValue([continuableRow()]);
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef, title: "Weekly Sync" }));
    expect(result.current.continuePending).not.toBeNull();
    await act(() => result.current.startNewInstead());
    expect(startRecording).toHaveBeenCalledExactlyOnceWith({ eventRef, title: "Weekly Sync" });
    expect(continueRecording).not.toHaveBeenCalled();
    expect(result.current.continuePending).toBeNull();
  });

  it("cancelling the Continue choice starts nothing", async () => {
    const { result, startRecording, continueRecording, listRecordings } = setup();
    listRecordings.mockResolvedValue([continuableRow()]);
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef, title: "Weekly Sync" }));
    expect(result.current.continuePending).not.toBeNull();
    act(() => result.current.cancelContinue());
    expect(result.current.continuePending).toBeNull();
    expect(startRecording).not.toHaveBeenCalled();
    expect(continueRecording).not.toHaveBeenCalled();
  });

  it("does not prompt without an event reference, and does not even read the recordings", async () => {
    const { result, startRecording, listRecordings } = setup();
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef: null, title: "Ad hoc" }));
    expect(listRecordings).not.toHaveBeenCalled();
    expect(result.current.continuePending).toBeNull();
    expect(startRecording).toHaveBeenCalledOnce();
  });

  it("does not prompt when no row for the event is continuable", async () => {
    const { result, startRecording, continueRecording, listRecordings } = setup();
    listRecordings.mockResolvedValue([continuableRow({ continuable: false, state: "transcribed" })]);
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef, title: "Weekly Sync" }));
    expect(result.current.continuePending).toBeNull();
    expect(startRecording).toHaveBeenCalledOnce();
    expect(continueRecording).not.toHaveBeenCalled();
  });

  it("asks for consent first, then prompts to continue a start accepted through consent", async () => {
    const { result, startRecording, continueRecording, listRecordings } = setup(settings({ consentAcknowledged: false }));
    const row = continuableRow();
    listRecordings.mockResolvedValue([row]);
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef, title: "Weekly Sync" }));
    expect(result.current.consentPending).toBe(true);
    expect(result.current.continuePending).toBeNull();
    expect(listRecordings).not.toHaveBeenCalled();
    expect(startRecording).not.toHaveBeenCalled();
    expect(continueRecording).not.toHaveBeenCalled();

    await act(() => result.current.acceptConsent());
    expect(result.current.consentPending).toBe(false);
    expect(result.current.continuePending).toEqual(row);
    expect(startRecording).not.toHaveBeenCalled();
    expect(continueRecording).not.toHaveBeenCalled();

    await act(() => result.current.continueInterrupted());
    expect(continueRecording).toHaveBeenCalledExactlyOnceWith("r-continued");
  });

  it("remembers a continue through consent when continuing from the row button", async () => {
    const { result, startRecording, continueRecording } = setup(settings({ consentAcknowledged: false }));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.continueRecording(continuableRow()));
    expect(result.current.consentPending).toBe(true);
    expect(continueRecording).not.toHaveBeenCalled();
    await act(() => result.current.acceptConsent());
    expect(continueRecording).toHaveBeenCalledExactlyOnceWith("r-continued");
    expect(startRecording).not.toHaveBeenCalled();
  });

  it("continues a recording from the row button, and opens Settings instead while Record Meetings is off", async () => {
    const first = setup();
    await waitFor(() => expect(first.result.current.enabled).toBe(true));
    await act(() => first.result.current.continueRecording(continuableRow()));
    expect(first.continueRecording).toHaveBeenCalledExactlyOnceWith("r-continued");
    expect(first.result.current.status.state).toBe("recording");
    first.unmount();

    const off = setup(settings({ recordMeetings: false }));
    const offContinue = off.continueRecording;
    offContinue.mockClear();
    await waitFor(() => expect(off.result.current.supported).toBe(true));
    await act(() => off.result.current.continueRecording(continuableRow()));
    expect(off.onOpenSettings).toHaveBeenCalledOnce();
    expect(offContinue).not.toHaveBeenCalled();
  });

  it("starts normally when reading the recordings that could be continued fails", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const { result, startRecording, continueRecording, listRecordings } = setup();
    listRecordings.mockRejectedValue(new Error("list unavailable"));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await act(() => result.current.start({ eventRef, title: "Weekly Sync" }));
    expect(result.current.continuePending).toBeNull();
    expect(startRecording).toHaveBeenCalledOnce();
    expect(continueRecording).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalled();
  });

  it("auto-summarizes an undismissed transcription but not a dismissed one", async () => {
    saveAiProvider("openai");
    saveAiModel("gpt-4o");
    const { result } = setup(settings({ summarizeWithAi: true }));
    await waitFor(() => expect(result.current.enabled).toBe(true));
    await waitFor(() => expect(bus.handlers.get("recordings-changed")?.size).toBe(1));
    const reviewContext = vi.spyOn(mailClient, "recordingReviewContext").mockImplementation(async (id: string) => ({
      recording: continuableRow({ id, state: "transcribed", continuable: false, reviewDismissed: id === "r-dismissed" }),
      recap: null, transcriptBytes: 10, overBudget: false, durationMs: 60_000, hasUserNotes: false, notesExcludedFromAi: false,
    }));
    const summarize = vi.spyOn(mailClient, "summarizeRecording").mockResolvedValue({
      summary: "", decisions: [], actions: [], openQuestions: [], withheldCount: 0, includedNotes: false, range: null,
    });

    emit("recordings-changed", { recordingId: "r-ok" });
    await waitFor(() => expect(summarize).toHaveBeenCalledExactlyOnceWith(
      "r-ok", "openai", "gpt-4o", null, "default", false, null, null,
    ));

    emit("recordings-changed", { recordingId: "r-dismissed" });
    await waitFor(() => expect(reviewContext).toHaveBeenCalledWith("r-dismissed"));
    await act(async () => {});
    expect(summarize).toHaveBeenCalledTimes(1);
  });
});
