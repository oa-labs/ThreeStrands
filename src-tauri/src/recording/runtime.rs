//! The app's handle on meeting recording: the [`RecordingService`] behind a
//! lock, plus everything around it that needs the file system or tells the
//! rest of the app what changed. Commands, the tray, and the tick thread all
//! go through it.
//!
//! Every method that can change the recording ends by publishing: the
//! `recording-state` event goes out when the status changed (anything but
//! the elapsed time), `recordings-changed` when a recording was created,
//! finished, interrupted, deleted, or moved through transcription, and the
//! tray is refreshed. Publishing happens after the service lock is
//! released, so a listener can call back in.
//!
//! Transcription (stage 3) lives here too: the model store, and the
//! scheduler whose step runs on its own thread
//! ([`super::transcribe::scheduler`]).

use super::capture::{AudioInputDevice, CaptureBackend, SystemAudioSupport, Track};
use super::offers::{
    self, MicActivityProbe, OfferEngine, OfferInput, RecordingNotification, TrayOffer,
};
use super::retention;
use super::segments;
use super::settings::{RecordingSettings, TranscriptionModelChoice};
use super::transcribe::cloud::CloudTranscriptionBackend;
use super::transcribe::memory::MemoryProbe;
use super::transcribe::models::{ModelStore, TranscriptionModelStatus};
use super::transcribe::plan;
use super::transcribe::power::PowerSource;
use super::transcribe::scheduler::{Scheduler, TrayTranscription, TrayTranscriptionQueue};
use super::transcribe::Transcriber;
use super::vocabulary::{self, VocabularySuggestion};
use super::{policy, DiskProbe, RecordingPhase, RecordingService, RecordingStatus};
use crate::clock::Clock;
use crate::db::note_entities::{OfferedMeeting, TrayMeeting};
use crate::db::recordings::{MeetingRecording, RecordingState, TrayReview};
use crate::db::Database;
use crate::note_entities::NoteReference;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// Where the runtime reports changes. The app sends Tauri events and
/// refreshes the tray; tests record the calls.
pub trait RecordingNotifier: Send + Sync {
    fn state_changed(&self, status: &RecordingStatus);
    fn recordings_changed(&self, recording_id: &str);
    /// Called after every published change and every tick while a
    /// recording is active, so the tray's elapsed time stays current, and
    /// whenever a transcription after Stop changes.
    fn refresh_tray(
        &self,
        status: &RecordingStatus,
        settings: &RecordingSettings,
        transcribing: Option<&TrayTranscription>,
        queue: &TrayTranscriptionQueue,
        reviews: &[TrayReview],
        offers: &[TrayOffer],
        upcoming: &[TrayMeeting],
        now: SystemTime,
        supported: bool,
    );
    /// A transcription's whole percent changed.
    fn transcription_progress(&self, recording_id: &str, percent: u8);
    /// A transcription model's state or download progress changed.
    fn models_changed(&self, statuses: &[TranscriptionModelStatus]);
    /// Shows a native recording start or stop notification.
    fn show_notification(&self, _notification: &RecordingNotification) {}
    /// Dismisses a previously posted notification by ID.
    fn dismiss_notification(&self, _notification_id: &str) {}
}

/// What transcription needs: the worker, cloud backend, power source, memory
/// probe, and models.
pub struct TranscriptionParts {
    pub transcriber: Arc<dyn Transcriber>,
    pub cloud: Arc<dyn CloudTranscriptionBackend>,
    pub power: Arc<dyn PowerSource>,
    pub memory: Arc<dyn MemoryProbe>,
    pub models: Arc<ModelStore>,
}

