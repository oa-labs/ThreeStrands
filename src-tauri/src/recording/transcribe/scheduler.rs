//! Which recording is transcribed when, one job at a time, and the job
//! itself from its first segment file to the saved transcript.
//!
//! A **job** is one recording and one model, kept from start to finish: a
//! model chosen or deleted later doesn't affect it. Its **workers**
//! ([`super::Transcriber`]) come and go: each loads the model, transcribes
//! some segment files, and exits, so the model is in memory only while
//! there is work for it. Jobs are picked, whenever the chosen model is
//! ready:
//!
//! 1. the oldest `recorded` or `interrupted` recording whose audio exists;
//!    one worker does all of it;
//! 2. otherwise the recording in progress, in batches, while **Transcribe
//!    During Meetings** is on and the Mac is on AC power: once
//!    [`policy::LIVE_BATCH`] of finished audio is waiting, a worker starts,
//!    transcribes what is waiting, and exits. Until Stop the row stays
//!    `recording`; nothing of this is visible.
//!
//! **Memory.** A worker starts only while memory pressure is normal and the
//! Mac has the model's budget plus a margin available
//! ([`policy::memory_allows_start`]); until then the job waits, and its
//! recording stays `recorded`. During the recording, pressure at warning or
//! above stops the batch's worker, and nothing more is transcribed until
//! Stop. After Stop, critical pressure stops the worker and the recording
//! goes back to `recorded` until pressure is normal again. Each time, what
//! the worker finished stands and the next worker goes on from there.
//!
//! **No sentence is cut between workers.** Speech at the end of a segment
//! file is held back for the next file of its run ([`super::stream`]).
//! Every answer says where the audio a worker holds starts
//! ([`super::protocol::HeldAudio`]); the next worker's first file of that
//! track carries it in, so the transcript and the percentages are the same
//! as one worker doing the whole job.
//!
//! After Stop the job's row goes `recorded` → `transcribing` (with a
//! percentage of audio done, what ran during the recording included) →
//! `transcribed`, or `failed` with a plain reason. A job that fails during
//! the recording is dropped and the recording starts over after Stop.
//!
//! [`RecordingRuntime::transcription_step`] does one unit of work (opens a
//! job or a worker, transcribes one segment file, or finishes) without
//! holding a lock during the slow part, so deletes, listings, and the tray
//! read the job's state at any time. The app runs it on its own thread;
//! tests call it directly.

use super::cloud::{self, CloudJobInput};
use super::memory::{MemoryPressure, MemoryProbe};
use super::merge;
use super::models::ModelStore;
use super::plan::{self, PlannedSegment};
use super::power::PowerSource;
use super::protocol::{HeldAudio, TranscriptLine, WorkerEngine};
use super::{JobConfig, JobError, StopCheck, Transcriber, TranscriptionSession, ENGINE};
use crate::db::recordings::{RecordingState, TranscriptRow, TrayWaitingRecording};
use crate::note_entities::NoteReference;
use crate::recording::capture::Track;
use crate::recording::policy;
use crate::recording::runtime::RecordingRuntime;
use crate::recording::settings::{self, EffectiveEngine, KeepAudio, TranscriptionModelChoice};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The job in progress, as the rest of the app sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentJob {
    pub recording_id: String,
    pub title: String,
    pub event_ref: Option<NoteReference>,
    pub model: TranscriptionModelChoice,
    /// Whole percent of audio done, once the recording has stopped and the
    /// job is running; `None` while it is still being recorded or waits.
    pub percent: Option<u8>,
}

/// What the tray shows while a job runs after Stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayTranscription {
    pub title: String,
    pub percent: u8,
    pub event_ref: Option<NoteReference>,
}

#[derive(Debug, Clone, Default)]
pub struct TrayTranscriptionQueue {
    pub recordings: Vec<TrayWaitingRecording>,
    pub wait_reason: Option<&'static str>,
}

const WAIT_FOR_MODEL: &str = "Waiting for a transcription model";
const WAIT_FOR_MEMORY: &str = "Waiting for available memory";
const WAIT_FOR_RECORDING: &str = "Waiting for the current recording to stop";

/// What a job's worker checks while the parent waits on it.
struct JobControl {
    cancel: AtomicBool,
    /// The job's recording is still being recorded.
    live: AtomicBool,
    /// Whether this job runs in the cloud rather than on-device.
    cloud: bool,
    /// Transcribe During Meetings, shared with the scheduler.
    live_allowed: Arc<AtomicBool>,
    /// Any meeting recording is currently active, shared with the scheduler.
    recording_active: Arc<AtomicBool>,
    memory: Arc<dyn MemoryProbe>,
}

impl StopCheck for JobControl {
    fn stop_reason(&self) -> Option<JobError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Some(JobError::Cancelled);
        }
        let pressure = self.memory.pressure();
        let live = self.live.load(Ordering::SeqCst);
        let live_allowed = self.live_allowed.load(Ordering::SeqCst);
        let paused_for_meeting =
            !self.cloud && !live_allowed && self.recording_active.load(Ordering::SeqCst);
        let stop = pressure == MemoryPressure::Critical
            || paused_for_meeting
            || (live && (pressure != MemoryPressure::Normal || !live_allowed));
        stop.then_some(JobError::Interrupted)
    }
}

