use super::*;
use crate::recording::capture::fake::FakeBackend;
use crate::recording::capture::Track;
use crate::recording::segments::{SegmentWriter, WavWriter};
use crate::recording::settings::KeepAudio;
use crate::recording::test_support::TempDir;
use std::sync::atomic::{AtomicU64, Ordering};

struct TestClock(Mutex<SystemTime>);
impl TestClock {
    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
}

struct PlentyOfDisk(AtomicU64);
impl DiskProbe for PlentyOfDisk {
    fn free_bytes(&self) -> Result<u64, String> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Call {
    State(RecordingPhase),
    Changed(String),
    Tray(RecordingPhase, bool),
    Notify(RecordingNotification),
    Dismiss(String),
}

#[derive(Default)]
struct Recorder(Mutex<Vec<Call>>);
impl RecordingNotifier for Recorder {
    fn state_changed(&self, status: &RecordingStatus) {
        self.0.lock().unwrap().push(Call::State(status.state));
    }
    fn recordings_changed(&self, recording_id: &str) {
        self.0
            .lock()
            .unwrap()
            .push(Call::Changed(recording_id.into()));
    }
    fn refresh_tray(
        &self,
        status: &RecordingStatus,
        settings: &RecordingSettings,
        _: Option<&TrayTranscription>,
        _: &TrayTranscriptionQueue,
        _: &[TrayReview],
        _: &[TrayOffer],
        _: &[TrayMeeting],
        _: SystemTime,
        _: bool,
    ) {
        self.0
            .lock()
            .unwrap()
            .push(Call::Tray(status.state, settings.record_meetings));
    }
    fn transcription_progress(&self, _: &str, _: u8) {}
    fn models_changed(&self, _: &[TranscriptionModelStatus]) {}
    fn show_notification(&self, notification: &RecordingNotification) {
        self.0
            .lock()
            .unwrap()
            .push(Call::Notify(notification.clone()));
    }
    fn dismiss_notification(&self, notification_id: &str) {
        self.0
            .lock()
            .unwrap()
            .push(Call::Dismiss(notification_id.into()));
    }
}

impl Recorder {
    fn take(&self) -> Vec<Call> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

struct Harness {
    runtime: RecordingRuntime,
    backend: FakeBackend,
    clock: Arc<TestClock>,
    database: Arc<Database>,
    calls: Arc<Recorder>,
    root: TempDir,
}

fn at(text: &str) -> SystemTime {
    SystemTime::from(chrono::DateTime::parse_from_rfc3339(text).unwrap())
}

fn event(id: &str) -> NoteReference {
    NoteReference {
        version: 1,
        kind: "event".into(),
        id: id.into(),
        account: Some("you@example.com".into()),
        calendar: Some("primary".into()),
        note: None,
        contact: None,
        series: None,
    }
}

impl Harness {
    fn new() -> Self {
        Self::with_backend_and_probe(FakeBackend::new(), Arc::new(offers::NullMicProbe))
    }

    fn with_backend(backend: FakeBackend) -> Self {
        Self::with_backend_and_probe(backend, Arc::new(offers::NullMicProbe))
    }

    fn with_backend_and_probe(backend: FakeBackend, mic_probe: Arc<dyn MicActivityProbe>) -> Self {
        let database = Arc::new(Database::open_memory());
        let clock = Arc::new(TestClock(Mutex::new(at("2026-11-27T10:00:00Z"))));
        let calls = Arc::new(Recorder::default());
        let root = TempDir::new();
        let runtime = RecordingRuntime::with_mic_probe(
            database.clone(),
            Arc::new(backend.clone()),
            clock.clone(),
            Arc::new(PlentyOfDisk(AtomicU64::new(u64::MAX))),
            root.path().to_path_buf(),
            calls.clone(),
            crate::recording::test_support::idle_transcription(root.path()),
            mic_probe,
        );
        Self {
            runtime,
            backend,
            clock,
            database,
            calls,
            root,
        }
    }

    fn advance(&self, duration: Duration) {
        *self.clock.0.lock().unwrap() += duration;
    }

    /// A finished recording with one audio file, ended `ended`.
    fn finished(&self, id: &str, ended: &str, state: RecordingState) -> PathBuf {
        let dir = self.root.path().join(id);
        self.database
            .create_recording(&crate::db::recordings::NewRecording {
                id,
                event_ref: None,
                title: "Sync",
                attendees: &[],
                started_at: ended,
                audio_dir: &dir.to_string_lossy(),
                tracks: &[(Track::Mic, crate::db::recordings::TrackState::Active)],
            })
            .unwrap();
        self.database
            .finish_recording(id, ended, 1000, state, None)
            .unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let mut wav = WavWriter::create(&dir.join("mic-0001.wav")).unwrap();
        wav.write(&[1; 16_000]).unwrap();
        wav.finish().unwrap();
        dir
    }

    /// An interrupted recording of `event_ref` with a second of mic
    /// audio on disk (unless `with_audio` is false).
    fn continuable(
        &self,
        id: &str,
        event_ref: &NoteReference,
        started: &str,
        ended: &str,
        duration_ms: i64,
        with_audio: bool,
    ) -> PathBuf {
        let dir = self.root.path().join(id);
        self.database
            .create_recording(&crate::db::recordings::NewRecording {
                id,
                event_ref: Some(event_ref),
                title: "Sync",
                attendees: &[],
                started_at: started,
                audio_dir: &dir.to_string_lossy(),
                tracks: &[
                    (Track::Mic, crate::db::recordings::TrackState::Active),
                    (Track::System, crate::db::recordings::TrackState::Active),
                ],
            })
            .unwrap();
        self.database
            .finish_recording(id, ended, duration_ms, RecordingState::Interrupted, None)
            .unwrap();
        if with_audio {
            std::fs::create_dir_all(&dir).unwrap();
            let mut writer = SegmentWriter::open(&dir, Track::Mic).unwrap();
            writer.write(&vec![1; 16_000], 0).unwrap();
            writer.flush().unwrap();
        }
        dir
    }