/// A transcript as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingTranscript {
    pub recording_id: String,
    pub speaker_labels: bool,
    pub lines: Vec<RecordingTranscriptLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptSpeaker {
    You,
    Others,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingTranscriptLine {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: Option<TranscriptSpeaker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_label: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingCapabilities {
    pub supported: bool,
    pub system_audio: SystemAudioSupport,
    pub speech_analyzer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingsUsage {
    pub recordings: u64,
    pub audio_bytes: u64,
}

const ACTIVE_REFUSAL: &str = "This recording is still in progress. Stop it first.";
const TRANSCRIBING_REFUSAL: &str =
    "Wait for the transcription to finish, or delete the whole recording.";
const UNSUPPORTED_TRANSCRIPTION: &str = "Transcription isn't available on this platform yet.";

fn rfc3339(time: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub struct RecordingRuntime {
    service: Mutex<RecordingService>,
    backend: Arc<dyn CaptureBackend>,
    pub(super) database: Arc<Database>,
    supported: bool,
    pub(super) speech_analyzer: bool,
    audio_root: PathBuf,
    clock: Arc<dyn Clock + Send + Sync>,
    pub(super) notifier: Arc<dyn RecordingNotifier>,
    pub(super) scheduler: Arc<Scheduler>,
    pub(super) cloud: Arc<dyn CloudTranscriptionBackend>,
    settings: Mutex<RecordingSettings>,
    /// The last status published, with its elapsed time zeroed.
    published: Mutex<Option<RecordingStatus>>,
    last_sweep: Mutex<Option<SystemTime>>,
    mic_probe: Arc<dyn MicActivityProbe>,
    offers: Mutex<OfferEngine>,
    current_offers: Mutex<Vec<TrayOffer>>,
    pending_start_notifications: Mutex<HashMap<String, TrayOffer>>,
    cached_meetings: Mutex<Option<(SystemTime, Vec<OfferedMeeting>)>>,
    cached_upcoming: Mutex<Option<(SystemTime, Vec<TrayMeeting>)>>,
    last_upcoming_snapshot: Mutex<Vec<TrayMeeting>>,
    last_tray_minute: Mutex<Option<i64>>,
    cached_event_meta: Mutex<Option<(String, Option<(Option<SystemTime>, Option<String>)>)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl RecordingRuntime {
    pub fn new(
        database: Arc<Database>,
        backend: Arc<dyn CaptureBackend>,
        clock: Arc<dyn Clock + Send + Sync>,
        disk: Arc<dyn DiskProbe>,
        audio_root: PathBuf,
        notifier: Arc<dyn RecordingNotifier>,
        transcription: TranscriptionParts,
    ) -> Self {
        Self::with_mic_probe(
            database,
            backend,
            clock,
            disk,
            audio_root,
            notifier,
            transcription,
            offers::platform_mic_probe(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_mic_probe(
        database: Arc<Database>,
        backend: Arc<dyn CaptureBackend>,
        clock: Arc<dyn Clock + Send + Sync>,
        disk: Arc<dyn DiskProbe>,
        audio_root: PathBuf,
        notifier: Arc<dyn RecordingNotifier>,
        transcription: TranscriptionParts,
        mic_probe: Arc<dyn MicActivityProbe>,
    ) -> Self {
        let settings = database.recording_settings().unwrap_or_else(|error| {
            log::warn!(target: "recording", "reading recording settings: {error}");
            RecordingSettings::default()
        });
        let supported = backend.supported();
        let speech_analyzer = supported && backend.speech_analyzer();
        let scheduler = Arc::new(Scheduler::new(
            transcription.transcriber,
            transcription.power,
            transcription.memory,
            transcription.models.clone(),
        ));
        scheduler.set_transcribe_during_meetings(settings.transcribe_during_meetings);
        // A model becoming ready can start waiting recordings.
        let listener_notifier = notifier.clone();
        let listener_scheduler = Arc::downgrade(&scheduler);
        transcription
            .models
            .set_listener(Arc::new(move |statuses, ready| {
                listener_notifier.models_changed(statuses);
                if ready.is_some() {
                    if let Some(scheduler) = listener_scheduler.upgrade() {
                        scheduler.wake();
                    }
                }
            }));
        Self {
            service: Mutex::new(RecordingService::new(
                database.clone(),
                backend.clone(),
                clock.clone(),
                disk,
                audio_root.clone(),
            )),
            backend,
            database,
            supported,
            speech_analyzer,
            audio_root,
            clock,
            notifier,
            scheduler,
            cloud: transcription.cloud,
            settings: Mutex::new(settings),
            published: Mutex::new(None),
            last_sweep: Mutex::new(None),
            mic_probe,
            offers: Mutex::new(OfferEngine::default()),
            current_offers: Mutex::new(Vec::new()),
            pending_start_notifications: Mutex::new(HashMap::new()),
            cached_meetings: Mutex::new(None),
            cached_upcoming: Mutex::new(None),
            last_upcoming_snapshot: Mutex::new(Vec::new()),
            last_tray_minute: Mutex::new(None),
            cached_event_meta: Mutex::new(None),
        }
    }

    pub fn capabilities(&self) -> RecordingCapabilities {
        RecordingCapabilities {
            supported: self.supported,
            system_audio: lock(&self.service).status().system_audio,
            speech_analyzer: self.speech_analyzer,
        }
    }

    pub fn input_devices(&self) -> Vec<AudioInputDevice> {
        if !self.supported {
            return Vec::new();
        }
        self.backend.list_input_devices()
    }

    pub fn status(&self) -> RecordingStatus {
        lock(&self.service).status()
    }

    pub fn settings(&self) -> RecordingSettings {
        lock(&self.settings).clone()
    }

    /// Whether closing the window hides it (Record Meetings is on or upcoming
    /// meetings are shown in the tray, and this platform has the tray to bring
    /// it back).
    pub fn hide_on_close(&self) -> bool {
        if !self.supported {
            return false;
        }
        let settings = self.settings();
        settings.record_meetings
            || (settings.show_upcoming_meetings_in_tray
                && !lock(&self.last_upcoming_snapshot).is_empty())
    }

    pub fn is_active(&self) -> bool {
        lock(&self.service).status().state != RecordingPhase::Idle
    }

    pub(super) fn active_id(&self) -> Option<String> {
        lock(&self.service).status().recording_id
    }

    fn upcoming_meetings_for(
        &self,
        now: SystemTime,
        settings: &RecordingSettings,
    ) -> Vec<TrayMeeting> {
        if !self.supported || !settings.show_upcoming_meetings_in_tray {
            lock(&self.last_upcoming_snapshot).clear();
            *lock(&self.cached_upcoming) = None;
            return Vec::new();
        }
        if let Some((fetched_at, cached)) = lock(&self.cached_upcoming).as_ref() {
            if now.duration_since(*fetched_at).unwrap_or_default()
                < policy::OFFER_CALENDAR_CACHE_TTL
            {
                *lock(&self.last_upcoming_snapshot) = cached.clone();
                return cached.clone();
            }
        }
        let local_now = chrono::DateTime::<chrono::Local>::from(now);
        let fresh = match self
            .database
            .upcoming_tray_meetings(local_now, policy::MAX_TRAY_MEETINGS)
        {
            Ok(meetings) => meetings,
            Err(error) => {
                log::warn!(target: "recording", "reading upcoming tray meetings: {error}");
                return lock(&self.last_upcoming_snapshot).clone();
            }
        };
        *lock(&self.cached_upcoming) = Some((now, fresh.clone()));
        *lock(&self.last_upcoming_snapshot) = fresh.clone();
        fresh
    }

    pub fn upcoming_meeting(&self, index: usize) -> Option<TrayMeeting> {
        lock(&self.last_upcoming_snapshot).get(index).cloned()
    }

    /// Sends what changed since the last publish. Returns true when it refreshed the tray.
    fn publish(&self) -> bool {
        let status = self.status();
        self.scheduler
            .set_recording_active(status.state != RecordingPhase::Idle);
        let mut comparable = status.clone();
        comparable.elapsed_ms = 0;
        let previous = lock(&self.published).replace(comparable.clone());
        let changed = previous.as_ref() != Some(&comparable);
        if changed {
            self.notifier.state_changed(&status);
            let before = previous.and_then(|p| p.recording_id);
            if let Some(ended) = before.filter(|id| Some(id) != status.recording_id.as_ref()) {
                self.scheduler.recording_stopped(&ended);
                self.notifier.recordings_changed(&ended);
                self.scheduler.wake();
            }
        }
        let refreshed = changed || status.state != RecordingPhase::Idle;
        if refreshed {
            self.refresh_tray_with_status(&status);
        }
        refreshed
    }

    pub fn current_offer(&self, index: usize) -> Option<TrayOffer> {
        lock(&self.current_offers).get(index).cloned()
    }

    #[cfg(test)]
    pub fn current_offers(&self) -> Vec<TrayOffer> {
        lock(&self.current_offers).clone()
    }

    pub fn invalidate_calendar_offers(&self) {
        *lock(&self.cached_meetings) = None;
        *lock(&self.cached_event_meta) = None;
        *lock(&self.cached_upcoming) = None;
        let offer_changed = self.evaluate_offers();
        let previous_upcoming = lock(&self.last_upcoming_snapshot).clone();
        let upcoming = self.upcoming_meetings_for(self.clock.now(), &self.settings());
        let upcoming_changed = upcoming != previous_upcoming;
        if offer_changed || upcoming_changed {
            self.refresh_tray_now();
        }
    }

    pub fn notify_recordings_changed(&self, recording_id: &str) {
        self.notifier.recordings_changed(recording_id);
        self.refresh_tray_now();
    }

    pub fn refresh_tray_for_review(&self) {
        self.refresh_tray_now();
    }

    /// Refreshes the tray outside a publish (transcription progress, review, or upcoming meetings change).
    pub(super) fn refresh_tray_now(&self) {
        self.refresh_tray_with_status(&self.status());
    }

    fn refresh_tray_with_status(&self, status: &RecordingStatus) {
        let now = self.clock.now();
        let settings = self.settings();
        let reviews = self
            .database
            .unreviewed_transcribed_recordings()
            .unwrap_or_default();
        let queue = self.scheduler.tray_queue(
            self.database
                .waiting_recordings_for_tray()
                .unwrap_or_default(),
        );
        let offers = lock(&self.current_offers).clone();
        let upcoming = self.upcoming_meetings_for(now, &settings);
        self.notifier.refresh_tray(
            status,
            &settings,
            self.scheduler.tray().as_ref(),
            &queue,
            &reviews,
            &offers,
            &upcoming,
            now,
            self.supported,
        );
    }

    fn scheduled_meetings(&self, now: SystemTime) -> Vec<OfferedMeeting> {
        if let Some((fetched_at, cached)) = lock(&self.cached_meetings).as_ref() {
            if now.duration_since(*fetched_at).unwrap_or_default()
                < policy::OFFER_CALENDAR_CACHE_TTL
            {
                return cached.clone();
            }
        }
        let fresh = self
            .database
            .active_or_upcoming_meetings(now, policy::OFFER_WINDOW)
            .unwrap_or_default();
        *lock(&self.cached_meetings) = Some((now, fresh.clone()));
        fresh
    }

    fn active_recording_meta(
        &self,
        recording_id: &str,
        event_ref: &NoteReference,
    ) -> (Option<SystemTime>, Option<String>) {
        if let Some((cached_id, meta)) = lock(&self.cached_event_meta).as_ref() {
            if cached_id == recording_id {
                return meta.clone().unwrap_or((None, None));
            }
        }
        let meta = self
            .database
            .cached_event_recording_meta(event_ref)
            .ok()
            .flatten();
        *lock(&self.cached_event_meta) = Some((recording_id.to_string(), meta.clone()));
        meta.unwrap_or((None, None))
    }

    pub fn peek_start_notification(&self, notification_id: &str) -> Option<TrayOffer> {
        lock(&self.pending_start_notifications)
            .get(notification_id)
            .cloned()
    }

    pub fn take_start_notification(&self, notification_id: &str) -> Option<TrayOffer> {
        let offer = lock(&self.pending_start_notifications).remove(notification_id);
        self.notifier.dismiss_notification(notification_id);
        offer
    }

    pub fn dismiss_start_offer(&self, notification_id: &str) {
        lock(&self.offers).dismiss_start_offer(notification_id);
        lock(&self.pending_start_notifications).remove(notification_id);
        self.notifier.dismiss_notification(notification_id);
        self.evaluate_offers();
        self.refresh_tray_now();
    }

    pub fn snooze_stop_nudge(&self, recording_id: &str) {
        let now = self.clock.now();
        lock(&self.offers).snooze_stop_nudge(recording_id, now);
        let matches = {
            let service = lock(&self.service);
            service.status().recording_id.as_deref() == Some(recording_id)
        };
        if matches {
            lock(&self.service).set_still_recording_nudge(false);
            self.notifier
                .dismiss_notification(&format!("stop:{recording_id}"));
            self.publish();
        }
    }

    /// Evaluates active conferencing/calendar offers and post-call silence nudges.
    /// Returns true if `current_offers` changed.
    fn evaluate_offers(&self) -> bool {
        if !self.supported {
            return false;
        }
        let now = self.clock.now();
        let settings = self.settings();
        if !settings.record_meetings || !settings.offer_to_record {
            let empty_mic = offers::MicActivitySnapshot::default();
            let outcome = lock(&self.offers).evaluate(OfferInput {
                now,
                settings: &settings,
                phase: RecordingPhase::Idle,
                recording_id: None,
                recording_title: None,
                recording_join_provider: None,
                scheduled_meetings: &[],
                recording_event_end: None,
                both_tracks_silent_for: Duration::ZERO,
                system_track_silent_for: Duration::ZERO,
                mic: &empty_mic,
            });
            lock(&self.service).set_still_recording_nudge(false);
            lock(&self.pending_start_notifications).clear();
            let had_offers = {
                let mut current = lock(&self.current_offers);
                let had = !current.is_empty();
                current.clear();
                had
            };
            for id in outcome.dismiss_notifications {
                self.notifier.dismiss_notification(&id);
            }
            return had_offers;
        }

        let (phase, recording_id, recording_title, event_ref, both_silent_for, system_silent_for) = {
            let service = lock(&self.service);
            let status = service.status();
            (
                status.state,
                status.recording_id,
                status.title,
                status.event_ref,
                service.both_tracks_silent_for(),
                service.system_track_silent_for(),
            )
        };
        let scheduled = if phase == RecordingPhase::Idle {
            self.scheduled_meetings(now)
        } else {
            Vec::new()
        };
        let (recording_event_end, recording_join_provider) =
            match (recording_id.as_deref(), event_ref.as_ref()) {
                (Some(id), Some(ref_val)) if phase != RecordingPhase::Idle => {
                    self.active_recording_meta(id, ref_val)
                }
                _ => (None, None),
            };
        let mic = self.mic_probe.snapshot();
        let outcome = lock(&self.offers).evaluate(OfferInput {
            now,
            settings: &settings,
            phase,
            recording_id: recording_id.as_deref(),
            recording_title: recording_title.as_deref(),
            recording_join_provider: recording_join_provider.as_deref(),
            scheduled_meetings: &scheduled,
            recording_event_end,
            both_tracks_silent_for: both_silent_for,
            system_track_silent_for: system_silent_for,
            mic: &mic,
        });
        if phase != RecordingPhase::Idle {
            lock(&self.service).set_still_recording_nudge(outcome.still_recording_nudge);
        }
        {
            let mut pending = lock(&self.pending_start_notifications);
            for id in &outcome.dismiss_notifications {
                pending.remove(id);
            }
            for notification in &outcome.notify {
                if let RecordingNotification::OfferStart {
                    notification_id,
                    event_ref,
                    title,
                    attendees,
                    join_url,
                    ..
                } = notification
                {
                    pending.insert(
                        notification_id.clone(),
                        TrayOffer {
                            event_ref: event_ref.clone(),
                            title: title.clone(),
                            attendees: attendees.clone(),
                            badged: true,
                            join_url: join_url.clone(),
                        },
                    );
                }
            }
        }
        let changed = {
            let mut current = lock(&self.current_offers);
            let changed = *current != outcome.offers;
            *current = outcome.offers;
            changed
        };
        for id in outcome.dismiss_notifications {
            self.notifier.dismiss_notification(&id);
        }
        for notification in outcome.notify {
            self.notifier.show_notification(&notification);
        }
        changed
    }

    #[cfg(test)]
    pub fn start(
        &self,
        event_ref: Option<NoteReference>,
        title: &str,
    ) -> Result<RecordingStatus, String> {
        self.start_meeting(event_ref, title, &[])
    }

    pub fn start_meeting(
        &self,
        event_ref: Option<NoteReference>,
        title: &str,
        attendees: &[String],
    ) -> Result<RecordingStatus, String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("A recording needs a title.".into());
        }
        if !self.supported {
            return Err(super::capture::UNSUPPORTED_MESSAGE.into());
        }
        let microphone_uid = self.settings().microphone_device_uid;
        let event_ref_for_mark = event_ref.clone();
        let (result, failed) = {
            let mut service = lock(&self.service);
            let result = service.start_with_options(event_ref, title, microphone_uid, attendees);
            (result, service.take_failed_start())
        };
        if result.is_ok() {
            if let Some(ref ref_val) = event_ref_for_mark {
                lock(&self.offers).mark_event_recorded(ref_val, None);
            }
            self.evaluate_offers();
        }
        let created = result.as_ref().ok().and_then(|s| s.recording_id.clone());
        if let Some(id) = created.or(failed) {
            self.notifier.recordings_changed(&id);
        }
        self.publish();
        result
    }

    /// Continues the interrupted recording `id`: the same recording
    /// carries on in the same audio folder. Refuses when recording is
    /// unsupported or already in progress, and when the row is not the
    /// continuable recording of its own event occurrence.
    pub fn continue_recording(&self, id: &str) -> Result<RecordingStatus, String> {
        if !self.supported {
            return Err(super::capture::UNSUPPORTED_MESSAGE.into());
        }
        if self.is_active() {
            return Err("A recording is already in progress.".into());
        }
        let event_ref = self
            .database
            .recording(id)
            .map_err(String::from)?
            .and_then(|recording| recording.event_ref.clone());
        let Some(event_ref) = event_ref else {
            return Err("This recording can't be continued.".into());
        };
        let recording = match self.continuable_recording(&event_ref)? {
            Some(recording) if recording.id == id => recording,
            _ => return Err("This recording can't be continued.".into()),
        };
        // A transcription of the old audio may still be running; it must
        // let go before the recording reopens.
        self.scheduler.cancel(id);
        self.scheduler.clear_live_bookkeeping(id);
        let microphone_uid = self.settings().microphone_device_uid;
        let result = lock(&self.service).continue_recording(&recording, microphone_uid);
        if result.is_ok() {
            lock(&self.offers).mark_event_recorded(&event_ref, None);
            self.evaluate_offers();
            self.notifier.recordings_changed(id);
        }
        self.publish();
        if result.is_ok() {
            self.scheduler.wake();
        }
        result
    }

    pub fn pause(&self) -> Result<RecordingStatus, String> {
        let result = lock(&self.service).pause();
        if result.is_ok() {
            self.evaluate_offers();
        }
        self.publish();
        result
    }

    pub fn resume(&self) -> Result<RecordingStatus, String> {
        let result = lock(&self.service).resume();
        if result.is_ok() {
            self.evaluate_offers();
        }
        self.publish();
        result
    }

    pub fn stop(&self) -> Result<RecordingStatus, String> {
        let result = lock(&self.service).stop();
        if result.is_ok() {
            self.evaluate_offers();
        }
        self.publish();
        // The stopped recording, or what it was waiting behind, can go on.
        self.scheduler.wake();
        result
    }

    /// Stops a recording in progress, if any. Quitting uses it.
    pub fn stop_if_active(&self) {
        if self.is_active() {
            if let Err(error) = self.stop() {
                log::warn!(target: "recording", "stopping before quit: {error}");
            }
        }
    }

    /// Stops any active recording when the Mac enters system sleep and queues
    /// transcription immediately.
    pub fn stop_for_sleep(&self) {
        if self.is_active() {
            lock(&self.service).stop_for_sleep();
            self.evaluate_offers();
            self.publish();
            self.scheduler.wake();
        }
    }

    /// The once-a-second work: capture health and limits, offers, upcoming
    /// tray meetings countdown, then the daily retention sweep.
    pub fn tick(&self) {
        lock(&self.service).tick();
        let offer_changed = self.evaluate_offers();
        let now = self.clock.now();
        let settings = self.settings();
        let previous_upcoming = lock(&self.last_upcoming_snapshot).clone();
        let upcoming = self.upcoming_meetings_for(now, &settings);
        let upcoming_changed = upcoming != previous_upcoming;
        let now_minute = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
            / 60;
        let prev_minute = lock(&self.last_tray_minute).replace(now_minute);
        let minute_changed = prev_minute != Some(now_minute)
            && settings.show_upcoming_meetings_in_tray
            && !upcoming.is_empty();
        let refreshed = self.publish();
        if !refreshed && (offer_changed || upcoming_changed || minute_changed) {
            self.refresh_tray_now();
        }
        let due = lock(&self.last_sweep).is_none_or(|last| {
            now.duration_since(last).unwrap_or_default() >= policy::RETENTION_SWEEP_INTERVAL
        });
        if due {
            self.sweep();
        }
    }

    pub fn set_settings(&self, mut settings: RecordingSettings) -> Result<(), String> {
        settings.custom_vocabulary =
            policy::sanitize_custom_vocabulary(&settings.custom_vocabulary);
        if !settings.cloud_transcription_enabled {
            settings.cloud_transcription_default = false;
        }
        self.database
            .set_recording_settings(&settings)
            .map_err(String::from)?;
        let keep_changed = lock(&self.settings).keep_audio != settings.keep_audio;
        self.scheduler
            .set_transcribe_during_meetings(settings.transcribe_during_meetings);
        *lock(&self.settings) = settings.clone();
        *lock(&self.cached_meetings) = None;
        *lock(&self.cached_upcoming) = None;
        self.evaluate_offers();
        self.refresh_tray_now();
        if keep_changed {
            self.sweep();
        }
        // Another model may be chosen, and ready.
        self.scheduler.wake();
        Ok(())
    }

    /// Startup crash recovery. A recording still marked in progress belongs
    /// to a process that is gone: its last segment's header is repaired,
    /// and it is marked interrupted with the length and end of the audio it
    /// saved. Runs before anything can start a new recording.
    pub fn recover(&self) -> usize {
        let rows = match self.database.recording_audio() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!(target: "recording", "listing recordings to recover: {error}");
                return 0;
            }
        };
        let mut recovered = 0;
        for row in rows
            .into_iter()
            .filter(|row| row.state == RecordingState::Recording)
        {
            let dir = Path::new(&row.audio_dir);
            if let Err(error) = segments::repair_dir(dir) {
                log::warn!(target: "recording", "repairing interrupted audio: {error}");
            }
            let saved = Track::ALL.map(|track| segments::saved_track(dir, track));
            let duration_ms = saved.iter().map(|t| t.audio_ms).max().unwrap_or(0);
            let end_ms = saved.iter().map(|t| t.end_ms).max().unwrap_or(0);
            let ended_at = chrono::DateTime::parse_from_rfc3339(&row.started_at)
                .map(|start| rfc3339(SystemTime::from(start) + Duration::from_millis(end_ms)))
                .unwrap_or_else(|_| row.started_at.clone());
            match self.database.finish_recording(
                &row.id,
                &ended_at,
                duration_ms as i64,
                RecordingState::Interrupted,
                None,
            ) {
                Ok(()) => recovered += 1,
                Err(error) => log::warn!(target: "recording", "marking interrupted: {error}"),
            }
        }
        // Anything the loop could not finish still must not look live.
        if let Err(error) = self.database.mark_interrupted_recordings() {
            log::warn!(target: "recording", "marking interrupted: {error}");
        }
        // A transcription ended with the process that ran it; start over.
        if let Err(error) = self.database.reset_transcribing_recordings() {
            log::warn!(target: "recording", "resetting transcriptions: {error}");
        }
        recovered
    }

    /// Deletes audio past **Keep Audio**. Returns how many recordings lost
    /// their audio.
    pub fn sweep(&self) -> usize {
        let now = self.clock.now();
        *lock(&self.last_sweep) = Some(now);
        let keep = lock(&self.settings).keep_audio;
        let rows = match self.database.recording_audio() {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!(target: "recording", "listing recordings for retention: {error}");
                return 0;
            }
        };
        let active = self.active_id();
        let transcribing = self.scheduler.current().map(|job| job.recording_id);
        let mut deleted = 0;
        for row in rows {
            let busy = Some(&row.id) == active.as_ref()
                || Some(&row.id) == transcribing.as_ref()
                || row.state == RecordingState::Transcribing;
            if busy || !retention::audio_expired(keep, &row, now) {
                continue;
            }
            if self.remove_audio(&row).is_ok() {
                deleted += 1;
                self.notifier.recordings_changed(&row.id);
            }
        }
        deleted
    }

    fn remove_audio(&self, row: &crate::db::recordings::RecordingAudio) -> Result<(), String> {
        retention::delete_audio_dir(&self.audio_root, row)
            .map_err(|error| format!("Couldn't delete the recording's audio: {error}"))?;
        self.database
            .mark_recording_audio_deleted(&row.id, &rfc3339(self.clock.now()))
            .map_err(String::from)
    }

    fn refuse_active(&self, id: &str) -> Result<(), String> {
        if self.active_id().as_deref() == Some(id) {
            return Err(ACTIVE_REFUSAL.into());
        }
        Ok(())
    }

    pub fn delete_recording(&self, id: &str) -> Result<(), String> {
        self.refuse_active(id)?;
        self.scheduler.cancel(id);
        let row = self
            .database
            .recording_audio_of(id)
            .map_err(String::from)?
            .ok_or("This recording no longer exists.")?;
        retention::delete_audio_dir(&self.audio_root, &row)
            .map_err(|error| format!("Couldn't delete the recording's audio: {error}"))?;
        self.database.delete_recording(id).map_err(String::from)?;
        self.notify_recordings_changed(id);
        Ok(())
    }

    /// Dismisses a recording's review (Don't Review): the recording, its
    /// audio, and its transcript stay, but it leaves the tray's Review
    /// list. Like a deletion, this publishes `recordings-changed` and
    /// refreshes the tray so the menu bar rebuilds without it.
    pub fn dismiss_recording_review(&self, id: &str) -> Result<(), String> {
        self.refuse_active(id)?;
        self.database
            .dismiss_recording_review(id, &rfc3339(self.clock.now()))
            .map_err(String::from)?;
        self.notify_recordings_changed(id);
        Ok(())
    }

    pub fn delete_recording_audio(&self, id: &str) -> Result<(), String> {
        self.refuse_active(id)?;
        if self
            .scheduler
            .current()
            .is_some_and(|job| job.recording_id == id)
        {
            return Err(TRANSCRIBING_REFUSAL.into());
        }
        let row = self
            .database
            .recording_audio_of(id)
            .map_err(String::from)?
            .ok_or("This recording no longer exists.")?;
        if row.audio_deleted_at.is_none() {
            self.remove_audio(&row)?;
        }
        self.notifier.recordings_changed(id);
        Ok(())
    }

    pub fn usage(&self) -> Result<RecordingsUsage, String> {
        Ok(RecordingsUsage {
            recordings: self
                .database
                .recording_count()
                .map_err(String::from)?
                .max(0) as u64,
            audio_bytes: segments::dir_bytes(&self.audio_root),
        })
    }

    /// Deletes every recording's audio except the one in progress and the
    /// one being transcribed.
    pub fn delete_all_audio(&self) -> Result<(), String> {
        let active = self.active_id();
        let transcribing = self.scheduler.current().map(|job| job.recording_id);
        let rows = self.database.recording_audio().map_err(String::from)?;
        let mut first_error = None;
        for row in rows {
            if Some(&row.id) == active.as_ref()
                || Some(&row.id) == transcribing.as_ref()
                || row.audio_deleted_at.is_some()
            {
                continue;
            }
            match self.remove_audio(&row) {
                Ok(()) => self.notifier.recordings_changed(&row.id),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Deletes every recording except the one in progress.
    pub fn delete_all_recordings(&self) -> Result<(), String> {
        let active = self.active_id();
        let rows = self.database.recording_audio().map_err(String::from)?;
        let mut first_error = None;
        for row in rows {
            if Some(&row.id) == active.as_ref() {
                continue;
            }
            self.scheduler.cancel(&row.id);
            let removed = retention::delete_audio_dir(&self.audio_root, &row)
                .map_err(|error| format!("Couldn't delete the recording's audio: {error}"))
                .and_then(|()| {
                    self.database
                        .delete_recording(&row.id)
                        .map(|_| ())
                        .map_err(String::from)
                });
            match removed {
                Ok(()) => self.notifier.recordings_changed(&row.id),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        self.refresh_tray_now();
        first_error.map_or(Ok(()), Err)
    }

    /// Whether a recording has no audio on disk: deleted, or never saved.
    fn audio_missing(recording: &MeetingRecording) -> bool {
        recording.audio_deleted
            || (recording.state != RecordingState::Recording
                && Track::ALL.iter().all(|&track| {
                    segments::saved_track(Path::new(&recording.audio_dir), track).audio_ms == 0
                }))
    }

    /// The recording of an occurrence that can be continued, with what
    /// only the runtime knows filled in: `None` when recording is
    /// unsupported or its audio is not on disk.
    pub fn continuable_recording(
        &self,
        event: &NoteReference,
    ) -> Result<Option<MeetingRecording>, String> {
        if !self.supported {
            return Ok(None);
        }
        let Some(mut recording) = self
            .database
            .continuable_recording(event)
            .map_err(String::from)?
        else {
            return Ok(None);
        };
        self.annotate(&mut recording);
        if recording.audio_deleted {
            return Ok(None);
        }
        recording.continuable = true;
        Ok(Some(recording))
    }

    /// An event occurrence's recordings, newest first, with what only the
    /// runtime knows: missing audio, transcription progress, and which
    /// one (if any) can be continued.
    pub fn list_recordings(&self, event: &NoteReference) -> Result<Vec<MeetingRecording>, String> {
        let mut recordings = self.database.list_recordings(event).map_err(String::from)?;
        for recording in &mut recordings {
            self.annotate(recording);
        }
        if self.supported {
            if let Some(continuable) = self
                .database
                .continuable_recording(event)
                .ok()
                .flatten()
                .filter(|recording| !Self::audio_missing(recording))
                .map(|recording| recording.id)
            {
                for recording in &mut recordings {
                    recording.continuable = recording.id == continuable;
                }
            }
        }
        Ok(recordings)
    }

    /// Fills in a listed recording's missing audio and progress.
    pub(super) fn annotate(&self, recording: &mut MeetingRecording) {
        recording.audio_deleted = Self::audio_missing(recording);
        if !recording.audio_deleted
            && matches!(
                recording.state,
                RecordingState::Recorded | RecordingState::Interrupted
            )
        {
            recording.transcription_wait_reason = self.scheduler.wait_reason();
        }
        if recording.state == RecordingState::Transcribing {
            recording.transcription_percent = self
                .scheduler
                .current()
                .filter(|job| job.recording_id == recording.id)
                .and_then(|job| job.percent)
                .or(Some(0));
        }
    }

    fn refuse_unsupported(&self) -> Result<(), String> {
        if self.supported {
            Ok(())
        } else {
            Err(UNSUPPORTED_TRANSCRIPTION.into())
        }
    }

    /// Retries failed audio or requests a saved recording as the next transcription.
    pub fn transcribe_recording(&self, id: &str) -> Result<(), String> {
        self.refuse_unsupported()?;
        let recording = self
            .database
            .recording(id)
            .map_err(String::from)?
            .ok_or("This recording no longer exists.")?;
        match recording.state {
            RecordingState::Recorded | RecordingState::Interrupted | RecordingState::Failed => {}
            RecordingState::Recording => return Err(ACTIVE_REFUSAL.into()),
            RecordingState::Transcribing => {
                return Err("This recording is already being transcribed.".into())
            }
            RecordingState::Transcribed => {
                return Err("This recording is already transcribed.".into())
            }
        }
        if recording.audio_deleted || plan::plan(Path::new(&recording.audio_dir), true).is_empty() {
            return Err("This recording has no audio to transcribe.".into());
        }
        if recording.state == RecordingState::Failed {
            self.database
                .set_recording_state(id, RecordingState::Recorded, None)
                .map_err(String::from)?;
        }
        self.scheduler.request_next(id);
        self.notify_recordings_changed(id);
        Ok(())
    }

    /// A transcribed recording's transcript, in time order, without the
    /// lines dropped as echo.
    pub fn recording_transcript(&self, id: &str) -> Result<RecordingTranscript, String> {
        let recording = self
            .database
            .recording(id)
            .map_err(String::from)?
            .ok_or("This recording no longer exists.")?;
        if recording.state != RecordingState::Transcribed {
            return Err("This recording hasn't been transcribed yet.".into());
        }
        let speaker_labels = recording
            .tracks
            .iter()
            .any(|track| track.track == Track::System && track.first_frame_offset_ms.is_some());
        let lines = self
            .database
            .transcript_rows(id)
            .map_err(String::from)?
            .into_iter()
            .filter(|row| !row.dropped_as_echo)
            .map(|row| RecordingTranscriptLine {
                start_ms: row.start_ms,
                end_ms: row.end_ms,
                speaker: speaker_labels.then_some(match row.track {
                    Track::Mic => TranscriptSpeaker::You,
                    Track::System => TranscriptSpeaker::Others,
                }),
                speaker_label: if speaker_labels && row.track == Track::System {
                    row.speaker_label
                } else {
                    None
                },
                text: row.text,
            })
            .collect();
        Ok(RecordingTranscript {
            recording_id: id.to_string(),
            speaker_labels,
            lines,
        })
    }

    /// Scans Sent email locally for recurring domain terms, acronyms, and
    /// proper nouns. Excludes the user's own identity names and signatures, and
    /// never saves suggestions automatically.
    pub fn suggest_vocabulary(&self) -> Result<Vec<VocabularySuggestion>, String> {
        let existing = self.settings().custom_vocabulary;
        let messages = self
            .database
            .sent_message_texts_for_vocabulary(policy::SENT_VOCAB_SCAN_LIMIT)
            .map_err(String::from)?;
        let mut own_names = Vec::new();
        for account in self.database.list_accounts().unwrap_or_default() {
            if let Some(name) = account.display_name {
                own_names.push(name);
            }
            if let Some(nick) = account.nickname {
                own_names.push(nick);
            }
            own_names.push(account.email);
        }
        for (display_name, address) in self
            .database
            .cached_gmail_identity_names()
            .unwrap_or_default()
        {
            if let Some(name) = display_name {
                own_names.push(name);
            }
            own_names.push(address);
        }
        let signatures: Vec<String> = self
            .database
            .signature_library()
            .map(|lib| {
                lib.signatures
                    .into_iter()
                    .filter_map(|sig| {
                        let text = sig.text.trim();
                        if !text.is_empty() {
                            Some(text.to_string())
                        } else {
                            let stripped = crate::html_plain_text::html_to_text(&sig.html);
                            let trimmed = stripped.trim();
                            (!trimmed.is_empty()).then(|| trimmed.to_string())
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let exclusions = vocabulary::VocabularyExclusions {
            own_names,
            signatures,
        };
        Ok(vocabulary::extract_vocabulary_suggestions_with_exclusions(
            &messages,
            &existing,
            &exclusions,
        ))
    }

    /// Explicitly uploads an existing recording's per-track audio for cloud
    /// transcription, preserving any prior transcript if the upload fails.
    pub fn cloud_transcribe_recording(
        &self,
        id: &str,
        provider: crate::ai::AiProvider,
        model: &str,
        endpoint: Option<&str>,
        diarize: bool,
        api_key: &str,
    ) -> Result<RecordingTranscript, String> {
        self.cloud_transcribe_recording_with_requests(
            id,
            provider,
            model,
            endpoint,
            diarize,
            api_key,
            &crate::ai::requests::RUNTIME,
        )
    }

    pub(crate) fn cloud_transcribe_recording_with_requests(
        &self,
        id: &str,
        provider: crate::ai::AiProvider,
        model: &str,
        endpoint: Option<&str>,
        diarize: bool,
        api_key: &str,
        requests: &crate::ai::requests::Runtime,
    ) -> Result<RecordingTranscript, String> {
        self.refuse_unsupported()?;
        let settings = self.settings();
        if !settings.cloud_transcription_enabled
            || !settings.cloud_transcription_disclosure_acknowledged
        {
            return Err(
                "Turn on Cloud Transcription in Settings → Meeting Recording and confirm the privacy disclosure first."
                    .into(),
            );
        }
        if self
            .scheduler
            .current()
            .is_some_and(|job| job.recording_id == id)
        {
            return Err("This recording is already being transcribed.".into());
        }
        let recording = self
            .database
            .recording(id)
            .map_err(String::from)?
            .ok_or("This recording no longer exists.")?;
        match recording.state {
            RecordingState::Recording => return Err(ACTIVE_REFUSAL.into()),
            RecordingState::Transcribing => {
                return Err("This recording is already being transcribed.".into())
            }
            RecordingState::Recorded
            | RecordingState::Interrupted
            | RecordingState::Transcribed
            | RecordingState::Failed => {}
        }
        if recording.audio_deleted || plan::plan(Path::new(&recording.audio_dir), true).is_empty() {
            return Err("This recording has no audio to transcribe.".into());
        }

        let previous_state = recording.state;
        let previous_error = recording.error.clone();
        let attendees = self.database.recording_attendees(id).unwrap_or_default();
        let headphones = recording
            .tracks
            .iter()
            .any(|t| t.track == Track::System && t.is_headphones == Some(true));
        let audio_dir = PathBuf::from(&recording.audio_dir);
        let system_start = plan::standing(&audio_dir, true, |_| true)
            .system_start_ms
            .map(|start| start as i64);

        self.database
            .set_recording_state(id, RecordingState::Transcribing, None)
            .map_err(String::from)?;
        self.notifier.recordings_changed(id);
        self.notifier.transcription_progress(id, 0);

        let result = super::transcribe::cloud::transcribe_recording_cloud(
            self.cloud.as_ref(),
            requests,
            super::transcribe::cloud::CloudJobInput {
                recording_id: id,
                title: &recording.title,
                attendees: &attendees,
                audio_dir: &audio_dir,
                provider,
                model,
                endpoint,
                api_key,
                language: settings.transcription_language.as_deref(),
                custom_vocabulary: &settings.custom_vocabulary,
                diarize,
                headphones,
            },
            None,
            |percent| self.notifier.transcription_progress(id, percent),
        );

        match result {
            Ok(rows) => {
                self.database
                    .save_transcript(
                        id,
                        &rows,
                        policy::CLOUD_TRANSCRIPTION_ENGINE,
                        model.trim(),
                        system_start,
                    )
                    .map_err(String::from)?;
                if settings.keep_audio != super::settings::KeepAudio::UntilTranscribed {
                    if let Err(error) =
                        super::transcribe::transcode::transcode_recording_dir(&audio_dir)
                    {
                        log::warn!(target: "recording", "transcoding completed recording: {error}");
                    }
                }
                self.notifier.recordings_changed(id);
                self.refresh_tray_now();
                self.sweep();
                self.recording_transcript(id)
            }
            Err(error) => {
                let message = match error {
                    super::transcribe::JobError::Failed(msg) => msg,
                    super::transcribe::JobError::Cancelled => {
                        "Cloud transcription was cancelled.".into()
                    }
                    super::transcribe::JobError::Interrupted => {
                        "Cloud transcription was interrupted.".into()
                    }
                };
                if previous_state == RecordingState::Transcribed {
                    let _ = self.database.set_recording_state(
                        id,
                        RecordingState::Transcribed,
                        previous_error.as_deref(),
                    );
                } else {
                    let _ = self.database.set_recording_state(
                        id,
                        RecordingState::Failed,
                        Some(&message),
                    );
                }
                self.notifier.recordings_changed(id);
                self.refresh_tray_now();
                Err(message)
            }
        }
    }

    pub fn transcription_models(&self) -> Result<Vec<TranscriptionModelStatus>, String> {
        self.refuse_unsupported()?;
        Ok(self.scheduler.models.statuses())
    }

    /// Starts a model download in the background. Returns the download's
    /// thread so tests can wait for it.
    pub fn download_transcription_model(
        &self,
        model: TranscriptionModelChoice,
    ) -> Result<std::thread::JoinHandle<()>, String> {
        self.refuse_unsupported()?;
        self.scheduler.models.start_download(model)
    }

    pub fn cancel_transcription_model_download(
        &self,
        model: TranscriptionModelChoice,
    ) -> Result<(), String> {
        self.refuse_unsupported()?;
        self.scheduler.models.cancel_download(model);
        Ok(())
    }

    pub fn delete_transcription_model(
        &self,
        model: TranscriptionModelChoice,
    ) -> Result<(), String> {
        self.refuse_unsupported()?;
        self.scheduler.check_model_unused(model)?;
        self.scheduler.models.delete(model)
    }

    /// Stops a running transcription (the app is quitting); its recording
    /// is transcribed again at the next launch.
    pub fn cancel_transcription(&self) {
        self.scheduler.cancel_all();
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