struct CloudPlan {
    provider: crate::ai::AiProvider,
    model: String,
    endpoint: Option<String>,
    api_key: String,
    title: String,
    attendees: Vec<String>,
    language: Option<String>,
    custom_vocabulary: Vec<String>,
    diarize: bool,
}

struct Job {
    recording_id: String,
    audio_dir: PathBuf,
    engine: EffectiveEngine,
    model: TranscriptionModelChoice,
    model_name: String,
    /// When set, runs cloud transcription instead of an on-device worker
    /// (stopped recordings only).
    cloud: Option<CloudPlan>,
    /// User-chosen language setting (`None` = Auto detect-once).
    configured_language: Option<String>,
    /// Auto-detected language pinned by the first speech span across batches.
    detected_language: Option<String>,
    /// Sanitized calendar vocabulary hint built from title and attendees.
    initial_prompt: Option<String>,
    /// The worker settings with the model just checked, for the next
    /// worker; checked again before each later one.
    config: Option<JobConfig>,
    control: Arc<JobControl>,
    /// The worker in use; none between batches.
    session: Option<Box<dyn TranscriptionSession>>,
    /// Per track, the number of the last segment file transcribed. A
    /// track's files are transcribed in order, so this is all the job
    /// needs to remember of them, however long the recording.
    done_through: HashMap<Track, u32>,
    lines: Vec<TranscriptLine>,
    done_ms: u64,
    /// The row has been moved to `transcribing`.
    announced: bool,
    /// The row's state while the job waits: `recorded`, or `interrupted`
    /// for a recording a crash ended.
    waiting_state: RecordingState,
    /// Per track, the audio the last worker held back at the end of the
    /// track's last file.
    held: HashMap<Track, HeldAudio>,
    /// Tracks whose held audio the current worker hasn't been given yet.
    carry_pending: HashSet<Track>,
}

impl Job {
    fn is_done(&self, segment: &PlannedSegment) -> bool {
        self.done_through
            .get(&segment.request.track)
            .is_some_and(|&number| segment.number <= number)
    }

    /// Where the job stands: the next closed file to transcribe, and how
    /// much audio waits.
    fn standing(&self, finished: bool) -> plan::Standing {
        plan::standing(&self.audio_dir, finished, |segment| self.is_done(segment))
    }
}

#[derive(Default)]
struct State {
    wake: bool,
    requested_next: Option<String>,
    wait_reason: Option<&'static str>,
    current: Option<(CurrentJob, Arc<JobControl>)>,
    /// The job between steps; `None` while a step has it.
    parked: Option<Job>,
    /// Recordings whose job failed while they were being recorded; they
    /// start over after Stop rather than during the recording again.
    live_failed: HashSet<String>,
    /// Recordings whose transcription during the recording was stopped by
    /// memory pressure; the rest waits for Stop.
    live_stopped: HashSet<String>,
}

pub struct Scheduler {
    transcriber: Arc<dyn Transcriber>,
    power: Arc<dyn PowerSource>,
    memory: Arc<dyn MemoryProbe>,
    pub(crate) models: Arc<ModelStore>,
    /// Transcribe During Meetings.
    live_allowed: Arc<AtomicBool>,
    /// Any meeting recording is currently active (recording or paused).
    recording_active: Arc<AtomicBool>,
    state: Mutex<State>,
    changed: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const IN_USE_MESSAGE: &str = "A transcription is using this model. Try again when it finishes.";
const NO_AUDIO_MESSAGE: &str = "No audio was recorded.";

impl Scheduler {
    pub fn new(
        transcriber: Arc<dyn Transcriber>,
        power: Arc<dyn PowerSource>,
        memory: Arc<dyn MemoryProbe>,
        models: Arc<ModelStore>,
    ) -> Self {
        Self {
            transcriber,
            power,
            memory,
            models,
            live_allowed: Arc::new(AtomicBool::new(true)),
            recording_active: Arc::new(AtomicBool::new(false)),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        }
    }

    /// Asks the transcription thread to look for work now.
    pub fn wake(&self) {
        lock(&self.state).wake = true;
        self.changed.notify_all();
    }

    pub fn request_next(&self, recording_id: &str) {
        let mut state = lock(&self.state);
        if state
            .current
            .as_ref()
            .is_none_or(|(job, _)| job.recording_id != recording_id)
        {
            state.requested_next = Some(recording_id.to_owned());
        }
        state.wake = true;
        self.changed.notify_all();
    }

    pub fn wait_reason(&self) -> Option<&'static str> {
        lock(&self.state).wait_reason
    }