    fn audio_deleted(&self, id: &str) -> bool {
        self.database
            .recording_audio_of(id)
            .unwrap()
            .unwrap()
            .audio_deleted_at
            .is_some()
    }
}

#[test]
fn start_needs_a_title_and_announces_the_new_recording() {
    let h = Harness::new();
    assert_eq!(
        h.runtime.start(None, "   ").unwrap_err(),
        "A recording needs a title."
    );
    assert!(h.calls.take().is_empty());
    let status = h.runtime.start(None, " Weekly Sync ").unwrap();
    assert_eq!(status.title.as_deref(), Some("Weekly Sync"));
    let id = status.recording_id.unwrap();
    assert_eq!(
        h.calls.take(),
        vec![
            Call::Changed(id.clone()),
            Call::State(RecordingPhase::Recording),
            Call::Tray(RecordingPhase::Recording, false),
        ]
    );
    assert_eq!(
        h.backend.target(Track::Mic).unwrap().audio_dir,
        h.root.path().join(&id),
        "audio goes in the recording's own folder"
    );
}

#[test]
fn listing_marks_only_the_continuable_recording() {
    let h = Harness::new();
    let event = event("e1");
    h.continuable(
        "older",
        &event,
        "2026-11-27T08:00:00Z",
        "2026-11-27T08:10:00Z",
        600_000,
        true,
    );
    h.continuable(
        "newer",
        &event,
        "2026-11-27T09:00:00Z",
        "2026-11-27T09:10:00Z",
        600_000,
        true,
    );
    let listed = h.runtime.list_recordings(&event).unwrap();
    let flags: Vec<(&str, bool)> = listed
        .iter()
        .map(|r| (r.id.as_str(), r.continuable))
        .collect();
    assert_eq!(flags, [("newer", true), ("older", false)]);

    let found = h.runtime.continuable_recording(&event).unwrap().unwrap();
    assert_eq!(found.id, "newer");
    assert!(found.continuable);
    let mut other = event.clone();
    other.id = "other".into();
    assert!(h.runtime.continuable_recording(&other).unwrap().is_none());
}

#[test]
fn a_continuable_recording_whose_audio_is_gone_is_not_offered() {
    let h = Harness::new();
    let event = event("e1");
    // Interrupted in the database, but nothing was ever saved.
    h.continuable(
        "lost",
        &event,
        "2026-11-27T09:00:00Z",
        "2026-11-27T09:10:00Z",
        600_000,
        false,
    );
    assert!(h.runtime.continuable_recording(&event).unwrap().is_none());
    let listed = h.runtime.list_recordings(&event).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].continuable);
    assert_eq!(
        h.runtime.continue_recording("lost").unwrap_err(),
        "This recording can't be continued."
    );
}

#[test]
fn continuing_a_recording_resumes_it_and_announces_the_change() {
    let h = Harness::new();
    let event = event("e1");
    h.continuable(
        "r1",
        &event,
        "2026-11-27T09:00:00Z",
        "2026-11-27T09:10:00Z",
        600_000,
        true,
    );
    h.calls.take();
    let status = h.runtime.continue_recording("r1").unwrap();
    assert_eq!(status.recording_id.as_deref(), Some("r1"));
    assert_eq!(status.state, RecordingPhase::Recording);
    assert_eq!(status.elapsed_ms, 600_000, "the old length counts");
    assert_eq!(
        h.database.recording("r1").unwrap().unwrap().state,
        RecordingState::Recording
    );
    assert_eq!(
        h.calls.take(),
        vec![
            Call::Changed("r1".into()),
            Call::State(RecordingPhase::Recording),
            Call::Tray(RecordingPhase::Recording, false),
        ]
    );
    // Continuing again (now recording) and unknown ids refuse plainly.
    assert_eq!(
        h.runtime.continue_recording("r1").unwrap_err(),
        "A recording is already in progress."
    );
    assert_eq!(
        h.runtime.continue_recording("missing").unwrap_err(),
        "A recording is already in progress."
    );
}

#[test]
fn continuing_refuses_recordings_that_are_not_the_continuable_one() {
    let h = Harness::new();
    let event = event("e1");
    h.continuable(
        "older",
        &event,
        "2026-11-27T08:00:00Z",
        "2026-11-27T08:10:00Z",
        600_000,
        true,
    );
    // A newer recording of the same occurrence supersedes it.
    h.continuable(
        "newer",
        &event,
        "2026-11-27T09:00:00Z",
        "2026-11-27T09:10:00Z",
        600_000,
        true,
    );
    h.database
        .finish_recording(
            "newer",
            "2026-11-27T09:20:00Z",
            600_000,
            RecordingState::Recorded,
            None,
        )
        .unwrap();
    assert_eq!(
        h.runtime.continue_recording("older").unwrap_err(),
        "This recording can't be continued."
    );
    assert_eq!(
        h.runtime.continue_recording("newer").unwrap_err(),
        "This recording can't be continued.",
        "a normal stop clears the stamp"
    );
    assert_eq!(
        h.runtime.continue_recording("missing").unwrap_err(),
        "This recording can't be continued."
    );
    // Ad-hoc recordings have no event to be continuable for.
    h.finished("adhoc", "2026-11-27T09:00:00Z", RecordingState::Interrupted);
    assert_eq!(
        h.runtime.continue_recording("adhoc").unwrap_err(),
        "This recording can't be continued."
    );
}

