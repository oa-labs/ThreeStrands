/** Meeting Recording settings. Device-local: never synced or exported. */
export type TranscriptionEngineChoice = "auto" | "speechAnalyzer" | "whisper";

export type TranscriptionModelChoice = "fast" | "accurate";

export type KeepAudio = "days7" | "days30" | "untilDeleted" | "untilTranscribed";

export type TrayNextMeetingTitle = "titleAndTime" | "timeOnly" | "off";

export type AudioInputDevice = { uid: string; name: string; isDefault: boolean; isBluetooth: boolean };

export type RecordingSettings = {
  recordMeetings: boolean;
  microphoneDeviceUid: string | null;
  transcriptionEngine: TranscriptionEngineChoice;
  transcriptionModel: TranscriptionModelChoice;
  transcriptionLanguage: string | null;
  /** Transcribe in batches while the meeting is recorded; off waits for Stop. */
  transcribeDuringMeetings: boolean;
  keepAudio: KeepAudio;
  offerToRecord: boolean;
  showUpcomingMeetingsInTray: boolean;
  trayNextMeetingTitle: TrayNextMeetingTitle;
  remindToTell: boolean;
  summarizeWithAi: boolean;
  includeMyNotes: boolean;
  attachTranscript: boolean;
  consentAcknowledged: boolean;
  customVocabulary: string[];
  cloudTranscriptionEnabled: boolean;
  cloudTranscriptionDisclosureAcknowledged: boolean;
  cloudTranscriptionDefault: boolean;
  cloudTranscriptionProvider: import("../aiSettings").AiProvider | null;
  cloudTranscriptionModel: string;
  cloudTranscriptionEndpoint: string | null;
  cloudTranscriptionCustomEndpointId?: string | null;
  cloudTranscriptionDiarize: boolean;
};

export type VocabularySuggestion = {
  term: string;
  threadCount: number;
};

export type RecordingTrackName = "mic" | "system";

export type RecordingTrackStatus = { track: RecordingTrackName; state: "active" | "restarting" | "failed" | "unavailable"; signalActive: boolean };

export type RecordingStopReason = "lengthLimit" | "lowDisk" | "allTracksFailed" | "systemSleep";

export type SystemAudioSupport = { kind: "available" } | { kind: "needsMacos"; major: number; minor: number } | { kind: "unsupported" };

export type RecordingStatus = {
  state: "idle" | "recording" | "paused";
  recordingId: string | null;
  title: string | null;
  eventRef: import("../noteEntities").NoteReference | null;
  elapsedMs: number;
  tracks: RecordingTrackStatus[];
  systemAudio: SystemAudioSupport;
  systemAudioSilentWarning: boolean;
  lastStopReason: RecordingStopReason | null;
  stillRecordingNudge?: boolean;
};

export type MeetingRecordingState = "recording" | "interrupted" | "recorded" | "transcribing" | "transcribed" | "failed";

/** A recording as listed under its meeting. */
export type MeetingRecording = {
  id: string;
  eventRef: import("../noteEntities").NoteReference | null;
  title: string;
  startedAt: string;
  endedAt: string | null;
  durationMs: number;
  state: MeetingRecordingState;
  error: string | null;
  /** True once the audio files were deleted (retention or Delete Audio). */
  audioDeleted: boolean;
  /** Whole percent 0-100 while state is "transcribing"; null otherwise. */
  transcriptionPercent: number | null;
  transcriptionWaitReason?: string;
  hasRecap?: boolean;
  reviewedOperationId?: string | null;
  /** True once the user dismissed this recording's review (Don't Review); it then leaves the tray's Review list and automatic summaries. */
  reviewDismissed?: boolean;
  /** True when this recording can be continued (see the backend eligibility rules). */
  continuable?: boolean;
  tracks: { track: RecordingTrackName; state: "active" | "failed" | "unavailable"; deviceName: string | null; firstFrameOffsetMs: number | null; error: string | null }[];
};

export type RecapTimeRange = { startMs: number; endMs: number };

export type RecapEvidence = { segmentId: number; startMs: number; speaker: TranscriptSpeaker | null; speakerLabel: string; text: string };

export type RecapDecision = { text: string; evidence: RecapEvidence[] };

export type RecapAction = { text: string; owner: "you" | "attendee" | "unclear"; assignee?: string | null; evidence: RecapEvidence[] };

export type RecapQuestion = { text: string; evidence: RecapEvidence[] };

export type MeetingRecap = {
  summary: string;
  decisions: RecapDecision[];
  actions: RecapAction[];
  openQuestions: RecapQuestion[];
  withheldCount: number;
  includedNotes: boolean;
  range: RecapTimeRange | null;
};

export type RecordingReviewContext = {
  recording: MeetingRecording;
  recap: MeetingRecap | null;
  transcriptBytes: number;
  overBudget: boolean;
  durationMs: number;
  hasUserNotes: boolean;
  notesExcludedFromAi: boolean;
};

export type TranscriptionModelName = TranscriptionModelChoice;

export type TranscriptionModelStatus = {
  model: TranscriptionModelName;
  /** Pinned size of the model file, for size labels and progress. */
  bytes: number;
  state: "absent" | "downloading" | "verifying" | "ready" | "failed";
  /** Bytes on disk so far. Above 0 while absent or failed means a partial download that Download resumes. */
  receivedBytes: number;
  /** Why the last download or load failed, in plain words; null otherwise. */
  error: string | null;
};

export type TranscriptSpeaker = "you" | "others";

export type RecordingTranscript = {
  recordingId: string;
  /** False when only the microphone was recorded; every line's speaker is then null. */
  speakerLabels: boolean;
  lines: { startMs: number; endMs: number; speaker: TranscriptSpeaker | null; speakerLabel?: string | null; text: string }[];
};

/** What this device can record, from `recording_capabilities`. `supported` is false off macOS, where all recording UI is hidden. */
export type RecordingCapabilities = { supported: boolean; systemAudio: SystemAudioSupport; speechAnalyzer: boolean };

export type MicrophonePermission = "granted" | "denied" | "restricted";

export type RecordingPermissions = { microphone: MicrophonePermission };

/** Recordings kept on this Mac. */
export type RecordingsUsage = { recordings: number; audioBytes: number };

export type RecordingStartRequest = { eventRef: import("../noteEntities").NoteReference | null; title: string; attendees?: string[] };