    pub fn tray_queue(&self, mut recordings: Vec<TrayWaitingRecording>) -> TrayTranscriptionQueue {
        let state = lock(&self.state);
        // A paused job keeps its place and resumes before a new request.
        let current = state.current.as_ref().map(|(job, _)| &job.recording_id);
        for id in [state.requested_next.as_ref(), current]
            .into_iter()
            .flatten()
        {
            if let Some(index) = recordings.iter().position(|row| &row.recording_id == id) {
                recordings[..=index].rotate_right(1);
            }
        }
        TrayTranscriptionQueue {
            recordings,
            wait_reason: state.wait_reason,
        }
    }

    /// Waits until [`Self::wake`] or `timeout`.
    pub fn wait(&self, timeout: Duration) {
        let mut state = lock(&self.state);
        if !state.wake {
            state = self
                .changed
                .wait_timeout_while(state, timeout, |s| !s.wake)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        state.wake = false;
    }

    /// Follows the **Transcribe During Meetings** setting. Turned off, any
    /// on-device transcription running during an active meeting stops at once.
    pub fn set_transcribe_during_meetings(&self, on: bool) {
        self.live_allowed.store(on, Ordering::SeqCst);
    }

    /// Tracks whether any meeting recording is currently active. When
    /// **Transcribe During Meetings** is off, starting a recording pauses
    /// on-device transcription until the recording stops.
    pub fn set_recording_active(&self, active: bool) {
        self.recording_active.store(active, Ordering::SeqCst);
    }

    /// Whether on-device transcription should pause because a meeting is being
    /// recorded and **Transcribe During Meetings** is off.
    fn paused_for_meeting(&self) -> bool {
        self.recording_active.load(Ordering::SeqCst) && !self.live_allowed.load(Ordering::SeqCst)
    }

    /// The recording `recording_id` has stopped: its job, if running, is no
    /// longer live work, so only critical memory pressure stops it now.
    pub fn recording_stopped(&self, recording_id: &str) {
        if let Some((job, control)) = lock(&self.state).current.as_ref() {
            if job.recording_id == recording_id {
                control.live.store(false, Ordering::SeqCst);
            }
        }
    }

    pub fn current(&self) -> Option<CurrentJob> {
        lock(&self.state)
            .current
            .as_ref()
            .map(|(job, _)| job.clone())
    }

    pub fn tray(&self) -> Option<TrayTranscription> {
        self.current().and_then(|job| {
            job.percent.map(|percent| TrayTranscription {
                title: job.title,
                percent,
                event_ref: job.event_ref,
            })
        })
    }

    /// Refuses while a job uses `model`.
    pub fn check_model_unused(&self, model: TranscriptionModelChoice) -> Result<(), String> {
        match self.current() {
            Some(job) if job.model == model => Err(IN_USE_MESSAGE.into()),
            _ => Ok(()),
        }
    }

    /// Stops the job for `recording_id`, if there is one, and waits until it
    /// has let go of the recording.
    pub fn cancel(&self, recording_id: &str) {
        let parked = {
            let mut state = lock(&self.state);
            let Some((job, control)) = state.current.as_ref() else {
                return;
            };
            if job.recording_id != recording_id {
                return;
            }
            control.cancel.store(true, Ordering::SeqCst);
            match state.parked.take() {
                Some(parked) => {
                    state.current = None;
                    state.wait_reason = None;
                    Some(parked)
                }
                None => {
                    // A step has the job; it notices the flag and ends it.
                    let deadline = Instant::now() + Duration::from_secs(30);
                    while state
                        .current
                        .as_ref()
                        .is_some_and(|(job, _)| job.recording_id == recording_id)
                    {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        state = self
                            .changed
                            .wait_timeout(state, left)
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .0;
                    }
                    None
                }
            }
        };
        // Dropping the job kills its worker; not under the lock.
        drop(parked);
    }

    /// Drops the live-transcription bookkeeping for a recording that is
    /// being recorded again (continued), so a job it failed or stopped
    /// out of live transcription while recording can run live again.
    pub fn clear_live_bookkeeping(&self, recording_id: &str) {
        let mut state = lock(&self.state);
        state.live_failed.remove(recording_id);
        state.live_stopped.remove(recording_id);
    }

    /// Stops whatever job is running (the app is quitting).
    pub fn cancel_all(&self) {
        if let Some(job) = self.current() {
            self.cancel(&job.recording_id);
        }
    }

    fn end_job(&self) {
        let mut state = lock(&self.state);
        state.current = None;
        state.parked = None;
        state.wait_reason = None;
        drop(state);
        self.changed.notify_all();
    }

    fn park(&self, job: Job) {
        let mut state = lock(&self.state);
        let cancelled = state.current.as_ref().is_none_or(|(current, control)| {
            current.recording_id != job.recording_id || control.cancel.load(Ordering::SeqCst)
        });
        if cancelled {
            state.current = None;
            drop(state);
            self.changed.notify_all();
            drop(job);
            return;
        }
        state.parked = Some(job);
    }

    fn is_cancelled(&self, recording_id: &str) -> bool {
        lock(&self.state)
            .current
            .as_ref()
            .is_none_or(|(job, control)| {
                job.recording_id != recording_id || control.cancel.load(Ordering::SeqCst)
            })
    }

    fn set_percent(&self, percent: Option<u8>) {
        if let Some((job, _)) = lock(&self.state).current.as_mut() {
            job.percent = percent;
        }
    }

    /// Whether memory pressure is normal and the Mac has room for a worker
    /// running `engine`/`model`. A Mac that can't say how much is available is
    /// trusted; the worker's budget still stops a runaway worker.
    fn memory_allows(&self, engine: EffectiveEngine, model: TranscriptionModelChoice) -> bool {
        if self.memory.pressure() != MemoryPressure::Normal {
            return false;
        }
        self.memory
            .available_bytes()
            .is_none_or(|available| match engine {
                EffectiveEngine::SpeechAnalyzer => {
                    available
                        >= policy::SPEECH_ANALYZER_MEMORY_BYTES
                            .saturating_add(policy::WORKER_START_MARGIN_BYTES)
                }
                EffectiveEngine::Whisper => policy::memory_allows_start(model.model(), available),
            })
    }

    fn worker_wait_reason(
        &self,
        engine: EffectiveEngine,
        model: TranscriptionModelChoice,
    ) -> Option<&'static str> {
        if self.paused_for_meeting() {
            Some(WAIT_FOR_RECORDING)
        } else if !self.memory_allows(engine, model) {
            Some(WAIT_FOR_MEMORY)
        } else {
            None
        }
    }