#[test]
fn continuing_while_another_recording_is_active_is_refused() {
    let h = Harness::new();
    let event = event("e1");
    h.continuable(
        "r1",
        &event,
        "2026-11-27T09:00:00Z",
        "2026-11-27T09:10:00Z",
        600_000,
        true,
    );
    h.runtime.start(None, "Other").unwrap();
    assert_eq!(
        h.runtime.continue_recording("r1").unwrap_err(),
        "A recording is already in progress."
    );
    assert_eq!(
        h.database.recording("r1").unwrap().unwrap().state,
        RecordingState::Interrupted,
        "left continuable"
    );
}

#[test]
fn continuing_is_refused_when_recording_is_unsupported() {
    let database = Arc::new(Database::open_memory());
    let root = TempDir::new();
    let runtime = RecordingRuntime::with_mic_probe(
        database.clone(),
        Arc::new(super::super::capture::UnsupportedBackend),
        Arc::new(TestClock(Mutex::new(at("2026-11-27T10:00:00Z")))),
        Arc::new(PlentyOfDisk(AtomicU64::new(u64::MAX))),
        root.path().to_path_buf(),
        Arc::new(Recorder::default()),
        crate::recording::test_support::idle_transcription(root.path()),
        Arc::new(offers::NullMicProbe),
    );
    assert!(runtime
        .continuable_recording(&event("e1"))
        .unwrap()
        .is_none());
    assert_eq!(
        runtime.continue_recording("r1").unwrap_err(),
        super::super::capture::UNSUPPORTED_MESSAGE
    );
}

#[test]
fn a_start_that_fails_announces_its_failed_recording() {
    let h = Harness::new();
    h.backend
        .fail_starts(Track::Mic, "No microphone is connected.");
    h.backend.fail_starts(Track::System, "No output.");
    assert_eq!(
        h.runtime.start(None, "Sync").unwrap_err(),
        "No microphone is connected."
    );
    let calls = h.calls.take();
    let Some(Call::Changed(id)) = calls.first() else {
        panic!("{calls:?}");
    };
    assert_eq!(
        h.database.recording(id).unwrap().unwrap().state,
        RecordingState::Failed
    );
    h.runtime.start(None, "Sync").unwrap_err();
    h.backend.allow_starts(Track::Mic);
    h.calls.take();
    let id = h.runtime.start(None, "Sync").unwrap().recording_id.unwrap();
    assert_eq!(h.calls.take()[0], Call::Changed(id), "only the new one");
}

#[test]
fn state_is_published_on_change_and_the_tray_ticks_while_recording() {
    let h = Harness::new();
    let id = h.runtime.start(None, "Sync").unwrap().recording_id.unwrap();
    h.calls.take();
    h.advance(Duration::from_secs(1));
    h.runtime.tick();
    assert_eq!(
        h.calls.take(),
        vec![Call::Tray(RecordingPhase::Recording, false)],
        "elapsed time alone refreshes the tray but sends no state event"
    );
    h.runtime.pause().unwrap();
    assert_eq!(
        h.calls.take(),
        vec![
            Call::State(RecordingPhase::Paused),
            Call::Tray(RecordingPhase::Paused, false)
        ]
    );
    h.runtime.resume().unwrap();
    h.calls.take();
    h.backend.emit_frames(Track::Mic, 10);
    h.runtime.stop().unwrap();
    assert_eq!(
        h.calls.take(),
        vec![
            Call::State(RecordingPhase::Idle),
            Call::Changed(id),
            Call::Tray(RecordingPhase::Idle, false)
        ]
    );
    h.runtime.tick();
    assert!(h.calls.take().is_empty(), "idle ticks are quiet");
}

#[test]
fn a_recording_the_service_stops_by_itself_is_announced() {
    let h = Harness::new();
    let id = h.runtime.start(None, "Sync").unwrap().recording_id.unwrap();
    h.calls.take();
    h.advance(policy::MAX_RECORDING);
    h.runtime.tick();
    let calls = h.calls.take();
    assert!(calls.contains(&Call::State(RecordingPhase::Idle)));
    assert!(calls.contains(&Call::Changed(id)));
    assert_eq!(
        h.runtime.status().last_stop_reason,
        Some(super::super::StopReason::LengthLimit)
    );
}

#[test]
fn settings_are_saved_and_refresh_the_tray() {
    let h = Harness::new();
    assert!(!h.runtime.hide_on_close());
    h.runtime
        .set_settings(RecordingSettings {
            record_meetings: true,
            ..Default::default()
        })
        .unwrap();
    assert!(h.runtime.hide_on_close());
    assert!(h.database.recording_settings().unwrap().record_meetings);
    assert_eq!(h.calls.take(), vec![Call::Tray(RecordingPhase::Idle, true)]);
}

