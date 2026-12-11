//! Recording offers and post-call "Still recording?" nudges.
//!
//! Pure decisions live in [`OfferEngine`], which watches:
//! - upcoming or active calendar meetings (`OFFER_WINDOW`);
//! - active microphone processes from Core Audio (or a test probe), filtered
//!   through [`policy::classify_bundle_id`] so conferencing apps (always) and
//!   browsers (only during scheduled meetings) raise a delayed tray offer & badge
//!   while dictation tools and ThreeStrands' own PID are ignored;
//! - silence after a call app releases the microphone or past the event's end
//!   time, raising a tray / indicator nudge without ever stopping automatically.

use super::policy::{self, MicProcessKind};
use super::settings::RecordingSettings;
use super::RecordingPhase;
use crate::db::note_entities::OfferedMeeting;
use crate::note_entities::NoteReference;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMicProcess {
    pub pid: i32,
    pub bundle_id: Option<String>,
    pub name: Option<String>,
    pub running_input: bool,
    pub running_output: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MicActivitySnapshot {
    pub mic_running: bool,
    pub processes: Vec<ActiveMicProcess>,
    pub running_conferencing_apps: Vec<String>,
}

/// An offer shown in the tray menu (and optionally as a tray icon badge).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayOffer {
    pub event_ref: Option<NoteReference>,
    pub title: String,
    pub attendees: Vec<String>,
    /// True when a conferencing app or in-meeting browser held the mic past `OFFER_MIC_DELAY`.
    pub badged: bool,
    /// Validated join link for scheduled meetings; `None` for unscheduled calls.
    pub join_url: Option<String>,
}

pub trait MicActivityProbe: Send + Sync {
    fn snapshot(&self) -> MicActivitySnapshot;
}

#[cfg(any(not(target_os = "macos"), test))]
pub struct NullMicProbe;

#[cfg(any(not(target_os = "macos"), test))]
impl MicActivityProbe for NullMicProbe {
    fn snapshot(&self) -> MicActivitySnapshot {
        MicActivitySnapshot::default()
    }
}