    /// Whether the recording in progress may be transcribed now, memory
    /// aside.
    fn live_allowed(&self, recording_id: &str) -> bool {
        let blocked = {
            let state = lock(&self.state);
            state.live_failed.contains(recording_id) || state.live_stopped.contains(recording_id)
        };
        !blocked && self.live_allowed.load(Ordering::SeqCst) && self.power.on_ac_power()
    }

    /// No more transcription during this recording: memory pressure rose.
    fn stop_live(&self, recording_id: &str) {
        log::info!(target: "recording", "memory pressure: transcription waits for Stop");
        lock(&self.state)
            .live_stopped
            .insert(recording_id.to_string());
    }
}

fn percent(done_ms: u64, total_ms: u64) -> u8 {
    if total_ms == 0 {
        return 100;
    }
    (done_ms.min(total_ms) * 100 / total_ms) as u8
}

/// The language whisper is told: English for the English-only Fast model,
/// otherwise the user-chosen language or pinned detected language (or `None`
/// to auto-detect on the first speech span).
fn whisper_language(
    model: TranscriptionModelChoice,
    configured: Option<&str>,
    detected: Option<&str>,
) -> Option<String> {
    match model {
        TranscriptionModelChoice::Fast => Some("en".into()),
        TranscriptionModelChoice::Accurate => {
            policy::normalize_language_code(configured).or_else(|| detected.map(str::to_string))
        }
    }
}

/// Whether every file a worker says it holds audio from is one of the
/// track's own segment files: the parent hands back only paths it would
/// plan itself.
fn held_is_planned(held: &Option<HeldAudio>, track: Track, audio_dir: &Path) -> bool {
    held.as_ref().is_none_or(|held| {
        !held.pieces.is_empty()
            && held
                .pieces
                .iter()
                .all(|piece| plan::is_segment_file(audio_dir, track, &piece.wav_path))
    })
}

impl RecordingRuntime {
    /// One unit of transcription work. Returns whether it did something, so
    /// the caller should call again at once.
    pub fn transcription_step(&self) -> bool {
        let parked = lock(&self.scheduler.state).parked.take();
        let job = match parked {
            Some(job) => job,
            None => match self.open_job() {
                Some(job) => job,
                None => return false,
            },
        };
        self.advance_job(job)
    }

    fn update_transcription_wait(&self, reason: Option<&'static str>, recording_id: &str) {
        let previous = {
            let mut state = lock(&self.scheduler.state);
            std::mem::replace(&mut state.wait_reason, reason)
        };
        if previous != reason {
            self.notify_recordings_changed(recording_id);
        }
    }

    fn report_live_job_wait(&self) {
        if let Ok(queue) = self.database.waiting_recordings_for_tray() {
            if let Some(row) = queue.first() {
                self.update_transcription_wait(Some(WAIT_FOR_RECORDING), &row.recording_id);
            }
        }
    }

    /// Waits for a reason to look for transcription work, or `timeout`.
    pub fn wait_for_transcription_work(&self, timeout: Duration) {
        self.scheduler.wait(timeout);
    }