#[test]
fn an_unsupported_platform_refuses_recording_and_transcription_and_keeps_the_window() {
    let database = Arc::new(Database::open_memory());
    database
        .set_recording_settings(&RecordingSettings {
            record_meetings: true,
            ..Default::default()
        })
        .unwrap();
    let root = TempDir::new();
    let runtime = RecordingRuntime::new(
        database,
        Arc::new(super::super::capture::UnsupportedBackend),
        Arc::new(TestClock(Mutex::new(at("2026-11-27T10:00:00Z")))),
        Arc::new(PlentyOfDisk(AtomicU64::new(u64::MAX))),
        root.path().to_path_buf(),
        Arc::new(Recorder::default()),
        crate::recording::test_support::idle_transcription(root.path()),
    );
    assert_eq!(
        runtime.capabilities(),
        RecordingCapabilities {
            supported: false,
            system_audio: SystemAudioSupport::Unsupported,
            speech_analyzer: false,
        }
    );
    assert_eq!(
        runtime.start(None, "Sync").unwrap_err(),
        "Recording meetings isn't available on this platform yet."
    );
    assert_eq!(
        runtime.transcribe_recording("missing").unwrap_err(),
        UNSUPPORTED_TRANSCRIPTION
    );
    assert_eq!(
        runtime.transcription_models().unwrap_err(),
        UNSUPPORTED_TRANSCRIPTION
    );
    assert!(!runtime.hide_on_close());
}

#[test]
fn capabilities_report_system_audio_support() {
    let backend = FakeBackend::new();
    backend.set_system_audio(SystemAudioSupport::NeedsMacos {
        major: 14,
        minor: 2,
    });
    let h = Harness::with_backend(backend);
    let json = serde_json::to_value(h.runtime.capabilities()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "supported": true,
            "systemAudio": { "kind": "needsMacos", "major": 14, "minor": 2 },
            "speechAnalyzer": h.runtime.capabilities().speech_analyzer,
        })
    );
}

#[test]
fn deleting_refuses_the_recording_in_progress() {
    let h = Harness::new();
    let id = h.runtime.start(None, "Sync").unwrap().recording_id.unwrap();
    assert_eq!(
        h.runtime.delete_recording(&id).unwrap_err(),
        "This recording is still in progress. Stop it first."
    );
    assert_eq!(
        h.runtime.delete_recording_audio(&id).unwrap_err(),
        "This recording is still in progress. Stop it first."
    );
    assert!(h.database.recording(&id).unwrap().is_some());
}

#[test]
fn deleting_a_recording_removes_its_row_and_its_audio_folder() {
    let h = Harness::new();
    let dir = h.finished("r1", "2026-11-27T09:00:00Z", RecordingState::Recorded);
    h.runtime.delete_recording("r1").unwrap();
    assert!(!dir.exists());
    assert!(h.database.recording("r1").unwrap().is_none());
    assert_eq!(
        h.calls.take(),
        vec![
            Call::Changed("r1".into()),
            Call::Tray(RecordingPhase::Idle, false)
        ]
    );
    assert!(h.runtime.delete_recording("r1").is_err());
}

#[test]
fn dismissing_a_review_marks_the_recording_and_notifies() {
    let h = Harness::new();
    h.finished("r1", "2026-11-27T09:00:00Z", RecordingState::Transcribed);
    h.runtime.dismiss_recording_review("r1").unwrap();
    let recording = h.database.recording("r1").unwrap().unwrap();
    assert!(recording.review_dismissed);
    assert_eq!(
        recording.state,
        RecordingState::Transcribed,
        "the recording itself stays"
    );
    assert_eq!(
        h.calls.take(),
        vec![
            Call::Changed("r1".into()),
            Call::Tray(RecordingPhase::Idle, false)
        ]
    );
    assert_eq!(
        h.runtime.dismiss_recording_review("missing").unwrap_err(),
        "Recording not found"
    );
}

#[test]
fn deleting_audio_keeps_the_recording_and_notes_when() {
    let h = Harness::new();
    let dir = h.finished("r1", "2026-11-27T09:00:00Z", RecordingState::Recorded);
    assert!(!h.audio_deleted("r1"));
    h.runtime.delete_recording_audio("r1").unwrap();
    assert!(!dir.exists());
    assert!(h.audio_deleted("r1"));
    assert!(h.database.recording("r1").unwrap().is_some());
    h.runtime.delete_recording_audio("r1").unwrap(); // again: fine
}

#[test]
fn audio_outside_the_recordings_folder_is_never_deleted() {
    let h = Harness::new();
    let outside = TempDir::new();
    let file = outside.path().join("keep.txt");
    std::fs::write(&file, b"keep").unwrap();
    h.database
        .create_recording(&crate::db::recordings::NewRecording {
            id: "r1",
            event_ref: None,
            title: "Sync",
            attendees: &[],
            started_at: "2026-11-27T09:00:00Z",
            audio_dir: &outside.path().to_string_lossy(),
            tracks: &[],
        })
        .unwrap();
    h.database
        .finish_recording(
            "r1",
            "2026-11-27T09:00:00Z",
            0,
            RecordingState::Recorded,
            None,
        )
        .unwrap();
    h.runtime.delete_recording("r1").unwrap();
    assert!(file.exists());
}

#[test]
fn usage_counts_recordings_and_audio_bytes() {
    let h = Harness::new();
    h.finished("r1", "2026-11-27T09:00:00Z", RecordingState::Recorded);
    h.finished("r2", "2026-11-27T09:30:00Z", RecordingState::Recorded);
    let usage = h.runtime.usage().unwrap();
    assert_eq!(usage.recordings, 2);
    assert_eq!(usage.audio_bytes, 2 * (44 + 32_000));
    assert_eq!(
        serde_json::to_value(&usage).unwrap(),
        serde_json::json!({ "recordings": 2, "audioBytes": 64_088 })
    );
}