pub fn platform_mic_probe() -> Arc<dyn MicActivityProbe> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(mac::MacMicProbe::new())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(NullMicProbe)
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{ActiveMicProcess, MicActivityProbe, MicActivitySnapshot};
    use crate::recording::policy::{self, MicProcessKind};
    use objc2::{msg_send, rc::Retained, ClassType};
    use objc2_app_kit::{NSRunningApplication, NSWorkspace};
    use objc2_core_audio::{
        kAudioDevicePropertyDeviceIsRunningSomewhere, kAudioHardwarePropertyDefaultInputDevice,
        kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain,
        kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioProcessPropertyBundleID,
        kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyIsRunningOutput,
        kAudioProcessPropertyPID, AudioObjectAddPropertyListener, AudioObjectGetPropertyData,
        AudioObjectGetPropertyDataSize, AudioObjectID, AudioObjectPropertyAddress,
        AudioObjectRemovePropertyListener,
    };
    use objc2_core_foundation::{CFRetained, CFString};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    use std::sync::Once;

    const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;
    static MIC_ACTIVITY_EPOCH: AtomicU64 = AtomicU64::new(0);
    static WATCHED_INPUT_DEVICE: AtomicU32 = AtomicU32::new(0);

    fn address(selector: u32) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress {
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        }
    }

    unsafe extern "C-unwind" fn on_mic_activity_change(
        _object: AudioObjectID,
        _count: u32,
        _addresses: NonNull<AudioObjectPropertyAddress>,
        _client: *mut c_void,
    ) -> i32 {
        MIC_ACTIVITY_EPOCH.fetch_add(1, Ordering::Relaxed);
        0
    }

    fn ensure_default_input_listener() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let mut addr = address(kAudioHardwarePropertyDefaultInputDevice);
            // SAFETY: callback touches only atomics and lives for the process lifetime.
            let _ = unsafe {
                AudioObjectAddPropertyListener(
                    SYSTEM,
                    NonNull::from(&mut addr),
                    Some(on_mic_activity_change),
                    std::ptr::null_mut(),
                )
            };
        });
    }

    fn sync_device_running_listener(device: AudioObjectID) {
        let prev = WATCHED_INPUT_DEVICE.swap(device, Ordering::AcqRel);
        if prev == device {
            return;
        }
        let mut addr = address(kAudioDevicePropertyDeviceIsRunningSomewhere);
        if prev != 0 {
            // SAFETY: symmetric removal for a previously added static callback.
            unsafe {
                AudioObjectRemovePropertyListener(
                    prev,
                    NonNull::from(&mut addr),
                    Some(on_mic_activity_change),
                    std::ptr::null_mut(),
                );
            }
        }
        if device != 0 {
            // SAFETY: static callback touches only atomics.
            unsafe {
                AudioObjectAddPropertyListener(
                    device,
                    NonNull::from(&mut addr),
                    Some(on_mic_activity_change),
                    std::ptr::null_mut(),
                );
            }
        }
    }

    unsafe fn get_u32(object: AudioObjectID, selector: u32) -> Option<u32> {
        let mut value: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let mut addr = address(selector);
        let status = AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        );
        (status == 0).then_some(value)
    }

    unsafe fn get_i32(object: AudioObjectID, selector: u32) -> Option<i32> {
        let mut value: i32 = 0;
        let mut size = size_of::<i32>() as u32;
        let mut addr = address(selector);
        let status = AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        );
        (status == 0).then_some(value)
    }

    unsafe fn get_ids(object: AudioObjectID, selector: u32) -> Option<Vec<AudioObjectID>> {
        let mut addr = address(selector);
        let mut size = 0u32;
        if AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
        ) != 0
        {
            return None;
        }
        let count = size as usize / size_of::<AudioObjectID>();
        if count == 0 {
            return Some(Vec::new());
        }
        let mut ids = vec![0u32; count];
        if AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(ids.as_mut_ptr()).cast(),
        ) != 0
        {
            return None;
        }
        ids.truncate(size as usize / size_of::<AudioObjectID>());
        Some(ids)
    }

    unsafe fn get_cfstring(object: AudioObjectID, selector: u32) -> Option<String> {
        let mut value: *const CFString = std::ptr::null();
        let mut size = size_of::<*const CFString>() as u32;
        let mut addr = address(selector);
        if AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        ) != 0
        {
            return None;
        }
        let ptr = NonNull::new(value as *mut CFString)?;
        // Core Audio CFString properties follow the Create rule.
        let owned = CFRetained::from_raw(ptr);
        Some(owned.to_string())
    }

    pub struct MacMicProbe;

    impl MacMicProbe {
        pub fn new() -> Self {
            ensure_default_input_listener();
            Self
        }
    }

    impl MicActivityProbe for MacMicProbe {
        fn snapshot(&self) -> MicActivitySnapshot {
            ensure_default_input_listener();
            let device =
                unsafe { get_u32(SYSTEM, kAudioHardwarePropertyDefaultInputDevice) }.unwrap_or(0);
            sync_device_running_listener(device);
            let mic_running = device != 0
                && unsafe { get_u32(device, kAudioDevicePropertyDeviceIsRunningSomewhere) }
                    .is_some_and(|v| v != 0);
            let own_pid = std::process::id() as i32;
            let process_objects =
                unsafe { get_ids(SYSTEM, kAudioHardwarePropertyProcessObjectList) }
                    .unwrap_or_default();
            let mut processes = Vec::new();
            for obj in process_objects {
                let running_input = unsafe { get_u32(obj, kAudioProcessPropertyIsRunningInput) }
                    .is_some_and(|v| v != 0);
                let running_output = unsafe { get_u32(obj, kAudioProcessPropertyIsRunningOutput) }
                    .is_some_and(|v| v != 0);
                if !running_input && !running_output {
                    continue;
                }
                let Some(pid) = (unsafe { get_i32(obj, kAudioProcessPropertyPID) }) else {
                    continue;
                };
                if pid <= 0 || pid == own_pid {
                    continue;
                }
                let mut bundle_id = unsafe { get_cfstring(obj, kAudioProcessPropertyBundleID) }
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let mut name = None;
                // SAFETY: `runningApplicationWithProcessIdentifier:` is standard AppKit Cocoa API
                // taking `pid_t` (`libc::pid_t`) and returning nullable `NSRunningApplication *`.
                let app: Option<Retained<NSRunningApplication>> = unsafe {
                    msg_send![
                        NSRunningApplication::class(),
                        runningApplicationWithProcessIdentifier: pid as libc::pid_t
                    ]
                };
                if let Some(app) = app {
                    if bundle_id.is_none() {
                        bundle_id = app
                            .bundleIdentifier()
                            .map(|id| id.to_string())
                            .filter(|s| !s.is_empty());
                    }
                    name = app.localizedName().map(|n| n.to_string());
                }
                processes.push(ActiveMicProcess {
                    pid,
                    bundle_id,
                    name,
                    running_input,
                    running_output,
                });
            }
            let running_apps = NSWorkspace::sharedWorkspace().runningApplications();
            let mut running_conferencing_apps = Vec::new();
            for app in running_apps {
                if let Some(bundle) = app.bundleIdentifier() {
                    let bundle_str = bundle.to_string().trim().to_string();
                    if !bundle_str.is_empty()
                        && matches!(
                            policy::classify_bundle_id(&bundle_str),
                            MicProcessKind::Conferencing { .. }
                        )
                    {
                        running_conferencing_apps.push(bundle_str);
                    }
                }
            }
            MicActivitySnapshot {
                mic_running,
                processes,
                running_conferencing_apps,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopPromptReason {
    CallEndedAndPastEnd,
    CallEndedAndSilent,
    PastEndAndSilent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingNotification {
    OfferStart {
        notification_id: String,
        event_ref: Option<NoteReference>,
        title: String,
        attendees: Vec<String>,
        is_scheduled: bool,
        join_url: Option<String>,
        before_start: bool,
    },
    OfferStop {
        notification_id: String,
        recording_id: String,
        title: String,
        reason: StopPromptReason,
    },
}

pub struct OfferInput<'a> {
    pub now: SystemTime,
    pub settings: &'a RecordingSettings,
    pub phase: RecordingPhase,
    pub recording_id: Option<&'a str>,
    pub recording_title: Option<&'a str>,
    pub recording_join_provider: Option<&'a str>,
    pub scheduled_meetings: &'a [OfferedMeeting],
    pub recording_event_end: Option<SystemTime>,
    pub both_tracks_silent_for: Duration,
    pub system_track_silent_for: Duration,
    pub mic: &'a MicActivitySnapshot,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfferOutcome {
    pub offers: Vec<TrayOffer>,
    pub still_recording_nudge: bool,
    pub stop_reason: Option<StopPromptReason>,
    pub notify: Vec<RecordingNotification>,
    pub dismiss_notifications: Vec<String>,
}

fn event_target_key(event_ref: &NoteReference) -> String {
    event_ref.target().unwrap_or_else(|_| event_ref.id.clone())
}

fn start_offer_key(event_ref: &NoteReference, start: SystemTime) -> String {
    let secs = start
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{}:{secs}", event_target_key(event_ref))
}

fn provider_matches_app_name(provider: &str, app_name: &str) -> bool {
    let p = provider.trim();
    !p.is_empty()
        && (app_name.eq_ignore_ascii_case(p)
            || (p.eq_ignore_ascii_case("Teams") && app_name == "Microsoft Teams")
            || (p.eq_ignore_ascii_case("Chime") && app_name == "Amazon Chime"))
}

#[derive(Debug)]
pub struct OfferEngine {
    own_pid: i32,
    mic_active_since: Option<SystemTime>,
    call_app_seen_during_recording: bool,
    call_app_released_at: Option<SystemTime>,
    last_recording_id: Option<String>,
    prompted_start_keys: HashSet<String>,
    dismissed_start_keys: HashSet<String>,
    recorded_event_targets: HashSet<String>,
    active_start_notifications: HashMap<String, String>,
    last_unscheduled_notify: HashMap<&'static str, SystemTime>,
    seen_conferencing_apps_during_recording: HashSet<String>,
    stop_nudge_snoozed_at: Option<SystemTime>,
    active_stop_notification_id: Option<String>,
}

impl Default for OfferEngine {
    fn default() -> Self {
        Self::new(std::process::id() as i32)
    }
}

impl OfferEngine {
    pub fn new(own_pid: i32) -> Self {
        Self {
            own_pid,
            mic_active_since: None,
            call_app_seen_during_recording: false,
            call_app_released_at: None,
            last_recording_id: None,
            prompted_start_keys: HashSet::new(),
            dismissed_start_keys: HashSet::new(),
            recorded_event_targets: HashSet::new(),
            active_start_notifications: HashMap::new(),
            last_unscheduled_notify: HashMap::new(),
            seen_conferencing_apps_during_recording: HashSet::new(),
            stop_nudge_snoozed_at: None,
            active_stop_notification_id: None,
        }
    }

    fn reset(&mut self) {
        self.mic_active_since = None;
        self.call_app_seen_during_recording = false;
        self.call_app_released_at = None;
        self.last_recording_id = None;
        self.active_start_notifications.clear();
        self.seen_conferencing_apps_during_recording.clear();
        self.stop_nudge_snoozed_at = None;
        self.active_stop_notification_id = None;
    }

    pub fn mark_event_recorded(&mut self, event_ref: &NoteReference, start: Option<SystemTime>) {
        let target_key = event_target_key(event_ref);
        self.recorded_event_targets.insert(target_key);
        if let Some(start) = start {
            self.prompted_start_keys
                .insert(start_offer_key(event_ref, start));
        }
    }

    pub fn dismiss_start_offer(&mut self, notification_id: &str) {
        if let Some(key) = notification_id.strip_prefix("start:") {
            self.prompted_start_keys.insert(key.to_string());
            self.dismissed_start_keys.insert(key.to_string());
            self.active_start_notifications.remove(key);
        }
    }

    pub fn snooze_stop_nudge(&mut self, recording_id: &str, now: SystemTime) {
        if self.last_recording_id.as_deref() == Some(recording_id) {
            self.stop_nudge_snoozed_at = Some(now);
            self.active_stop_notification_id = None;
        }
    }

    fn classify_active_mic<'a>(
        &self,
        mic: &'a MicActivitySnapshot,
    ) -> (Option<&'static str>, bool) {
        let mut conferencing_app: Option<&'static str> = None;
        let mut browser = false;
        for proc_info in &mic.processes {
            if proc_info.pid == self.own_pid || !proc_info.running_input {
                continue;
            }
            let Some(bundle_id) = proc_info.bundle_id.as_deref() else {
                continue;
            };
            match policy::classify_bundle_id(bundle_id) {
                MicProcessKind::Denied | MicProcessKind::Other => {}
                MicProcessKind::Conferencing { app_name } => {
                    conferencing_app.get_or_insert(app_name);
                }
                MicProcessKind::Browser => {
                    browser = true;
                }
            }
        }
        (conferencing_app, browser)
    }

    fn classify_active_audio<'a>(
        &self,
        mic: &'a MicActivitySnapshot,
    ) -> (Option<&'static str>, bool, bool) {
        let mut conferencing_app: Option<&'static str> = None;
        let mut browser_input = false;
        let mut browser_output = false;
        for proc_info in &mic.processes {
            if proc_info.pid == self.own_pid
                || (!proc_info.running_input && !proc_info.running_output)
            {
                continue;
            }
            let Some(bundle_id) = proc_info.bundle_id.as_deref() else {
                continue;
            };
            match policy::classify_bundle_id(bundle_id) {
                MicProcessKind::Denied | MicProcessKind::Other => {}
                MicProcessKind::Conferencing { app_name } => {
                    conferencing_app.get_or_insert(app_name);
                }
                MicProcessKind::Browser => {
                    if proc_info.running_input {
                        browser_input = true;
                    }
                    if proc_info.running_output {
                        browser_output = true;
                    }
                }
            }
        }
        (conferencing_app, browser_input, browser_output)
    }

    fn drain_start_notifications(&mut self, dismiss_notifications: &mut Vec<String>) {
        for (_, id) in self.active_start_notifications.drain() {
            dismiss_notifications.push(id);
        }
    }

    pub fn evaluate(&mut self, input: OfferInput<'_>) -> OfferOutcome {
        if !input.settings.record_meetings || !input.settings.offer_to_record {
            let mut dismiss_notifications = Vec::new();
            self.drain_start_notifications(&mut dismiss_notifications);
            if let Some(id) = self.active_stop_notification_id.take() {
                dismiss_notifications.push(id);
            }
            self.reset();
            return OfferOutcome {
                dismiss_notifications,
                ..OfferOutcome::default()
            };
        }

        if input.phase == RecordingPhase::Idle {
            let mut dismiss_notifications = Vec::new();
            if let Some(id) = self.active_stop_notification_id.take() {
                dismiss_notifications.push(id);
            }
            self.call_app_seen_during_recording = false;
            self.call_app_released_at = None;
            self.last_recording_id = None;
            self.seen_conferencing_apps_during_recording.clear();
            self.stop_nudge_snoozed_at = None;

            let (conferencing_mic, browser_mic) = self.classify_active_mic(input.mic);
            if conferencing_mic.is_none() {
                self.dismissed_start_keys
                    .retain(|key| !key.starts_with("unscheduled:"));
            }
            let qualifying_mic =
                conferencing_mic.is_some() || (browser_mic && !input.scheduled_meetings.is_empty());
            if qualifying_mic {
                self.mic_active_since.get_or_insert(input.now);
            } else {
                self.mic_active_since = None;
            }
            let mic_badged = self.mic_active_since.is_some_and(|since| {
                policy::offer_delay_elapsed(input.now.duration_since(since).unwrap_or_default())
            });

            let mut notify = Vec::new();
            let mut desired_keys = HashSet::new();
            let offers = if !input.scheduled_meetings.is_empty() {
                input
                    .scheduled_meetings
                    .iter()
                    .take(policy::MAX_TRAY_OFFERS)
                    .map(|meeting| {
                        let key = start_offer_key(&meeting.event_ref, meeting.start);
                        let target_key = event_target_key(&meeting.event_ref);
                        let early_lead = if meeting.join_url.is_some() {
                            policy::START_OFFER_JOIN_LEAD
                        } else {
                            Duration::ZERO
                        };
                        let in_start_window = meeting.is_meeting
                            && policy::start_offer_notify_window_open(
                                input.now,
                                meeting.start,
                                meeting.end,
                                early_lead,
                            );
                        let is_dismissed = self.dismissed_start_keys.contains(&key)
                            || self.recorded_event_targets.contains(&target_key);
                        if in_start_window && !is_dismissed {
                            if self.prompted_start_keys.insert(key.clone()) {
                                let notification_id = format!("start:{key}");
                                self.active_start_notifications
                                    .insert(key.clone(), notification_id.clone());
                                notify.push(RecordingNotification::OfferStart {
                                    notification_id,
                                    event_ref: Some(meeting.event_ref.clone()),
                                    title: meeting.title.clone(),
                                    attendees: meeting.attendees.clone(),
                                    is_scheduled: true,
                                    join_url: meeting.join_url.clone(),
                                    before_start: input.now < meeting.start,
                                });
                            }
                        }
                        if self.active_start_notifications.contains_key(&key) && !is_dismissed {
                            desired_keys.insert(key);
                        }
                        TrayOffer {
                            event_ref: Some(meeting.event_ref.clone()),
                            title: meeting.title.clone(),
                            attendees: meeting.attendees.clone(),
                            badged: mic_badged || (in_start_window && !is_dismissed),
                            join_url: meeting.join_url.clone(),
                        }
                    })
                    .collect()
            } else if mic_badged {
                if let Some(app_name) = conferencing_mic {
                    let key = format!(
                        "unscheduled:{}",
                        app_name.to_ascii_lowercase().replace(' ', "-")
                    );
                    if self.dismissed_start_keys.contains(&key) {
                        desired_keys.clear();
                    } else {
                        let cooldown_ok =
                            self.last_unscheduled_notify
                                .get(app_name)
                                .is_none_or(|prev| {
                                    input.now.duration_since(*prev).unwrap_or_default()
                                        >= policy::UNSCHEDULED_OFFER_NOTIFY_COOLDOWN
                                });
                        if cooldown_ok && !self.active_start_notifications.contains_key(&key) {
                            self.last_unscheduled_notify.insert(app_name, input.now);
                            let notification_id = format!("start:{key}");
                            self.active_start_notifications
                                .insert(key.clone(), notification_id.clone());
                            notify.push(RecordingNotification::OfferStart {
                                notification_id,
                                event_ref: None,
                                title: format!("{app_name} Call"),
                                attendees: Vec::new(),
                                is_scheduled: false,
                                join_url: None,
                                before_start: false,
                            });
                        }
                        if self.active_start_notifications.contains_key(&key) {
                            desired_keys.insert(key);
                        }
                    }
                    vec![TrayOffer {
                        event_ref: None,
                        title: format!("{app_name} Call"),
                        attendees: Vec::new(),
                        badged: true,
                        join_url: None,
                    }]
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

            let stale_keys: Vec<String> = self
                .active_start_notifications
                .keys()
                .filter(|k| !desired_keys.contains(*k))
                .cloned()
                .collect();
            for key in stale_keys {
                if let Some(id) = self.active_start_notifications.remove(&key) {
                    dismiss_notifications.push(id);
                }
            }

            return OfferOutcome {
                offers,
                still_recording_nudge: false,
                stop_reason: None,
                notify,
                dismiss_notifications,
            };
        }

        // Active recording or paused.
        let mut dismiss_notifications = Vec::new();
        self.drain_start_notifications(&mut dismiss_notifications);
        self.mic_active_since = None;
        let current_id = input.recording_id.map(str::to_string);
        if self.last_recording_id != current_id {
            self.last_recording_id = current_id;
            self.call_app_seen_during_recording = false;
            self.call_app_released_at = None;
            self.seen_conferencing_apps_during_recording.clear();
            self.stop_nudge_snoozed_at = None;
            if let Some(id) = self.active_stop_notification_id.take() {
                dismiss_notifications.push(id);
            }
        }

        let (conferencing_audio, browser_input, browser_output) =
            self.classify_active_audio(input.mic);
        let browser_call_audio =
            browser_input || (input.recording_event_end.is_some() && browser_output);
        let call_audio_active = conferencing_audio.is_some() || browser_call_audio;

        let running_conferencing_lower: HashSet<String> = input
            .mic
            .running_conferencing_apps
            .iter()
            .map(|b| b.trim().to_ascii_lowercase())
            .filter(|b| !b.is_empty())
            .collect();
        for bundle_lower in &running_conferencing_lower {
            if let MicProcessKind::Conferencing { app_name } =
                policy::classify_bundle_id(bundle_lower)
            {
                let audio_matches = conferencing_audio == Some(app_name);
                let provider_matches = input
                    .recording_join_provider
                    .is_some_and(|p| provider_matches_app_name(p, app_name));
                if audio_matches || provider_matches {
                    self.seen_conferencing_apps_during_recording
                        .insert(bundle_lower.clone());
                }
            }
        }
        let client_exited = !self.seen_conferencing_apps_during_recording.is_empty()
            && self
                .seen_conferencing_apps_during_recording
                .iter()
                .all(|b| !running_conferencing_lower.contains(b));

        if call_audio_active {
            self.call_app_seen_during_recording = true;
            self.call_app_released_at = None;
        } else if client_exited || self.call_app_seen_during_recording {
            self.call_app_seen_during_recording = true;
            self.call_app_released_at.get_or_insert(input.now);
        }

        if input.phase == RecordingPhase::Paused {
            if let Some(id) = self.active_stop_notification_id.take() {
                dismiss_notifications.push(id);
            }
            return OfferOutcome {
                offers: Vec::new(),
                still_recording_nudge: false,
                stop_reason: None,
                notify: Vec::new(),
                dismiss_notifications,
            };
        }

        if self.stop_nudge_snoozed_at.is_some_and(|at| {
            policy::stop_nudge_snoozed(input.now.duration_since(at).unwrap_or_default())
        }) {
            if let Some(id) = self.active_stop_notification_id.take() {
                dismiss_notifications.push(id);
            }
            return OfferOutcome {
                offers: Vec::new(),
                still_recording_nudge: false,
                stop_reason: None,
                notify: Vec::new(),
                dismiss_notifications,
            };
        }
        self.stop_nudge_snoozed_at = None;

        let past_end = input
            .recording_event_end
            .is_some_and(|end| input.now >= end);
        let call_ended = self.call_app_released_at.is_some();
        let stop_reason = if call_ended
            && past_end
            && (policy::still_recording_silence_reached(input.both_tracks_silent_for, true)
                || policy::still_recording_system_silence_reached(
                    input.system_track_silent_for,
                    true,
                    true,
                )) {
            Some(StopPromptReason::CallEndedAndPastEnd)
        } else if call_ended
            && (policy::still_recording_silence_reached(input.both_tracks_silent_for, false)
                || policy::still_recording_system_silence_reached(
                    input.system_track_silent_for,
                    false,
                    true,
                ))
        {
            Some(StopPromptReason::CallEndedAndSilent)
        } else if past_end
            && (policy::still_recording_silence_reached(input.both_tracks_silent_for, false)
                || policy::still_recording_system_silence_reached(
                    input.system_track_silent_for,
                    true,
                    false,
                ))
        {
            Some(StopPromptReason::PastEndAndSilent)
        } else {
            None
        };

        let mut notify = Vec::new();
        if let Some(reason) = stop_reason {
            if self.active_stop_notification_id.is_none() {
                if let Some(rec_id) = input.recording_id {
                    let notification_id = format!("stop:{rec_id}");
                    self.active_stop_notification_id = Some(notification_id.clone());
                    notify.push(RecordingNotification::OfferStop {
                        notification_id,
                        recording_id: rec_id.to_string(),
                        title: input.recording_title.unwrap_or("Recording").to_string(),
                        reason,
                    });
                }
            }
        } else if let Some(id) = self.active_stop_notification_id.take() {
            dismiss_notifications.push(id);
        }

        OfferOutcome {
            offers: Vec::new(),
            still_recording_nudge: stop_reason.is_some(),
            stop_reason,
            notify,
            dismiss_notifications,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(offer_to_record: bool) -> RecordingSettings {
        RecordingSettings {
            record_meetings: true,
            offer_to_record,
            ..Default::default()
        }
    }

    fn proc_entry(pid: i32, bundle: &str) -> ActiveMicProcess {
        ActiveMicProcess {
            pid,
            bundle_id: Some(bundle.into()),
            name: None,
            running_input: true,
            running_output: false,
        }
    }

    fn proc_output(pid: i32, bundle: &str) -> ActiveMicProcess {
        ActiveMicProcess {
            pid,
            bundle_id: Some(bundle.into()),
            name: None,
            running_input: false,
            running_output: true,
        }
    }

    fn scheduled(t: SystemTime) -> OfferedMeeting {
        OfferedMeeting {
            event_ref: NoteReference {
                version: 1,
                kind: "event".into(),
                id: "evt-1".into(),
                account: Some("me@example.com".into()),
                calendar: Some("work".into()),
                note: None,
                contact: None,
                series: None,
            },
            title: "Weekly Sync".into(),
            attendees: vec!["ann@example.org".into()],
            start: t,
            end: t + Duration::from_secs(1800),
            is_meeting: true,
            join_url: None,
            join_provider: None,
        }
    }

    fn idle_input<'a>(
        now: SystemTime,
        settings: &'a RecordingSettings,
        scheduled_meetings: &'a [OfferedMeeting],
        mic: &'a MicActivitySnapshot,
    ) -> OfferInput<'a> {
        OfferInput {
            now,
            settings,
            phase: RecordingPhase::Idle,
            recording_id: None,
            recording_title: None,
            recording_join_provider: None,
            scheduled_meetings,
            recording_event_end: None,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: Duration::ZERO,
            mic,
        }
    }

    #[test]
    fn conferencing_app_offers_after_delay_and_ignores_brief_mic_checks() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut engine = OfferEngine::new(999);
        let s = settings(true);
        let zoom = MicActivitySnapshot {
            mic_running: true,
            processes: vec![proc_entry(101, "us.zoom.xos")],
            running_conferencing_apps: vec!["us.zoom.xos".into()],
        };

        // At 0s and 2s: before OFFER_MIC_DELAY, no unscheduled offer or badge.
        assert_eq!(
            engine.evaluate(idle_input(t0, &s, &[], &zoom)),
            OfferOutcome::default()
        );
        assert_eq!(
            engine
                .evaluate(idle_input(t0 + Duration::from_secs(2), &s, &[], &zoom))
                .offers,
            Vec::new()
        );

        // At 3s (OFFER_MIC_DELAY): unscheduled call offer + badge + notification appears once.
        let at_delay = engine.evaluate(idle_input(t0 + policy::OFFER_MIC_DELAY, &s, &[], &zoom));
        assert_eq!(
            at_delay.offers,
            vec![TrayOffer {
                event_ref: None,
                title: "Zoom Call".into(),
                attendees: Vec::new(),
                badged: true,
                join_url: None,
            }]
        );
        assert_eq!(
            at_delay.notify,
            vec![RecordingNotification::OfferStart {
                notification_id: "start:unscheduled:zoom".into(),
                event_ref: None,
                title: "Zoom Call".into(),
                attendees: Vec::new(),
                is_scheduled: false,
                join_url: None,
                before_start: false,
            }]
        );

        // Next tick keeps offer without re-notifying.
        let next = engine.evaluate(idle_input(
            t0 + policy::OFFER_MIC_DELAY + Duration::from_secs(1),
            &s,
            &[],
            &zoom,
        ));
        assert!(next.notify.is_empty());
    }

    #[test]
    fn browsers_badge_only_during_scheduled_meetings_and_denylist_or_own_pid_are_ignored() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut engine = OfferEngine::new(999);
        let s = settings(true);
        let chrome = MicActivitySnapshot {
            mic_running: true,
            processes: vec![proc_entry(200, "com.google.Chrome.helper")],
            running_conferencing_apps: Vec::new(),
        };
        let denied_and_own = MicActivitySnapshot {
            mic_running: true,
            processes: vec![
                proc_entry(999, "us.zoom.xos"),
                proc_entry(201, "com.apple.Siri"),
                proc_entry(202, "com.electron.wispr-flow"),
                proc_entry(203, "com.apple.VoiceMemos"),
            ],
            running_conferencing_apps: Vec::new(),
        };

        // Chrome with NO scheduled meeting never triggers an offer even after delay.
        assert_eq!(
            engine.evaluate(idle_input(t0, &s, &[], &chrome)).offers,
            Vec::new()
        );
        assert_eq!(
            engine
                .evaluate(idle_input(t0 + Duration::from_secs(10), &s, &[], &chrome))
                .offers,
            Vec::new()
        );

        // Chrome WITH a lead-window scheduled meeting shows the meeting offer immediately and badges after delay.
        let meeting = scheduled(t0 + Duration::from_secs(60));
        let initial = engine.evaluate(idle_input(t0, &s, std::slice::from_ref(&meeting), &chrome));
        assert!(!initial.offers[0].badged);
        let badged = engine.evaluate(idle_input(
            t0 + policy::OFFER_MIC_DELAY,
            &s,
            std::slice::from_ref(&meeting),
            &chrome,
        ));
        assert_eq!(badged.offers[0].title, "Weekly Sync");
        assert!(badged.offers[0].badged);

        // Own PID + denylisted dictation tools do not badge a lead-window meeting or raise call offers.
        let ignored = engine.evaluate(idle_input(
            t0 + Duration::from_secs(20),
            &s,
            std::slice::from_ref(&meeting),
            &denied_and_own,
        ));
        assert!(!ignored.offers[0].badged);
    }

    #[test]
    fn overlapping_scheduled_meetings_each_produce_an_offer_capped_by_policy() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut engine = OfferEngine::new(999);
        let s = settings(true);
        let silent_mic = MicActivitySnapshot::default();
        let meetings: Vec<OfferedMeeting> = (0..policy::MAX_TRAY_OFFERS + 2)
            .map(|i| {
                let mut m = scheduled(t0);
                m.event_ref.id = format!("evt-{i}");
                m.title = format!("Meeting {i}");
                m
            })
            .collect();

        let outcome = engine.evaluate(idle_input(t0, &s, &meetings, &silent_mic));
        assert_eq!(outcome.offers.len(), policy::MAX_TRAY_OFFERS);
        assert_eq!(outcome.offers[0].title, "Meeting 0");
        assert_eq!(outcome.offers[1].title, "Meeting 1");
        assert_eq!(
            outcome.offers[1].event_ref.as_ref().map(|r| r.id.as_str()),
            Some("evt-1")
        );
    }

    #[test]
    fn post_call_silence_nudge_fires_only_when_idle_call_app_released_mic_and_clears_on_pause_or_speech(
    ) {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut engine = OfferEngine::new(999);
        let s_on = settings(true);
        let s_off = settings(false);
        let zoom = MicActivitySnapshot {
            mic_running: true,
            processes: vec![proc_entry(101, "us.zoom.xos")],
            running_conferencing_apps: Vec::new(),
        };
        let silent_mic = MicActivitySnapshot::default();
        let event_end = Some(t0 + Duration::from_secs(1800));

        // Call active while recording -> no nudge.
        assert!(
            !engine
                .evaluate(OfferInput {
                    now: t0,
                    settings: &s_on,
                    phase: RecordingPhase::Recording,
                    recording_id: Some("rec-1"),
                    recording_title: Some("Weekly Sync"),
                    recording_join_provider: None,
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: Duration::from_secs(600),
                    system_track_silent_for: Duration::ZERO,
                    mic: &zoom,
                })
                .still_recording_nudge
        );

        // Call app releases mic: silent 179s -> no nudge; 180s -> nudge.
        assert!(
            !engine
                .evaluate(OfferInput {
                    now: t0 + Duration::from_secs(180),
                    settings: &s_on,
                    phase: RecordingPhase::Recording,
                    recording_id: Some("rec-1"),
                    recording_title: Some("Weekly Sync"),
                    recording_join_provider: None,
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: policy::STILL_RECORDING_SILENCE
                        - Duration::from_secs(1),
                    system_track_silent_for: Duration::ZERO,
                    mic: &silent_mic,
                })
                .still_recording_nudge
        );
        assert!(
            engine
                .evaluate(OfferInput {
                    now: t0 + Duration::from_secs(200),
                    settings: &s_on,
                    phase: RecordingPhase::Recording,
                    recording_id: Some("rec-1"),
                    recording_title: Some("Weekly Sync"),
                    recording_join_provider: None,
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: policy::STILL_RECORDING_SILENCE,
                    system_track_silent_for: Duration::ZERO,
                    mic: &silent_mic,
                })
                .still_recording_nudge
        );

        // Paused clears nudge; resumed speech clears nudge; past event end shortens threshold to 30s.
        assert!(
            !engine
                .evaluate(OfferInput {
                    now: t0 + Duration::from_secs(210),
                    settings: &s_on,
                    phase: RecordingPhase::Paused,
                    recording_id: Some("rec-1"),
                    recording_title: Some("Weekly Sync"),
                    recording_join_provider: None,
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: policy::STILL_RECORDING_SILENCE,
                    system_track_silent_for: Duration::ZERO,
                    mic: &silent_mic,
                })
                .still_recording_nudge
        );
        assert!(
            !engine
                .evaluate(OfferInput {
                    now: t0 + Duration::from_secs(220),
                    settings: &s_on,
                    phase: RecordingPhase::Recording,
                    recording_id: Some("rec-1"),
                    recording_title: Some("Weekly Sync"),
                    recording_join_provider: None,
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: Duration::ZERO,
                    system_track_silent_for: Duration::ZERO,
                    mic: &silent_mic,
                })
                .still_recording_nudge
        );
        assert!(
            engine
                .evaluate(OfferInput {
                    now: t0 + Duration::from_secs(1800),
                    settings: &s_on,
                    phase: RecordingPhase::Recording,
                    recording_id: Some("rec-1"),
                    recording_title: Some("Weekly Sync"),
                    recording_join_provider: None,
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: policy::STILL_RECORDING_PAST_END_SILENCE,
                    system_track_silent_for: Duration::ZERO,
                    mic: &silent_mic,
                })
                .still_recording_nudge
        );

        // offer_to_record = false disables both offers and nudges and dismisses active stop notification.
        let disabled = engine.evaluate(OfferInput {
            now: t0 + Duration::from_secs(1900),
            settings: &s_off,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-1"),
            recording_title: Some("Weekly Sync"),
            recording_join_provider: None,
            scheduled_meetings: &[],
            recording_event_end: event_end,
            both_tracks_silent_for: policy::STILL_RECORDING_SILENCE,
            system_track_silent_for: Duration::ZERO,
            mic: &silent_mic,
        });
        assert!(!disabled.still_recording_nudge);
        assert!(disabled.offers.is_empty());
        assert!(disabled.notify.is_empty());
        assert_eq!(disabled.dismiss_notifications, vec!["stop:rec-1"]);
    }

    #[test]
    fn calendar_meeting_start_notifies_once_within_grace_and_respects_dismiss_and_recorded() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut engine = OfferEngine::new(999);
        let s = settings(true);
        let silent_mic = MicActivitySnapshot::default();
        let meeting = scheduled(t0);

        // Before start (lead window): offered without badge or notification.
        let before = engine.evaluate(idle_input(
            t0 - Duration::from_secs(60),
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert!(!before.offers[0].badged);
        assert!(before.notify.is_empty());

        // At start: badged + single OfferStart notification.
        let at_start = engine.evaluate(idle_input(
            t0,
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert!(at_start.offers[0].badged);
        assert_eq!(at_start.notify.len(), 1);
        let notif_id = match &at_start.notify[0] {
            RecordingNotification::OfferStart {
                notification_id,
                title,
                is_scheduled,
                ..
            } => {
                assert_eq!(title, "Weekly Sync");
                assert!(*is_scheduled);
                notification_id.clone()
            }
            other => panic!("unexpected notification: {other:?}"),
        };

        // Subsequent tick within grace does not re-notify.
        let repeat = engine.evaluate(idle_input(
            t0 + Duration::from_secs(30),
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert!(repeat.offers[0].badged);
        assert!(repeat.notify.is_empty());

        // Dismiss clears badge and suppresses notification.
        engine.dismiss_start_offer(&notif_id);
        let after_dismiss = engine.evaluate(idle_input(
            t0 + Duration::from_secs(40),
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert!(!after_dismiss.offers[0].badged);
        assert!(after_dismiss.notify.is_empty());

        // Solo non-meeting (is_meeting = false) does not badge or notify.
        let mut solo = scheduled(t0);
        solo.event_ref.id = "solo-focus".into();
        solo.attendees.clear();
        solo.is_meeting = false;
        let solo_out = engine.evaluate(idle_input(t0, &s, &[solo], &silent_mic));
        assert!(!solo_out.offers[0].badged);
        assert!(solo_out.notify.is_empty());

        // Meeting already > START_OFFER_NOTIFY_GRACE past start does not notify.
        let mut late_meeting = scheduled(t0);
        late_meeting.event_ref.id = "evt-late".into();
        let late_out = engine.evaluate(idle_input(
            t0 + policy::START_OFFER_NOTIFY_GRACE + Duration::from_secs(1),
            &s,
            &[late_meeting],
            &silent_mic,
        ));
        assert!(!late_out.offers[0].badged);
        assert!(late_out.notify.is_empty());

        // Already recorded event does not re-notify even within grace.
        let mut recorded_meeting = scheduled(t0);
        recorded_meeting.event_ref.id = "evt-recorded".into();
        engine.mark_event_recorded(&recorded_meeting.event_ref, Some(recorded_meeting.start));
        let recorded_out = engine.evaluate(idle_input(
            t0 + Duration::from_secs(10),
            &s,
            &[recorded_meeting],
            &silent_mic,
        ));
        assert!(!recorded_out.offers[0].badged);
        assert!(recorded_out.notify.is_empty());
    }

    #[test]
    fn meeting_with_join_link_notifies_once_from_early_window_through_start() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let mut engine = OfferEngine::new(999);
        let s = settings(true);
        let silent_mic = MicActivitySnapshot::default();
        let mut meeting = scheduled(t0);
        meeting.join_url = Some("https://zoom.us/j/123456".into());

        // Earlier than the join lead: no notification yet, offer carries the link.
        let too_early = engine.evaluate(idle_input(
            t0 - policy::START_OFFER_JOIN_LEAD - Duration::from_secs(1),
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert!(too_early.notify.is_empty());
        assert_eq!(
            too_early.offers[0].join_url.as_deref(),
            Some("https://zoom.us/j/123456")
        );

        // At the join lead boundary: single before-start notification with the link.
        let early = engine.evaluate(idle_input(
            t0 - policy::START_OFFER_JOIN_LEAD,
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert_eq!(early.notify.len(), 1);
        match &early.notify[0] {
            RecordingNotification::OfferStart {
                title,
                is_scheduled,
                join_url,
                before_start,
                ..
            } => {
                assert_eq!(title, "Weekly Sync");
                assert!(*is_scheduled);
                assert_eq!(join_url.as_deref(), Some("https://zoom.us/j/123456"));
                assert!(*before_start);
            }
            other => panic!("unexpected notification: {other:?}"),
        }

        // Crossing the start does not notify a second time for the same meeting.
        let at_start = engine.evaluate(idle_input(
            t0,
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert!(at_start.notify.is_empty());

        // A fresh engine first evaluating at/after the start flags before_start = false.
        let mut late_engine = OfferEngine::new(999);
        let started = late_engine.evaluate(idle_input(
            t0 + Duration::from_secs(10),
            &s,
            std::slice::from_ref(&meeting),
            &silent_mic,
        ));
        assert_eq!(started.notify.len(), 1);
        match &started.notify[0] {
            RecordingNotification::OfferStart {
                join_url,
                before_start,
                ..
            } => {
                assert_eq!(join_url.as_deref(), Some("https://zoom.us/j/123456"));
                assert!(!*before_start);
            }
            other => panic!("unexpected notification: {other:?}"),
        }
    }

    #[test]
    fn muted_browser_tab_and_zoom_exit_and_system_silence_trigger_stop_and_snooze_works() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let s = settings(true);
        let event_end = Some(t0 + Duration::from_secs(1800));
        let silent = MicActivitySnapshot::default();

        // 1. Muted Google Meet browser tab (running_output only) closes during calendar meeting.
        let mut browser_engine = OfferEngine::new(999);
        let muted_meet = MicActivitySnapshot {
            mic_running: false,
            processes: vec![proc_output(301, "com.google.Chrome.helper")],
            running_conferencing_apps: Vec::new(),
        };
        assert!(
            !browser_engine
                .evaluate(OfferInput {
                    now: t0,
                    settings: &s,
                    phase: RecordingPhase::Recording,
                    recording_id: Some("rec-browser"),
                    recording_title: Some("Design Sync"),
                    recording_join_provider: Some("Google Meet"),
                    scheduled_meetings: &[],
                    recording_event_end: event_end,
                    both_tracks_silent_for: Duration::ZERO,
                    system_track_silent_for: Duration::ZERO,
                    mic: &muted_meet,
                })
                .still_recording_nudge
        );
        // Tab closes + system audio silent for 90s while mic still hears room noise.
        let nudge_browser = browser_engine.evaluate(OfferInput {
            now: t0 + Duration::from_secs(120),
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-browser"),
            recording_title: Some("Design Sync"),
            recording_join_provider: Some("Google Meet"),
            scheduled_meetings: &[],
            recording_event_end: event_end,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: policy::STILL_RECORDING_SYSTEM_SILENCE,
            mic: &silent,
        });
        assert!(nudge_browser.still_recording_nudge);
        assert_eq!(
            nudge_browser.stop_reason,
            Some(StopPromptReason::CallEndedAndSilent)
        );
        assert_eq!(
            nudge_browser.notify,
            vec![RecordingNotification::OfferStop {
                notification_id: "stop:rec-browser".into(),
                recording_id: "rec-browser".into(),
                title: "Design Sync".into(),
                reason: StopPromptReason::CallEndedAndSilent,
            }]
        );

        // 2. Ad-hoc browser call (running_input) closes tab -> triggers stop on system silence.
        let mut adhoc_engine = OfferEngine::new(999);
        let adhoc_meet = MicActivitySnapshot {
            mic_running: true,
            processes: vec![proc_entry(302, "com.google.Chrome.helper")],
            running_conferencing_apps: Vec::new(),
        };
        adhoc_engine.evaluate(OfferInput {
            now: t0,
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-adhoc"),
            recording_title: Some("Ad-hoc"),
            recording_join_provider: None,
            scheduled_meetings: &[],
            recording_event_end: None,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: Duration::ZERO,
            mic: &adhoc_meet,
        });
        let adhoc_stop = adhoc_engine.evaluate(OfferInput {
            now: t0 + Duration::from_secs(100),
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-adhoc"),
            recording_title: Some("Ad-hoc"),
            recording_join_provider: None,
            scheduled_meetings: &[],
            recording_event_end: None,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: policy::STILL_RECORDING_SYSTEM_SILENCE,
            mic: &silent,
        });
        assert!(adhoc_stop.still_recording_nudge);

        // 3. Muted Zoom client exits while matching recording_join_provider ("Zoom"), then snooze works.
        let mut zoom_engine = OfferEngine::new(999);
        let zoom_running_muted = MicActivitySnapshot {
            mic_running: false,
            processes: Vec::new(),
            running_conferencing_apps: vec!["us.zoom.xos".into()],
        };
        zoom_engine.evaluate(OfferInput {
            now: t0,
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-zoom"),
            recording_title: Some("1:1"),
            recording_join_provider: Some("Zoom"),
            scheduled_meetings: &[],
            recording_event_end: event_end,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: Duration::ZERO,
            mic: &zoom_running_muted,
        });
        let zoom_exited = zoom_engine.evaluate(OfferInput {
            now: t0 + Duration::from_secs(1800),
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-zoom"),
            recording_title: Some("1:1"),
            recording_join_provider: Some("Zoom"),
            scheduled_meetings: &[],
            recording_event_end: event_end,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: policy::STILL_RECORDING_PAST_END_SILENCE,
            mic: &silent,
        });
        assert!(zoom_exited.still_recording_nudge);
        assert_eq!(
            zoom_exited.stop_reason,
            Some(StopPromptReason::CallEndedAndPastEnd)
        );
        assert_eq!(zoom_exited.notify.len(), 1);

        // Snooze ("Keep Recording") suppresses nudge for 10 min, then re-arms after snooze expires.
        zoom_engine.snooze_stop_nudge("rec-zoom", t0 + Duration::from_secs(1800));
        let snoozed = zoom_engine.evaluate(OfferInput {
            now: t0 + Duration::from_secs(1800) + policy::STILL_RECORDING_DISMISS_SNOOZE
                - Duration::from_secs(1),
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-zoom"),
            recording_title: Some("1:1"),
            recording_join_provider: Some("Zoom"),
            scheduled_meetings: &[],
            recording_event_end: event_end,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: policy::STILL_RECORDING_PAST_END_SILENCE,
            mic: &silent,
        });
        assert!(!snoozed.still_recording_nudge);
        assert!(snoozed.notify.is_empty());

        let rearmed = zoom_engine.evaluate(OfferInput {
            now: t0 + Duration::from_secs(1800) + policy::STILL_RECORDING_DISMISS_SNOOZE,
            settings: &s,
            phase: RecordingPhase::Recording,
            recording_id: Some("rec-zoom"),
            recording_title: Some("1:1"),
            recording_join_provider: Some("Zoom"),
            scheduled_meetings: &[],
            recording_event_end: event_end,
            both_tracks_silent_for: Duration::ZERO,
            system_track_silent_for: policy::STILL_RECORDING_PAST_END_SILENCE,
            mic: &silent,
        });
        assert!(rearmed.still_recording_nudge);
        assert_eq!(rearmed.notify.len(), 1);
    }
}