    /// Picks the next job, if one is due and memory allows. Its first
    /// worker starts in [`Self::advance_job`].
    fn open_job(&self) -> Option<Job> {
        if lock(&self.scheduler.state).current.is_some() {
            return None;
        }
        let settings = self.settings();
        let engine =
            settings::effective_engine(settings.transcription_engine, self.speech_analyzer);
        let model = settings.transcription_model;
        let rows = match self.database.recording_audio() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!(target: "recording", "listing recordings to transcribe: {error}");
                return None;
            }
        };
        let active = self.active_id();
        let requested = lock(&self.scheduler.state).requested_next.clone();
        let mut waiting_rows = rows.iter().filter(|row| {
            matches!(
                row.state,
                RecordingState::Recorded | RecordingState::Interrupted
            ) && row.audio_deleted_at.is_none()
                && Some(&row.id) != active.as_ref()
        });
        let preferred = waiting_rows
            .clone()
            .find(|row| Some(&row.id) == requested.as_ref());
        let waiting = preferred.or_else(|| waiting_rows.next());
        let cloud_default_plan = if waiting.is_some()
            && settings.cloud_transcription_enabled
            && settings.cloud_transcription_disclosure_acknowledged
            && settings.cloud_transcription_default
        {
            settings
                .cloud_transcription_provider
                .filter(|provider| policy::cloud_provider_supported(*provider))
                .and_then(|provider| {
                    crate::ai::get_key_for(
                        provider,
                        settings.cloud_transcription_custom_endpoint_id.as_deref(),
                    )
                    .ok()
                    .flatten()
                    .map(|api_key| (provider, api_key))
                })
        } else {
            None
        };
        if cloud_default_plan.is_none()
            && engine == EffectiveEngine::Whisper
            && !self.scheduler.models.is_ready(model)
        {
            if let Some(row) = waiting {
                self.update_transcription_wait(Some(WAIT_FOR_MODEL), &row.id);
            }
            return None;
        }
        let row = match waiting {
            Some(row) => {
                let audio_dir = Path::new(&row.audio_dir);
                if plan::standing(audio_dir, true, |_| false).total_ms == 0 {
                    // Nothing to transcribe (a crash before any audio was
                    // saved); it is no longer waiting, so look again.
                    self.fail_recording(&row.id, NO_AUDIO_MESSAGE);
                    self.refresh_tray_now();
                    return self.open_job();
                }
                row
            }
            None => {
                let id = active.clone()?;
                let row = rows.iter().find(|row| row.id == id)?;
                if !self.scheduler.live_allowed(&id) {
                    return None;
                }
                let waiting = plan::standing(Path::new(&row.audio_dir), false, |_| false);
                if !policy::live_batch_due(waiting.waiting_ms) {
                    return None;
                }
                row
            }
        };
        if cloud_default_plan.is_none() {
            if let Some(reason) = self.scheduler.worker_wait_reason(engine, model) {
                if waiting.is_some() {
                    self.update_transcription_wait(Some(reason), &row.id);
                }
                return None;
            }
        }
        let live = Some(&row.id) == active.as_ref();
        let (title, event_ref) = self
            .database
            .recording(&row.id)
            .ok()
            .flatten()
            .map(|r| (r.title, r.event_ref))
            .unwrap_or_default();
        let attendees = self
            .database
            .recording_attendees(&row.id)
            .unwrap_or_default();
        let initial_prompt = policy::sanitize_initial_prompt_with_vocab(
            &title,
            &attendees,
            &settings.custom_vocabulary,
        );
        let configured_language =
            policy::normalize_language_code(settings.transcription_language.as_deref());
        let (config, model_name, cloud) = if let Some((provider, api_key)) = cloud_default_plan {
            let cloud_model = if settings.cloud_transcription_model.trim().is_empty() {
                policy::CLOUD_DEFAULT_MODEL_OPENROUTER.to_string()
            } else {
                settings.cloud_transcription_model.trim().to_string()
            };
            (
                None,
                cloud_model.clone(),
                Some(CloudPlan {
                    provider,
                    model: cloud_model,
                    endpoint: settings.cloud_transcription_endpoint.clone(),
                    api_key,
                    title: title.clone(),
                    attendees,
                    language: configured_language.clone(),
                    custom_vocabulary: settings.custom_vocabulary.clone(),
                    diarize: settings.cloud_transcription_diarize,
                }),
            )
        } else {
            // A model that fails its check is marked failed; the recording
            // waits for it.
            let Some((config, model_name)) = self.job_config(
                engine,
                model,
                configured_language.as_deref(),
                None,
                initial_prompt.clone(),
            ) else {
                if !live {
                    self.update_transcription_wait(Some(WAIT_FOR_MODEL), &row.id);
                }
                return None;
            };
            (Some(config), model_name, None)
        };
        let control = Arc::new(JobControl {
            cancel: AtomicBool::new(false),
            live: AtomicBool::new(live),
            cloud: cloud.is_some(),
            live_allowed: self.scheduler.live_allowed.clone(),
            recording_active: self.scheduler.recording_active.clone(),
            memory: self.scheduler.memory.clone(),
        });
        {
            let mut state = lock(&self.scheduler.state);
            if state.requested_next.as_ref() == Some(&row.id) {
                state.requested_next = None;
            }
            state.current = Some((
                CurrentJob {
                    recording_id: row.id.clone(),
                    title,
                    event_ref,
                    model,
                    percent: None,
                },
                control.clone(),
            ));
        }
        Some(Job {
            recording_id: row.id.clone(),
            audio_dir: PathBuf::from(&row.audio_dir),
            engine,
            model,
            model_name,
            cloud,
            configured_language,
            detected_language: None,
            initial_prompt,
            config,
            control,
            session: None,
            done_through: HashMap::new(),
            lines: Vec::new(),
            done_ms: 0,
            announced: false,
            waiting_state: if live {
                RecordingState::Recorded
            } else {
                row.state
            },
            held: HashMap::new(),
            carry_pending: HashSet::new(),
        })
    }

    /// The worker's settings, with `model` checked against its pinned hash
    /// (before every load) when running Whisper, and the model's file name.
    /// `None` when the model failed the check; it is then marked failed.
    fn job_config(
        &self,
        engine: EffectiveEngine,
        model: TranscriptionModelChoice,
        configured_language: Option<&str>,
        detected_language: Option<&str>,
        initial_prompt: Option<String>,
    ) -> Option<(JobConfig, String)> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        if engine == EffectiveEngine::SpeechAnalyzer {
            let config = JobConfig {
                engine: WorkerEngine::SpeechAnalyzer,
                model_path: PathBuf::new(),
                vad_model_path: PathBuf::new(),
                language: configured_language.map(str::to_string),
                initial_prompt,
                threads: policy::transcription_threads(threads) as u32,
                memory_bytes: policy::SPEECH_ANALYZER_MEMORY_BYTES,
            };
            return Some((config, policy::SPEECH_ANALYZER_MODEL.to_string()));
        }
        let (model_path, vad_model_path) = match self.scheduler.models.verified_paths(model) {
            Ok(paths) => paths,
            Err(error) => {
                log::warn!(target: "recording", "transcription model: {error}");
                return None;
            }
        };
        let model_name = model_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let config = JobConfig {
            engine: WorkerEngine::Whisper,
            model_path,
            vad_model_path,
            language: whisper_language(model, configured_language, detected_language),
            initial_prompt,
            threads: policy::transcription_threads(threads) as u32,
            memory_bytes: policy::worker_memory_budget(model.model()),
        };
        Some((config, model_name))
    }

    /// Moves the job's row to `transcribing`.
    fn announce(&self, job: &mut Job) {
        if let Err(error) =
            self.database
                .set_recording_state(&job.recording_id, RecordingState::Transcribing, None)
        {
            log::warn!(target: "recording", "marking transcribing: {error}");
        }
        job.announced = true;
        let total = self.job_total_ms(job);
        self.scheduler
            .set_percent(Some(percent(job.done_ms, total)));
        lock(&self.scheduler.state).wait_reason = None;
        self.notifier.recordings_changed(&job.recording_id);
        self.refresh_tray_now();
    }

    /// Moves a stopped job's row back to waiting.
    fn unannounce(&self, job: &mut Job) {
        if let Err(error) =
            self.database
                .set_recording_state(&job.recording_id, job.waiting_state, None)
        {
            log::warn!(target: "recording", "marking recorded: {error}");
        }
        job.announced = false;
        self.scheduler.set_percent(None);
        self.notifier.recordings_changed(&job.recording_id);
        self.refresh_tray_now();
    }

    fn job_total_ms(&self, job: &Job) -> u64 {
        plan::standing(&job.audio_dir, true, |_| true).total_ms
    }

    fn advance_job(&self, mut job: Job) -> bool {
        if self.scheduler.is_cancelled(&job.recording_id) {
            self.job_failed(job, false, JobError::Cancelled);
            return true;
        }
        if let Some(cloud_plan) = job.cloud.take() {
            return self.run_cloud_job(job, cloud_plan);
        }
        let active = self.active_id().as_deref() == Some(job.recording_id.as_str());
        if !active {
            job.control.live.store(false, Ordering::SeqCst);
            if !job.announced {
                // Stopped since the job started during the recording, or
                // waiting again after an interruption.
                let state = self
                    .database
                    .recording(&job.recording_id)
                    .ok()
                    .flatten()
                    .map(|r| r.state);
                if state != Some(job.waiting_state) {
                    // Failed or gone: nothing to transcribe.
                    self.scheduler.end_job();
                    return true;
                }
            }
        }
        if active && job.session.is_some() && !self.live_may_continue(&job.recording_id) {
            // On battery, Transcribe During Meetings turned off, or memory
            // pressure: the batch ends here, and its worker with it.
            job.session = None;
            self.scheduler.park(job);
            return true;
        }
        let standing = job.standing(!active);
        let Some(segment) = standing.next else {
            if active {
                // The batch is done; its worker exits until the next one.
                self.report_live_job_wait();
                job.session = None;
                self.scheduler.park(job);
                return false;
            }
            if !job.announced {
                self.announce(&mut job);
            }
            self.finish_job(job);
            return true;
        };
        if !active && job.session.is_some() && self.scheduler.paused_for_meeting() {
            // A new meeting started (or Transcribe During Meetings was turned
            // off during one): pause the on-device worker until the meeting stops.
            self.interrupted(job, false);
            return false;
        }
        if job.session.is_none() {
            let due = !active
                || (self.scheduler.live_allowed(&job.recording_id)
                    && policy::live_batch_due(standing.waiting_ms));
            let reason = self.scheduler.worker_wait_reason(job.engine, job.model);
            if !due || reason.is_some() {
                if active {
                    self.report_live_job_wait();
                } else {
                    self.update_transcription_wait(reason, &job.recording_id);
                }
                self.scheduler.park(job);
                return false;
            }
            let config = match job.config.take() {
                Some(config) => config,
                None => match self.job_config(
                    job.engine,
                    job.model,
                    job.configured_language.as_deref(),
                    job.detected_language.as_deref(),
                    job.initial_prompt.clone(),
                ) {
                    Some((config, _)) => config,
                    None => {
                        self.model_unavailable(job);
                        return true;
                    }
                },
            };
            if !active && !job.announced {
                // Visible from the moment the model starts loading.
                self.announce(&mut job);
            }
            match self
                .scheduler
                .transcriber
                .open(&config, job.control.clone())
            {
                Ok(session) => {
                    job.session = Some(session);
                    job.carry_pending = job.held.keys().copied().collect();
                }
                Err(JobError::Interrupted) => {
                    self.interrupted(job, active);
                    return true;
                }
                Err(error) => {
                    self.job_failed(job, active, error);
                    return true;
                }
            }
        }
        if !active && !job.announced {
            // Stopped while a batch's worker was running; it goes on.
            self.announce(&mut job);
        }
        let track = segment.request.track;
        let mut request = segment.request.clone();
        if job.carry_pending.remove(&track) {
            request.carry_in = job.held.get(&track).cloned();
        }
        let Some(session) = job.session.as_mut() else {
            unreachable!("a worker was opened above");
        };
        match session.transcribe(&request, segment.audio_ms) {
            Ok(result) => {
                if !held_is_planned(&result.held, track, &job.audio_dir) {
                    let crash = JobError::Failed(super::worker::CRASH_MESSAGE.into());
                    self.job_failed(job, active, crash);
                    return true;
                }
                job.done_through.insert(track, segment.number);
                if job.detected_language.is_none() {
                    if let Some(detected) = result.detected_language {
                        job.detected_language = Some(detected);
                    }
                }
                match result.held {
                    Some(held) => job.held.insert(track, held),
                    None => job.held.remove(&track),
                };
                job.lines.extend(result.lines);
                job.done_ms += segment.audio_ms;
                if job.announced {
                    let now = percent(job.done_ms, standing.total_ms);
                    let before = self.scheduler.current().and_then(|c| c.percent);
                    if before != Some(now) {
                        self.scheduler.set_percent(Some(now));
                        self.notifier.transcription_progress(&job.recording_id, now);
                        self.refresh_tray_now();
                    }
                }
                self.scheduler.park(job);
                true
            }
            Err(JobError::Interrupted) => {
                self.interrupted(job, active);
                true
            }
            Err(error) => {
                self.job_failed(job, active, error);
                true
            }
        }
    }

    /// Whether a batch in progress during the recording may take another
    /// file. Memory pressure also ends transcription during this recording.
    fn live_may_continue(&self, recording_id: &str) -> bool {
        if self.scheduler.memory.pressure() != MemoryPressure::Normal {
            self.scheduler.stop_live(recording_id);
            return false;
        }
        self.scheduler.live_allowed(recording_id)
    }

    /// The worker was stopped mid-file to give memory back, or because
    /// Transcribe During Meetings was turned off. The file it was on is
    /// redone by the next worker, from the last one it finished.
    fn interrupted(&self, mut job: Job, active: bool) {
        job.session = None;
        if active {
            if self.scheduler.memory.pressure() != MemoryPressure::Normal {
                self.scheduler.stop_live(&job.recording_id);
            }
        } else if job.announced {
            if self.scheduler.paused_for_meeting() {
                log::info!(target: "recording", "meeting active: transcription waits");
            } else {
                log::info!(target: "recording", "memory pressure: transcription waits");
            }
            self.unannounce(&mut job);
        }
        self.scheduler.park(job);
    }

    /// The job's model failed its check before a worker loaded it. The
    /// model is marked failed, and the recording waits for it like any
    /// other.
    fn model_unavailable(&self, mut job: Job) {
        if job.announced {
            self.unannounce(&mut job);
        }
        drop(job);
        self.scheduler.end_job();
        self.refresh_tray_now();
    }

    fn job_failed(&self, job: Job, live: bool, error: JobError) {
        let id = job.recording_id.clone();
        drop(job);
        match error {
            JobError::Cancelled | JobError::Interrupted => {}
            JobError::Failed(message) if live => {
                log::warn!(target: "recording", "transcribing during the recording: {message}");
                lock(&self.scheduler.state).live_failed.insert(id);
            }
            JobError::Failed(message) => self.fail_recording(&id, &message),
        }
        self.scheduler.end_job();
        self.refresh_tray_now();
    }

    fn fail_recording(&self, id: &str, message: &str) {
        if let Err(error) =
            self.database
                .set_recording_state(id, RecordingState::Failed, Some(message))
        {
            log::warn!(target: "recording", "marking transcription failed: {error}");
        }
        self.notifier.recordings_changed(id);
    }

    fn finish_job(&self, mut job: Job) {
        let id = job.recording_id.clone();
        let audio_dir = job.audio_dir.clone();
        let engine_name = match job.engine {
            EffectiveEngine::SpeechAnalyzer => policy::SPEECH_ANALYZER_ENGINE,
            EffectiveEngine::Whisper => ENGINE,
        };
        let model_name = std::mem::take(&mut job.model_name);
        let lines = std::mem::take(&mut job.lines);
        let system_start = plan::standing(&audio_dir, true, |_| true)
            .system_start_ms
            .map(|start| start as i64);
        drop(job);
        let headphones = self
            .database
            .recording(&id)
            .ok()
            .flatten()
            .is_some_and(|r| {
                r.tracks
                    .iter()
                    .any(|t| t.track == Track::System && t.is_headphones == Some(true))
            });
        let rows: Vec<TranscriptRow> =
            merge::merge_with_options(lines, merge::MergeOptions { headphones })
                .into_iter()
                .map(|line| TranscriptRow {
                    track: line.line.track,
                    start_ms: line.line.start_ms as i64,
                    end_ms: line.line.end_ms as i64,
                    text: line.line.text,
                    rms: line.line.rms,
                    dropped_as_echo: line.dropped_as_echo,
                    speaker_label: line.line.speaker_label,
                })
                .collect();
        let saved =
            self.database
                .save_transcript(&id, &rows, engine_name, &model_name, system_start);
        drop(rows);
        self.scheduler.end_job();
        match saved {
            Ok(()) => {
                if self.settings().keep_audio != KeepAudio::UntilTranscribed {
                    if let Err(error) = super::transcode::transcode_recording_dir(&audio_dir) {
                        log::warn!(target: "recording", "transcoding completed recording: {error}");
                    }
                }
                self.notifier.recordings_changed(&id);
                self.refresh_tray_now();
                // Keep Audio: Until Transcribed applies now.
                self.sweep();
            }
            Err(error) => {
                log::warn!(target: "recording", "saving the transcript: {error}");
                self.fail_recording(&id, "The transcript couldn't be saved.");
                self.refresh_tray_now();
            }
        }
    }

    fn run_cloud_job(&self, mut job: Job, plan_cfg: CloudPlan) -> bool {
        if !job.announced {
            self.announce(&mut job);
        }
        let id = job.recording_id.clone();
        let audio_dir = job.audio_dir.clone();
        let system_start = plan::standing(&audio_dir, true, |_| true)
            .system_start_ms
            .map(|start| start as i64);
        let headphones = self
            .database
            .recording(&id)
            .ok()
            .flatten()
            .is_some_and(|r| {
                r.tracks
                    .iter()
                    .any(|t| t.track == Track::System && t.is_headphones == Some(true))
            });
        let result = cloud::transcribe_recording_cloud(
            self.cloud.as_ref(),
            &crate::ai::requests::RUNTIME,
            CloudJobInput {
                recording_id: &id,
                title: &plan_cfg.title,
                attendees: &plan_cfg.attendees,
                audio_dir: &audio_dir,
                provider: plan_cfg.provider,
                model: &plan_cfg.model,
                endpoint: plan_cfg.endpoint.as_deref(),
                api_key: &plan_cfg.api_key,
                language: plan_cfg.language.as_deref(),
                custom_vocabulary: &plan_cfg.custom_vocabulary,
                diarize: plan_cfg.diarize,
                headphones,
            },
            Some(&*job.control),
            |pct| {
                let before = self.scheduler.current().and_then(|c| c.percent);
                if before != Some(pct) {
                    self.scheduler.set_percent(Some(pct));
                    self.notifier.transcription_progress(&id, pct);
                    self.refresh_tray_now();
                }
            },
        );
        match result {
            Ok(rows) => {
                let saved = self.database.save_transcript(
                    &id,
                    &rows,
                    policy::CLOUD_TRANSCRIPTION_ENGINE,
                    &plan_cfg.model,
                    system_start,
                );
                self.scheduler.end_job();
                match saved {
                    Ok(()) => {
                        if self.settings().keep_audio != KeepAudio::UntilTranscribed {
                            if let Err(error) =
                                super::transcode::transcode_recording_dir(&audio_dir)
                            {
                                log::warn!(
                                    target: "recording",
                                    "transcoding completed recording: {error}"
                                );
                            }
                        }
                        self.notifier.recordings_changed(&id);
                        self.refresh_tray_now();
                        self.sweep();
                    }
                    Err(error) => {
                        log::warn!(target: "recording", "saving the transcript: {error}");
                        self.fail_recording(&id, "The transcript couldn't be saved.");
                        self.refresh_tray_now();
                    }
                }
                true
            }
            Err(JobError::Interrupted) => {
                if job.announced {
                    self.unannounce(&mut job);
                }
                drop(job);
                self.scheduler.end_job();
                self.refresh_tray_now();
                true
            }
            Err(error) => {
                self.job_failed(job, false, error);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests;