#[test]
fn delete_all_skips_the_recording_in_progress() {
    let h = Harness::new();
    let old = h.finished("r1", "2026-11-27T09:00:00Z", RecordingState::Recorded);
    let live = h.runtime.start(None, "Sync").unwrap().recording_id.unwrap();
    let live_dir = h.root.path().join(&live);
    std::fs::create_dir_all(&live_dir).unwrap();
    h.runtime.delete_all_audio().unwrap();
    assert!(!old.exists() && h.audio_deleted("r1"));
    assert!(live_dir.exists() && !h.audio_deleted(&live));
    h.runtime.delete_all_recordings().unwrap();
    assert!(h.database.recording("r1").unwrap().is_none());
    assert!(h.database.recording(&live).unwrap().is_some());
    assert!(live_dir.exists());
}

#[test]
fn the_sweep_follows_keep_audio_and_runs_daily() {
    let h = Harness::new();
    let old = h.finished("old", "2026-11-20T10:00:00Z", RecordingState::Recorded);
    let new = h.finished("new", "2026-11-20T10:00:01Z", RecordingState::Recorded);
    h.runtime.tick(); // the first tick sweeps
    assert!(
        !old.exists() && h.audio_deleted("old"),
        "exactly 7 days old"
    );
    assert!(
        new.exists() && !h.audio_deleted("new"),
        "a second short of 7 days"
    );
    assert!(h.calls.take().contains(&Call::Changed("old".into())));
    h.advance(policy::RETENTION_SWEEP_INTERVAL - Duration::from_secs(1));
    h.runtime.tick();
    assert!(
        !h.audio_deleted("new"),
        "the next sweep is a day after the last"
    );
    h.advance(Duration::from_secs(1));
    h.runtime.tick();
    assert!(!new.exists() && h.audio_deleted("new"));
}

#[test]
fn changing_keep_audio_sweeps_at_once() {
    let h = Harness::new();
    h.runtime
        .set_settings(RecordingSettings {
            keep_audio: KeepAudio::UntilDeleted,
            ..Default::default()
        })
        .unwrap();
    let ancient = h.finished("a", "2020-01-01T00:00:00Z", RecordingState::Recorded);
    let transcribed = h.finished("t", "2026-11-27T09:00:00Z", RecordingState::Transcribed);
    assert_eq!(h.runtime.sweep(), 0);
    assert!(ancient.exists());
    h.runtime
        .set_settings(RecordingSettings {
            keep_audio: KeepAudio::UntilTranscribed,
            ..Default::default()
        })
        .unwrap();
    assert!(ancient.exists(), "not transcribed");
    assert!(!transcribed.exists() && h.audio_deleted("t"));
}

#[test]
fn recovery_repairs_the_audio_and_records_what_was_saved() {
    let h = Harness::new();
    let dir = h.root.path().join("crashed");
    h.database
        .create_recording(&crate::db::recordings::NewRecording {
            id: "crashed",
            event_ref: None,
            title: "Sync",
            attendees: &[],
            started_at: "2026-11-27T09:00:00Z",
            audio_dir: &dir.to_string_lossy(),
            tracks: &[
                (Track::Mic, crate::db::recordings::TrackState::Active),
                (Track::System, crate::db::recordings::TrackState::Active),
            ],
        })
        .unwrap();
    // 90 s of microphone, the last 30 s unfinished when the app died;
    // the system track started 10 s in and saved 20 s.
    let mut mic = SegmentWriter::open(&dir, Track::Mic).unwrap();
    mic.write(&vec![1; 90 * 16_000], 0).unwrap();
    mic.flush().unwrap();
    std::mem::forget(mic);
    let mut system = SegmentWriter::open(&dir, Track::System).unwrap();
    system.write(&vec![1; 20 * 16_000], 10_000).unwrap();
    drop(system);
    // An empty recording that never wrote audio.
    h.database
        .create_recording(&crate::db::recordings::NewRecording {
            id: "silent",
            event_ref: None,
            title: "Sync",
            attendees: &[],
            started_at: "2026-11-27T09:30:00Z",
            audio_dir: &h.root.path().join("silent").to_string_lossy(),
            tracks: &[],
        })
        .unwrap();

    assert_eq!(h.runtime.recover(), 2);
    let crashed = h.database.recording("crashed").unwrap().unwrap();
    assert_eq!(crashed.state, RecordingState::Interrupted);
    assert_eq!(crashed.duration_ms, 90_000);
    assert_eq!(
        crashed.ended_at.as_deref(),
        Some("2026-11-27T09:01:30.000Z")
    );
    let header = std::fs::read(dir.join("mic-0002.wav")).unwrap();
    assert_eq!(
        u32::from_le_bytes(header[40..44].try_into().unwrap()),
        30 * 16_000 * 2,
        "the unfinished segment's header was repaired"
    );
    let silent = h.database.recording("silent").unwrap().unwrap();
    assert_eq!(silent.state, RecordingState::Interrupted);
    assert_eq!(silent.duration_ms, 0);
    assert_eq!(silent.ended_at.as_deref(), Some("2026-11-27T09:30:00.000Z"));
    assert_eq!(h.runtime.recover(), 0, "nothing left to recover");
}

#[test]
fn stop_if_active_stops_only_a_recording_in_progress() {
    let h = Harness::new();
    h.runtime.stop_if_active();
    assert!(h.calls.take().is_empty());
    h.runtime.start(None, "Sync").unwrap();
    h.runtime.stop_if_active();
    assert!(!h.runtime.is_active());
    assert!(!h.backend.is_running(Track::Mic));
}

