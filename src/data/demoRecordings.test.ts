import { afterEach, describe, expect, it, vi } from "vitest";
import type { NoteReference } from "../noteEntities";
import { createDemoRecordings } from "./demoRecordings";

const meeting: NoteReference = { version: 1, kind: "event", id: "evt", account: "me@example.com", calendar: "work" };

describe("demo transcription", () => {
  afterEach(() => vi.useRealTimers());

  it("progresses a download from the user's Download, can cancel and resume it, and deletes", async () => {
    vi.useFakeTimers();
    const demo = createDemoRecordings();
    expect((await demo.transcriptionModels()).map((model) => model.state)).toEqual(["absent", "absent"]);
    await demo.downloadTranscriptionModel("fast");
    vi.advanceTimersByTime(3000);
    const [halfway] = await demo.transcriptionModels();
    if (!halfway) throw new Error("expected a transcription model");
    expect(halfway.state).toBe("downloading");
    expect(halfway.receivedBytes).toBeGreaterThan(0);
    await expect(demo.downloadTranscriptionModel("fast")).rejects.toThrow("already downloading");
    await demo.cancelTranscriptionModelDownload("fast");
    const [cancelled] = await demo.transcriptionModels();
    if (!cancelled) throw new Error("expected a transcription model");
    expect(cancelled.state).toBe("absent");
    expect(cancelled.receivedBytes).toBeGreaterThan(0);
    await demo.downloadTranscriptionModel("fast");
    vi.advanceTimersByTime(6000);
    expect((await demo.transcriptionModels())[0]).toMatchObject({ state: "ready", receivedBytes: 190_000_000 });
    await demo.deleteTranscriptionModel("fast");
    expect((await demo.transcriptionModels())[0]).toMatchObject({ state: "absent", receivedBytes: 0 });
  });

  it("waits for a model, then transcribes a recording with You and Others lines", async () => {
    vi.useFakeTimers();
    const demo = createDemoRecordings();
    await demo.startRecording({ eventRef: meeting, title: "Weekly Sync" });
    vi.advanceTimersByTime(60_000);
    await demo.stopRecording();
    const [waiting] = await demo.listRecordings(meeting);
    if (!waiting) throw new Error("expected a recording");
    expect(waiting).toMatchObject({ state: "recorded", audioDeleted: false });
    await expect(demo.recordingTranscript(waiting.id)).rejects.toThrow();
    await demo.downloadTranscriptionModel("fast");
    vi.advanceTimersByTime(6000);
    const [done] = await demo.listRecordings(meeting);
    if (!done) throw new Error("expected a recording");
    expect(done.state).toBe("transcribed");
    const transcript = await demo.recordingTranscript(done.id);
    expect(transcript.speakerLabels).toBe(true);
    expect(new Set(transcript.lines.map((line) => line.speaker))).toEqual(new Set(["you", "others"]));
  });

  it("continues a stopped recording under the same id, counting the earlier length", async () => {
    vi.useFakeTimers();
    const demo = createDemoRecordings();
    await demo.startRecording({ eventRef: meeting, title: "Weekly Sync" });
    vi.advanceTimersByTime(60_000);
    await demo.stopRecording();
    const [stopped] = await demo.listRecordings(meeting);
    if (!stopped) throw new Error("expected a recording");
    const continued = await demo.continueRecording(stopped.id);
    expect(continued).toMatchObject({ state: "recording", recordingId: stopped.id });
    expect(continued.elapsedMs).toBeGreaterThanOrEqual(60_000);
    await expect(demo.continueRecording(stopped.id)).rejects.toThrow("already in progress");
    vi.advanceTimersByTime(30_000);
    await demo.stopRecording();
    const rows = await demo.listRecordings(meeting);
    expect(rows).toHaveLength(1);
    const [row] = rows;
    if (!row) throw new Error("expected a recording");
    expect(row).toMatchObject({ id: stopped.id, state: "recorded" });
    expect(row.durationMs).toBeGreaterThanOrEqual(90_000);
    await expect(demo.continueRecording("missing")).rejects.toThrow("can't be continued");
  });

  it("seeds a transcribed recording and a microphone-only one with no speaker labels", async () => {
    const demo = createDemoRecordings({ seed: [meeting] });
    const rows = await demo.listRecordings(meeting);
    expect(rows.map((row) => row.state)).toEqual(["transcribed", "transcribed"]);
    const labels = await Promise.all(rows.map(async (row) => (await demo.recordingTranscript(row.id)).speakerLabels));
    expect(labels.sort()).toEqual([false, true]);
    const [first] = rows;
    if (!first) throw new Error("expected a recording");
    await demo.deleteRecording(first.id);
    await expect(demo.recordingTranscript(first.id)).rejects.toThrow();
  });

  it("dismisses a review, leaves it out of the latest choice, and continuing clears it", async () => {
    const demo = createDemoRecordings({ seed: [meeting] });
    const [first, second] = await demo.listRecordings(meeting);
    if (!first || !second) throw new Error("expected two recordings");
    expect((await demo.latestTranscribedRecording())?.id).toBe(first.id);
    await demo.dismissRecordingReview(first.id);
    const rows = await demo.listRecordings(meeting);
    expect(rows.find((row) => row.id === first.id)).toMatchObject({ reviewDismissed: true, state: "transcribed" });
    expect((await demo.latestTranscribedRecording())?.id).toBe(second.id);
    await expect(demo.dismissRecordingReview("missing")).rejects.toThrow("Recording not found.");
    await demo.continueRecording(first.id);
    await demo.stopRecording();
    const continued = (await demo.listRecordings(meeting)).find((row) => row.id === first.id);
    expect(continued).toMatchObject({ reviewDismissed: false });
  });
});