struct FakeProbe(Mutex<offers::MicActivitySnapshot>);
impl FakeProbe {
    fn set(&self, snap: offers::MicActivitySnapshot) {
        *self.0.lock().unwrap() = snap;
    }
}
impl MicActivityProbe for FakeProbe {
    fn snapshot(&self) -> offers::MicActivitySnapshot {
        self.0.lock().unwrap().clone()
    }
}

#[test]
fn offers_and_post_call_silence_nudge_update_across_ticks_without_stopping_recording() {
    let probe = Arc::new(FakeProbe(Mutex::new(offers::MicActivitySnapshot {
        mic_running: true,
        processes: vec![offers::ActiveMicProcess {
            pid: 4242,
            bundle_id: Some("us.zoom.xos".into()),
            name: Some("zoom.us".into()),
            running_input: true,
            running_output: false,
        }],
        running_conferencing_apps: vec!["us.zoom.xos".into()],
    })));
    let h = Harness::with_backend_and_probe(FakeBackend::new(), probe.clone());
    h.runtime
        .set_settings(RecordingSettings {
            record_meetings: true,
            offer_to_record: true,
            ..Default::default()
        })
        .unwrap();

    // First tick starts the delay clock: no unscheduled offer yet.
    h.runtime.tick();
    assert_eq!(h.runtime.current_offers(), Vec::new());

    // Past OFFER_MIC_DELAY: raises badged "Zoom Call" offer.
    h.advance(policy::OFFER_MIC_DELAY);
    h.runtime.tick();
    let offer = h.runtime.current_offer(0).unwrap();
    assert_eq!(offer.title, "Zoom Call");
    assert!(offer.badged);
    assert_eq!(h.runtime.current_offer(1), None);

    // Starting the recording transitions into recording phase.
    h.runtime.start(None, &offer.title).unwrap();
    h.runtime.tick();
    assert!(h.runtime.is_active());
    assert!(!h.runtime.status().still_recording_nudge);

    // Call releases mic; track stays silent for 3 minutes -> nudge rises, recording keeps running!
    probe.set(offers::MicActivitySnapshot::default());
    h.runtime.tick();
    h.advance(policy::STILL_RECORDING_SILENCE);
    h.runtime.tick();
    assert!(h.runtime.status().still_recording_nudge);
    assert!(h.runtime.is_active());

    // Turning offer_to_record off clears the nudge immediately.
    h.runtime
        .set_settings(RecordingSettings {
            record_meetings: true,
            offer_to_record: false,
            ..Default::default()
        })
        .unwrap();
    assert!(!h.runtime.status().still_recording_nudge);
    assert!(h.runtime.is_active());
}

#[test]
fn cloud_transcribe_requires_opt_in_and_preserves_prior_transcript_on_failure() {
    use crate::recording::transcribe::cloud::{
        CloudChunkRequest, CloudChunkResponse, CloudSegmentLine,
    };
    use std::sync::atomic::AtomicBool;

    struct ScriptedCloud(AtomicBool);
    impl CloudTranscriptionBackend for ScriptedCloud {
        fn transcribe_chunk(&self, req: &CloudChunkRequest) -> Result<CloudChunkResponse, String> {
            if self.0.load(Ordering::SeqCst) {
                return Err("OpenRouter 503".into());
            }
            Ok(CloudChunkResponse {
                lines: vec![CloudSegmentLine {
                    start_ms: 0,
                    end_ms: 900,
                    text: match req.track {
                        Track::Mic => "Cloud mic line".into(),
                        Track::System => "Cloud remote line".into(),
                    },
                    speaker_label: (req.track == Track::System).then(|| "Speaker 1".into()),
                }],
                cost_usd: Some(0.001),
                input_tokens: 0,
                output_tokens: 0,
                raw_body: "{}".into(),
            })
        }
    }

    let database = Arc::new(Database::open_memory());
    let clock = Arc::new(TestClock(Mutex::new(at("2026-11-27T10:00:00Z"))));
    let calls = Arc::new(Recorder::default());
    let root = TempDir::new();
    let mut parts = crate::recording::test_support::idle_transcription(root.path());
    let cloud_script = Arc::new(ScriptedCloud(AtomicBool::new(true)));
    parts.cloud = cloud_script.clone();
    let runtime = RecordingRuntime::with_mic_probe(
        database.clone(),
        Arc::new(FakeBackend::new()),
        clock,
        Arc::new(PlentyOfDisk(AtomicU64::new(u64::MAX))),
        root.path().to_path_buf(),
        calls,
        parts,
        Arc::new(offers::NullMicProbe),
    );

    let dir = root.path().join("rec-cloud");
    database
        .create_recording(&crate::db::recordings::NewRecording {
            id: "rec-cloud",
            event_ref: None,
            title: "Design Sync",
            attendees: &[],
            started_at: "2026-11-27T10:00:00Z",
            audio_dir: &dir.to_string_lossy(),
            tracks: &[
                (Track::Mic, crate::db::recordings::TrackState::Active),
                (Track::System, crate::db::recordings::TrackState::Active),
            ],
        })
        .unwrap();
    let mut mic = SegmentWriter::open(&dir, Track::Mic).unwrap();
    mic.write(&vec![2_000; 16_000], 0).unwrap();
    drop(mic);
    let mut sys = SegmentWriter::open(&dir, Track::System).unwrap();
    sys.write(&vec![2_000; 16_000], 0).unwrap();
    drop(sys);
    database
        .save_transcript(
            "rec-cloud",
            &[crate::db::recordings::TranscriptRow {
                track: Track::Mic,
                start_ms: 0,
                end_ms: 900,
                text: "Existing local line".into(),
                rms: Some(0.1),
                dropped_as_echo: false,
                speaker_label: None,
            }],
            "speech_analyzer",
            "apple-on-device",
            Some(0),
        )
        .unwrap();

    let requests = crate::ai::requests::Runtime::new();

    // Refused without opt-in and disclosure acknowledgment.
    let gate_err = runtime
        .cloud_transcribe_recording_with_requests(
            "rec-cloud",
            crate::ai::AiProvider::OpenRouter,
            policy::CLOUD_DEFAULT_MODEL_OPENROUTER,
            None,
            true,
            "key",
            &requests,
        )
        .unwrap_err();
    assert!(gate_err.contains("Cloud Transcription"));

    runtime
        .set_settings(RecordingSettings {
            cloud_transcription_enabled: true,
            cloud_transcription_disclosure_acknowledged: true,
            ..Default::default()
        })
        .unwrap();

    // When cloud fails on an already-transcribed recording, its prior transcript stays intact.
    let fail_err = runtime
        .cloud_transcribe_recording_with_requests(
            "rec-cloud",
            crate::ai::AiProvider::OpenRouter,
            policy::CLOUD_DEFAULT_MODEL_OPENROUTER,
            None,
            true,
            "key",
            &requests,
        )
        .unwrap_err();
    assert!(fail_err.contains("OpenRouter 503"));
    assert_eq!(
        database.recording("rec-cloud").unwrap().unwrap().state,
        RecordingState::Transcribed
    );
    assert_eq!(
        runtime.recording_transcript("rec-cloud").unwrap().lines[0].text,
        "Existing local line"
    );

    // Once cloud succeeds, transcript is replaced and remote speaker labels are kept.
    cloud_script.0.store(false, Ordering::SeqCst);
    let transcript = runtime
        .cloud_transcribe_recording_with_requests(
            "rec-cloud",
            crate::ai::AiProvider::OpenRouter,
            policy::CLOUD_DEFAULT_MODEL_OPENROUTER,
            None,
            true,
            "key",
            &requests,
        )
        .unwrap();
    assert!(transcript.speaker_labels);
    assert_eq!(transcript.lines.len(), 2);
    assert_eq!(transcript.lines[0].speaker, Some(TranscriptSpeaker::You));
    assert_eq!(transcript.lines[0].speaker_label, None);
    assert_eq!(transcript.lines[1].speaker, Some(TranscriptSpeaker::Others));
    assert_eq!(
        transcript.lines[1].speaker_label.as_deref(),
        Some("Speaker 1")
    );
}

#[test]
fn suggest_vocabulary_reads_sent_mail_without_saving_automatically() {
    let h = Harness::new();
    h.database
            .test_with_connection(|c| {
                for (tid, mid, body) in [
                    ("t1", "m1", "Shipping CoreAudio update."),
                    ("t2", "m2", "Verifying CoreAudio behavior."),
                    ("t3", "m3", "Documenting CoreAudio flags."),
                ] {
                    c.execute(
                        "INSERT INTO threads(id,provider_thread_id,subject,snippet,participants_json,last_message_at,labels_json,account_id)
                         VALUES(?1,?1,'Sync','','[]','2026-11-27T10:00:00Z','[]','me@example.com')",
                        [tid],
                    )?;
                    c.execute(
                        "INSERT INTO messages(id,thread_id,sender,recipients_json,sent_at,body_html,body_text)
                         VALUES(?1,?2,'me@example.com','[]','2026-11-27T10:00:00Z','',?3)",
                        [mid, tid, body],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    let suggested = h.runtime.suggest_vocabulary().unwrap();
    assert_eq!(suggested.len(), 1);
    assert_eq!(suggested[0].term, "CoreAudio");
    assert!(
        h.runtime.settings().custom_vocabulary.is_empty(),
        "suggestions must stay un-saved until the user selects them"
    );
}

#[test]
fn upcoming_meetings_keep_tray_hiding_refresh_on_invalidate_and_tick_per_minute() {
    let h = Harness::new();
    h.database
        .adopt_calendar_account("you@example.com")
        .unwrap();

    // Recording is OFF, default settings have show_upcoming_meetings_in_tray = true.
    assert!(!h.runtime.hide_on_close());
    h.runtime.tick();
    h.calls.take();

    // Next tick within the same minute with no meetings does not refresh the tray.
    h.clock.advance(Duration::from_secs(10));
    h.runtime.tick();
    assert!(h.calls.take().is_empty());

    let event: crate::models::ScheduleEvent = serde_json::from_value(serde_json::json!({
        "id": "m1",
        "seriesId": null,
        "accountId": "you@example.com",
        "calendarId": "work",
        "title": "Product Sync",
        "start": "2026-11-27T10:20:00Z",
        "end": "2026-11-27T10:50:00Z",
        "allDay": false,
        "attendees": ["ann@example.org"],
        "attendeeResponses": {},
        "responseStatus": "accepted",
        "canRespond": true,
        "canEdit": false,
        "conferenceUrl": "https://meet.google.com/abc-defg-hij"
    }))
    .unwrap();
    h.database
        .cache_note_events("you@example.com", &[], "", "", &[event])
        .unwrap();

    // Invalidating calendar cache updates snapshot, hide_on_close, and refreshes tray immediately.
    h.runtime.invalidate_calendar_offers();
    assert_eq!(
        h.calls.take(),
        vec![Call::Tray(RecordingPhase::Idle, false)]
    );
    assert!(h.runtime.hide_on_close());
    let first = h.runtime.upcoming_meeting(0).unwrap();
    assert_eq!(first.title, "Product Sync");
    assert_eq!(
        first.join_url.as_deref(),
        Some("https://meet.google.com/abc-defg-hij")
    );

    // Same minute: no redundant refresh.
    h.clock.advance(Duration::from_secs(15));
    h.runtime.tick();
    assert!(h.calls.take().is_empty());

    // Minute rollover: refreshes tray countdown.
    h.clock.advance(Duration::from_secs(60));
    h.runtime.tick();
    assert_eq!(
        h.calls.take(),
        vec![Call::Tray(RecordingPhase::Idle, false)]
    );

    // Disabling show_upcoming_meetings_in_tray stops hide_on_close and clears snapshot.
    h.runtime
        .set_settings(RecordingSettings {
            show_upcoming_meetings_in_tray: false,
            ..Default::default()
        })
        .unwrap();
    assert!(!h.runtime.hide_on_close());
    assert_eq!(h.runtime.upcoming_meeting(0), None);
}

#[test]
fn calendar_start_notification_dismisses_on_start_and_stop_signals_notify_and_snooze() {
    let probe = Arc::new(FakeProbe(
        Mutex::new(offers::MicActivitySnapshot::default()),
    ));
    let h = Harness::with_backend_and_probe(FakeBackend::new(), probe.clone());
    h.database
        .adopt_calendar_account("you@example.com")
        .unwrap();
    h.runtime
        .set_settings(RecordingSettings {
            record_meetings: true,
            offer_to_record: true,
            ..Default::default()
        })
        .unwrap();

    // Meeting starts at 10:00:00Z (same as Harness initial clock) and ends at 10:30:00Z.
    let event: crate::models::ScheduleEvent = serde_json::from_value(serde_json::json!({
        "id": "m-zoom",
        "seriesId": null,
        "accountId": "you@example.com",
        "calendarId": "work",
        "title": "Zoom Sync",
        "start": "2026-11-27T10:00:00Z",
        "end": "2026-11-27T10:30:00Z",
        "allDay": false,
        "attendees": ["ann@example.org"],
        "attendeeResponses": {},
        "responseStatus": "accepted",
        "canRespond": true,
        "canEdit": false,
        "conferenceUrl": "https://zoom.us/j/123456"
    }))
    .unwrap();
    h.database
        .cache_note_events("you@example.com", &[], "", "", &[event])
        .unwrap();
    h.calls.take();

    // Invalidating calendar cache evaluates offers and triggers a single OfferStart notification.
    h.runtime.invalidate_calendar_offers();
    let calls = h.calls.take();
    let start_notif_id = calls
        .iter()
        .find_map(|call| match call {
            Call::Notify(RecordingNotification::OfferStart {
                notification_id,
                title,
                is_scheduled,
                ..
            }) => {
                assert_eq!(title, "Zoom Sync");
                assert!(*is_scheduled);
                Some(notification_id.clone())
            }
            _ => None,
        })
        .expect("expected OfferStart notification");
    let peeked = h
        .runtime
        .peek_start_notification(&start_notif_id)
        .expect("start offer stored");
    let event_ref = peeked.event_ref.clone().expect("event_ref");

    // Starting the recording dismisses the start notification and marks event recorded.
    let started = h
        .runtime
        .start_meeting(Some(event_ref), &peeked.title, &peeked.attendees)
        .unwrap();
    let rec_id = started.recording_id.unwrap();
    let after_start = h.calls.take();
    assert!(after_start.contains(&Call::Dismiss(start_notif_id.clone())));

    // Muted Zoom client was running, then exits; system audio goes silent past scheduled end.
    probe.set(offers::MicActivitySnapshot {
        mic_running: false,
        processes: Vec::new(),
        running_conferencing_apps: vec!["us.zoom.xos".into()],
    });
    h.runtime.tick();
    assert!(!h.runtime.status().still_recording_nudge);

    probe.set(offers::MicActivitySnapshot::default());
    h.backend.emit_frames_with_peak(Track::System, 16_000, 0.05);
    h.runtime.tick();
    h.backend
        .emit_frames_with_peak(Track::System, 16_000, 0.001);
    h.backend.emit_frames_with_peak(Track::Mic, 16_000, 0.05);
    h.runtime.tick();

    h.advance(Duration::from_secs(30 * 60));
    h.backend
        .emit_frames_with_peak(Track::System, 16_000, 0.001);
    h.backend.emit_frames_with_peak(Track::Mic, 16_000, 0.05);
    h.calls.take();
    h.runtime.tick();
    assert!(h.runtime.status().still_recording_nudge);
    let stop_calls = h.calls.take();
    assert!(stop_calls.iter().any(|call| matches!(
            call,
            Call::Notify(RecordingNotification::OfferStop { recording_id, .. }) if recording_id == &rec_id
        )));

    // Keep Recording snoozes the nudge and dismisses the stop notification.
    h.runtime.snooze_stop_nudge(&rec_id);
    assert!(!h.runtime.status().still_recording_nudge);
    assert!(h
        .calls
        .take()
        .contains(&Call::Dismiss(format!("stop:{rec_id}"))));

    // Stopping does NOT re-notify for the same already-recorded meeting.
    h.runtime.stop().unwrap();
    h.calls.take();
    h.runtime.tick();
    assert!(!h
        .calls
        .take()
        .iter()
        .any(|call| matches!(call, Call::Notify(_))));
}
