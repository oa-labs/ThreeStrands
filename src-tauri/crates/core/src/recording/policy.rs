//! Every limit, threshold, and model pin of meeting recording, in one place.
//! The recording service, the transcription worker, and the recap request all
//! read these constants and check functions; nothing else hard-codes a number.
//!
//! Nothing here is sent anywhere. The model URLs are fetched only when the
//! user chooses to download a model, and each download is checked against its
//! pinned size and SHA-256 before it is used.

use std::time::{Duration, SystemTime};

const MIB: u64 = 1024 * 1024;

/// The first macOS release (major, minor) with the Core Audio process tap
/// that captures other apps' audio. Below it, recordings are microphone-only.
pub const SYSTEM_AUDIO_MIN_MACOS: (u32, u32) = (14, 4);

/// Whether this macOS version can capture system audio.
pub fn macos_has_system_audio(major: u32, minor: u32) -> bool {
    (major, minor) >= SYSTEM_AUDIO_MIN_MACOS
}

/// Engine and model identifiers recorded for Apple `SpeechAnalyzer`.
pub const SPEECH_ANALYZER_ENGINE: &str = "speech_analyzer";
pub const SPEECH_ANALYZER_MODEL: &str = "apple-on-device";
/// Memory budget enforced on the transcription worker when running
/// `SpeechAnalyzer` (model weights live in the system speech daemon).
pub const SPEECH_ANALYZER_MEMORY_BYTES: u64 = 512 * MIB;

/// Minimum peak amplitude (0..1) considered live signal in the indicator.
pub const SIGNAL_ACTIVE_PEAK: f32 = 0.005;
/// Minimum microphone peak amplitude treated as user speech when checking
/// whether the system-audio tap is stuck at digital zero.
pub const MIC_SPEECH_PEAK: f32 = 0.02;
/// Seconds of microphone speech with exact digital zeros on an active system
/// audio tap before warning the user to check System Settings.
pub const SILENT_TAP_SPEECH_SECS: u64 = 15;
/// Deep link to macOS System Settings → Privacy & Security → System Audio Recording.
pub const SYSTEM_AUDIO_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture";

/// Longest single recording. The service stops at this length.
pub const MAX_RECORDING: Duration = Duration::from_secs(4 * 60 * 60);
/// Free disk space the recording volume must keep, in bytes. Recording stops
/// (and will not start) below it, so a long meeting cannot fill the disk.
pub const MIN_FREE_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Length of one audio segment on disk, so a crash loses at most this much.
pub const SEGMENT_LENGTH: Duration = Duration::from_secs(60);
/// Sample rate of the written audio and of what whisper reads, in hertz.
pub const OUTPUT_SAMPLE_RATE: u32 = 16_000;
/// How often buffered audio is flushed to disk.
pub const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// A track that delivers no frames for this long (while recording and not
/// paused) is treated as stalled and restarted.
pub const STALL_AFTER: Duration = Duration::from_secs(5);
/// Waits before each restart of a stalled or failed track. When the last
/// restart also fails, the track is failed for the rest of the recording.
pub const RESTART_BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// A track's audio is treated as contiguous while each callback's host time
/// lands within this much of where the previous callback's audio ended.
/// Beyond it (sleep, a dropout, audio lost to an overrun) the segment ends
/// and a gap is recorded, so timestamps stay true to the wall clock.
pub const CAPTURE_GAP_TOLERANCE: Duration = Duration::from_millis(100);
/// Audio a capture ring buffer holds between the device callback and the
/// capture thread. Beyond it, new audio is dropped and counted.
pub const CAPTURE_RING: Duration = Duration::from_secs(2);
/// How often the capture thread drains its ring buffer.
pub const CAPTURE_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Quiet time after the last device notification (default input or output
/// changed, a device added or removed) before capture follows the change,
/// so a burst of notifications moves the track once.
pub const DEVICE_CHANGE_DEBOUNCE: Duration = Duration::from_millis(500);

/// How often the retention sweep runs while the app is open (it also runs
/// at launch).
pub const RETENTION_SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Audio age, counted from when the recording ended, at which **Keep Audio**
/// set to 7 days deletes it.
pub const KEEP_AUDIO_SHORT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The same for **Keep Audio** set to 30 days.
pub const KEEP_AUDIO_LONG: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How long before a meeting starts the app may offer to record it.
pub const OFFER_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Sustained microphone activity required before raising a tray badge/call
/// offer, so a brief hardware check does not trigger it.
pub const OFFER_MIC_DELAY: Duration = Duration::from_secs(3);
/// How long an in-memory snapshot of the calendar cache is reused across ticks.
pub const OFFER_CALENDAR_CACHE_TTL: Duration = Duration::from_secs(15);
/// Maximum number of remaining meetings for today shown in the menu bar dropdown.
pub const MAX_TRAY_MEETINGS: usize = 6;
/// Maximum number of concurrent/imminent recording offers shown in the menu bar dropdown.
pub const MAX_TRAY_OFFERS: usize = 6;
/// How far before a meeting starts its countdown may appear in the macOS menu bar.
pub const TRAY_TITLE_WINDOW: Duration = Duration::from_secs(2 * 60 * 60);
/// How far before the next meeting starts its countdown may appear beside an
/// active recording timer, so it shows only when it's time to wrap up.
pub const TRAY_RECORDING_NEXT_WINDOW: Duration = Duration::from_secs(15 * 60);
/// Maximum characters for a meeting title in the macOS menu bar text.
pub const TRAY_TITLE_MAX_CHARS: usize = 22;
/// Maximum characters for an upcoming meeting title shown beside an active recording timer.
pub const TRAY_RECORDING_TITLE_MAX_CHARS: usize = 16;
/// How often background calendar sync refreshes cached events for the menu bar.
pub const TRAY_CALENDAR_REFRESH_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// Silence across both tracks after a conferencing app releases the mic before
/// showing a "Still recording — Stop?" nudge.
pub const STILL_RECORDING_SILENCE: Duration = Duration::from_secs(3 * 60);
/// Shorter silence threshold once the recorded meeting's scheduled end passes.
pub const STILL_RECORDING_PAST_END_SILENCE: Duration = Duration::from_secs(30);
/// System-audio silence after call audio ends (or call client exits) before
/// offering to stop, even if ambient microphone noise continues.
pub const STILL_RECORDING_SYSTEM_SILENCE: Duration = Duration::from_secs(90);
/// System-audio silence past a meeting's scheduled end even if the call app/tab stayed open.
pub const STILL_RECORDING_PAST_END_OVERDUE_SYSTEM_SILENCE: Duration = Duration::from_secs(2 * 60);
/// Consecutive active system-audio reports (each spanning `FLUSH_INTERVAL`)
/// required to treat system audio as sustained speech/call activity rather than
/// a brief UI chime or notification ping, resetting the system-silence timer
/// and clearing a "Still recording?" nudge.
pub const SYSTEM_AUDIO_SUSTAINED_REPORTS: u32 = 3;
/// Snooze duration after the user chooses Keep Recording on a stop offer.
pub const STILL_RECORDING_DISMISS_SNOOZE: Duration = Duration::from_secs(10 * 60);
/// Window after a scheduled meeting's start during which a proactive start notification fires.
pub const START_OFFER_NOTIFY_GRACE: Duration = Duration::from_secs(5 * 60);
/// How long before a scheduled meeting's start the start notification window
/// opens when the meeting has a join link (so "Join & Record" can fire early).
pub const START_OFFER_JOIN_LEAD: Duration = Duration::from_secs(60);
/// Cooldown before notifying again for an unscheduled conferencing call of the same app.
pub const UNSCHEDULED_OFFER_NOTIFY_COOLDOWN: Duration = Duration::from_secs(10 * 60);

/// Known conferencing apps that trigger tray recording offers (bundle id, display name).
pub const CONFERENCING_APPS: &[(&str, &str)] = &[
    ("us.zoom.xos", "Zoom"),
    ("us.zoom.videomeetings", "Zoom"),
    ("com.tinyspeck.slackmacgap", "Slack"),
    ("com.microsoft.teams", "Microsoft Teams"),
    ("com.microsoft.teams2", "Microsoft Teams"),
    ("com.apple.FaceTime", "FaceTime"),
    ("com.cisco.webexmeetingsapp", "Webex"),
    ("Cisco-Systems.Spark", "Webex"),
    ("com.webex.meetingmanager", "Webex"),
    ("com.hnc.Discord", "Discord"),
    ("com.hnc.DiscordPTB", "Discord"),
    ("com.hnc.DiscordCanary", "Discord"),
    ("com.amazon.Amazon-Chime", "Amazon Chime"),
    ("com.skype.skype", "Skype"),
    ("com.ringcentral.glip", "RingCentral"),
    ("com.logmein.GoTo", "GoTo"),
    ("net.whatsapp.WhatsApp", "WhatsApp"),
    ("org.whispersystems.signal-desktop", "Signal"),
    ("ru.keepcoder.Telegram", "Telegram"),
    ("app.tuple.app", "Tuple"),
    ("com.loom.desktop", "Loom"),
    ("co.around.Around", "Around"),
    ("com.pop.pop.app", "Pop"),
];

/// Web browsers whose mic usage triggers an offer badge only when a scheduled
/// calendar meeting is active or starting soon.
pub const BROWSER_BUNDLE_IDS: &[&str] = &[
    "com.apple.Safari",
    "com.apple.SafariTechnologyPreview",
    "com.apple.WebKit.GPU",
    "com.apple.WebKit.WebContent",
    "com.google.Chrome",
    "com.google.Chrome.beta",
    "com.google.Chrome.canary",
    "company.thebrowser.Browser",
    "org.mozilla.firefox",
    "org.mozilla.nightly",
    "com.brave.Browser",
    "com.microsoft.edgemac",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "company.thebrowser.dia",
    "app.zen-browser.zen",
    "com.kagi.kagimacOS",
];

/// Dictation, voice assistants, and non-meeting recorders excluded from offers.
pub const MIC_DENYLIST_BUNDLE_IDS: &[&str] = &[
    "com.apple.Siri",
    "com.apple.assistantd",
    "com.apple.assistant_service",
    "com.apple.SpeechRecognitionCore",
    "com.apple.speech.speechsynthesisd",
    "com.apple.DictationIM",
    "com.apple.VoiceMemos",
    "com.electron.wispr-flow",
    "ai.wispr.flow",
    "com.wispr.flow",
    "com.superduper.superwhisper",
    "com.goodsnooze.MacWhisper",
    "com.raycast.macos",
    "com.runningwithcrayons.Alfred",
    "com.aquavoice.app",
    "com.spokenly.app",
    "com.apple.QuickTimePlayerX",
    "com.apple.garageband10",
    "com.apple.logic10",
    "org.audacityteam.audacity",
    "com.obsproject.obs-studio",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicProcessKind {
    Conferencing { app_name: &'static str },
    Browser,
    Denied,
    Other,
}

fn matches_bundle_id(bundle_id: &str, entry: &str) -> bool {
    if bundle_id.eq_ignore_ascii_case(entry) {
        return true;
    }
    let Some((prefix, _)) = bundle_id.split_once('.') else {
        return false;
    };
    let _ = prefix;
    bundle_id.len() > entry.len()
        && bundle_id[..entry.len()].eq_ignore_ascii_case(entry)
        && bundle_id.as_bytes()[entry.len()] == b'.'
}

pub fn classify_bundle_id(bundle_id: &str) -> MicProcessKind {
    let trimmed = bundle_id.trim();
    if trimmed.is_empty() {
        return MicProcessKind::Other;
    }
    if MIC_DENYLIST_BUNDLE_IDS
        .iter()
        .any(|entry| matches_bundle_id(trimmed, entry))
    {
        return MicProcessKind::Denied;
    }
    if let Some((_, app_name)) = CONFERENCING_APPS
        .iter()
        .find(|(entry, _)| matches_bundle_id(trimmed, entry))
    {
        return MicProcessKind::Conferencing { app_name };
    }
    if BROWSER_BUNDLE_IDS
        .iter()
        .any(|entry| matches_bundle_id(trimmed, entry))
    {
        return MicProcessKind::Browser;
    }
    MicProcessKind::Other
}

pub fn offer_delay_elapsed(elapsed: Duration) -> bool {
    elapsed >= OFFER_MIC_DELAY
}

pub fn still_recording_silence_reached(silent_for: Duration, past_event_end: bool) -> bool {
    let threshold = if past_event_end {
        STILL_RECORDING_PAST_END_SILENCE
    } else {
        STILL_RECORDING_SILENCE
    };
    silent_for >= threshold
}

pub fn start_offer_notify_window_open(
    now: SystemTime,
    start: SystemTime,
    end: SystemTime,
    early_lead: Duration,
) -> bool {
    now < end
        && ((now >= start
            && now.duration_since(start).unwrap_or_default() <= START_OFFER_NOTIFY_GRACE)
            || (now < start && start.duration_since(now).unwrap_or_default() <= early_lead))
}

pub fn still_recording_system_silence_reached(
    system_silent_for: Duration,
    past_event_end: bool,
    call_ended: bool,
) -> bool {
    match (call_ended, past_event_end) {
        (true, true) => system_silent_for >= STILL_RECORDING_PAST_END_SILENCE,
        (true, false) => system_silent_for >= STILL_RECORDING_SYSTEM_SILENCE,
        (false, true) => system_silent_for >= STILL_RECORDING_PAST_END_OVERDUE_SYSTEM_SILENCE,
        (false, false) => false,
    }
}

pub fn system_audio_sustained(consecutive_active_reports: u32) -> bool {
    consecutive_active_reports >= SYSTEM_AUDIO_SUSTAINED_REPORTS
}

pub fn stop_nudge_snoozed(since_dismiss: Duration) -> bool {
    since_dismiss < STILL_RECORDING_DISMISS_SNOOZE
}

/// Voice activity detection (transcription stage): probability at which
/// speech starts.
pub const VAD_START_THRESHOLD: f32 = 0.50;
/// Audio kept before a detected speech start, in milliseconds.
pub const VAD_PAD_BEFORE_MS: u32 = 300;
/// Audio kept after a detected speech end, in milliseconds.
pub const VAD_PAD_AFTER_MS: u32 = 400;
/// Shortest span treated as speech, in milliseconds.
pub const VAD_MIN_SPEECH_MS: u32 = 250;
/// Longest single speech span handed to whisper, in milliseconds; longer
/// spans are split. Padding included, so whisper never sees more than this.
pub const VAD_MAX_SPAN_MS: u32 = 30_000;
/// Silence that ends a speech span, in milliseconds. Speech that reaches
/// within this much of the end of the audio may still be going on, so at a
/// segment file's end it is carried into the next segment of the run.
pub const VAD_MIN_SILENCE_MS: u32 = 500;

/// Merging the two tracks' transcripts: a microphone segment whose text
/// overlaps a system segment by at least this fraction (0 to 1) is dropped
/// as speaker echo.
pub const ECHO_DROP_THRESHOLD: f32 = 0.5;
/// Milliseconds before a system line's start that a microphone line may still
/// overlap (small clock / VAD boundary jitter). Narrow so a remote speaker
/// repeating what the user just said does not drop the user's line.
pub const ECHO_LEAD_SLACK_MS: u64 = 250;
/// Milliseconds after a system line's end that acoustic echo may still arrive.
pub const ECHO_TRAIL_SLACK_MS: u64 = 1000;
/// Minimum non-stop-words required before word-overlap drops a microphone
/// line, protecting short confirmations such as "Yeah, on Friday".
pub const ECHO_MIN_CONTENT_WORDS: usize = 3;
/// Minimum microphone RMS considered loud direct speech when comparing RMS
/// against overlapping system lines.
pub const ECHO_LOUD_MIC_RMS: f32 = 0.04;
/// Above this mic/system RMS ratio (with loud mic speech and non-exact text),
/// the microphone line is kept as simultaneous user speech over speakers.
pub const ECHO_MAX_RMS_RATIO: f32 = 0.6;
/// Below this mic/system RMS ratio with verbatim overlap, even a short
/// confirmation is treated as speaker bleed.
pub const ECHO_BLEED_RMS_RATIO: f32 = 0.25;
/// Stop words and short backchannels ignored when scoring echo overlap.
pub const ECHO_STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "can", "did", "do", "for", "from",
    "get", "got", "had", "has", "have", "he", "her", "here", "hi", "him", "his", "how", "i", "if",
    "in", "into", "is", "it", "its", "just", "know", "like", "me", "my", "no", "not", "now", "of",
    "oh", "ok", "okay", "on", "or", "our", "out", "right", "say", "see", "she", "should", "so",
    "some", "sure", "that", "the", "their", "them", "then", "there", "they", "think", "this", "to",
    "uh", "um", "up", "us", "was", "we", "well", "were", "what", "when", "where", "which", "who",
    "will", "with", "would", "yeah", "yes", "you", "your",
];

/// Whisper vocabulary seeding: maximum whitespace tokens and UTF-8 bytes in
/// `initial_prompt`, built from meeting title, attendee names, and custom vocabulary.
pub const WHISPER_INITIAL_PROMPT_MAX_TOKENS: usize = 80;
pub const WHISPER_INITIAL_PROMPT_MAX_CHARS: usize = 320;
/// Shortest speech span (ms) that receives `initial_prompt`, so brief noises
/// don't parrot the prompt back.
pub const WHISPER_PROMPT_MIN_SPAN_MS: u32 = 1000;

/// Stage 8 custom vocabulary limits and Sent-mail suggestion parameters.
pub const CUSTOM_VOCAB_MAX_TERMS: usize = 100;
pub const CUSTOM_VOCAB_MAX_TERM_CHARS: usize = 64;
pub const SENT_VOCAB_SCAN_LIMIT: usize = 500;
pub const SENT_VOCAB_MIN_THREADS: usize = 3;
pub const SENT_VOCAB_MAX_SUGGESTIONS: usize = 40;
pub const SENT_VOCAB_MAX_TOKEN_CHARS: usize = 40;

/// Stage 8 cloud transcription upload limits, timeout, engine name, and pricing.
pub const CLOUD_TRANSCRIPTION_MAX_UPLOAD_BYTES: usize = 24 * 1024 * 1024;
/// Raw WAV byte limit for OpenRouter's JSON base64 `input_audio` payload so
/// base64 expansion (~4/3) plus JSON metadata stays within the 25 MB cap.
pub const CLOUD_OPENROUTER_MAX_RAW_BYTES: usize = 18 * 1024 * 1024;
/// Maximum audio duration in a single uploaded track chunk (8 min; ~15.36 MB raw PCM WAV).
pub const CLOUD_TRANSCRIPTION_MAX_CHUNK_MS: u64 = 8 * 60 * 1000;
pub const CLOUD_TRANSCRIPTION_TIMEOUT: Duration = Duration::from_secs(180);
pub const CLOUD_TRANSCRIPTION_ENGINE: &str = "cloud";
pub const CLOUD_DEFAULT_MODEL_OPENROUTER: &str = "microsoft/mai-transcribe-2";
pub const CLOUD_MAI_TRANSCRIBE_2_USD_PER_MIN: f64 = 0.10 / 60.0;
pub const CLOUD_OPENAI_MINI_TRANSCRIBE_USD_PER_MIN: f64 = 0.003;
pub const CLOUD_DEFAULT_USD_PER_MIN: f64 = 0.006;

/// Sanitizes, deduplicates (case-insensitively, keeping first casing), and
/// caps user-reviewed custom vocabulary terms.
pub fn sanitize_custom_vocabulary(terms: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in terms {
        let cleaned: String = raw
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let trimmed = cleaned.trim_matches(|c: char| {
            !c.is_alphanumeric() && !matches!(c, '-' | '\'' | '.' | '+' | '/')
        });
        let trimmed = trimmed.trim();
        if trimmed.is_empty() || trimmed.chars().count() > CUSTOM_VOCAB_MAX_TERM_CHARS {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
            if out.len() >= CUSTOM_VOCAB_MAX_TERMS {
                break;
            }
        }
    }
    out
}

/// Builds a short, sanitized `initial_prompt` prioritizing the meeting title
/// and attendee display names first, then appending user-reviewed custom
/// vocabulary terms up to [`WHISPER_INITIAL_PROMPT_MAX_TOKENS`] and
/// [`WHISPER_INITIAL_PROMPT_MAX_CHARS`].
pub fn sanitize_initial_prompt_with_vocab(
    title: &str,
    attendees: &[String],
    custom_vocab: &[String],
) -> Option<String> {
    let sanitized_vocab = sanitize_custom_vocabulary(custom_vocab);
    let mut seen = std::collections::HashSet::new();
    let mut terms: Vec<String> = Vec::new();
    for raw in std::iter::once(title)
        .chain(attendees.iter().map(String::as_str))
        .chain(sanitized_vocab.iter().map(String::as_str))
    {
        let cleaned: String = raw
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        for token in cleaned.split_whitespace() {
            let trimmed =
                token.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-');
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.to_ascii_lowercase();
            if seen.insert(key) {
                terms.push(trimmed.to_string());
                if terms.len() >= WHISPER_INITIAL_PROMPT_MAX_TOKENS {
                    break;
                }
            }
        }
        if terms.len() >= WHISPER_INITIAL_PROMPT_MAX_TOKENS {
            break;
        }
    }
    if terms.is_empty() {
        return None;
    }
    let mut out = String::new();
    for term in terms {
        let sep = if out.is_empty() { "" } else { ", " };
        if out.len() + sep.len() + term.len() > WHISPER_INITIAL_PROMPT_MAX_CHARS {
            break;
        }
        out.push_str(sep);
        out.push_str(&term);
    }
    (!out.is_empty()).then_some(out)
}

/// Whether `provider` exposes a supported cloud audio transcription endpoint.
pub fn cloud_provider_supported(provider: crate::ai::AiProvider) -> bool {
    matches!(
        provider,
        crate::ai::AiProvider::OpenRouter
            | crate::ai::AiProvider::OpenAi
            | crate::ai::AiProvider::Fireworks
            | crate::ai::AiProvider::Custom
    )
}

/// Conservative per-minute USD estimate used to reserve against the daily AI
/// spending limit before uploading an audio chunk.
pub fn estimate_cloud_transcription_cost_usd(
    provider: crate::ai::AiProvider,
    model: &str,
    total_audio_ms: u64,
) -> f64 {
    if total_audio_ms == 0 {
        return 0.0;
    }
    let lower = model.trim().to_ascii_lowercase();
    let per_minute = if lower.contains("mai-transcribe-2") {
        CLOUD_MAI_TRANSCRIBE_2_USD_PER_MIN
    } else if lower.contains("gpt-4o-mini-transcribe")
        || matches!(provider, crate::ai::AiProvider::Fireworks)
    {
        CLOUD_OPENAI_MINI_TRANSCRIBE_USD_PER_MIN
    } else {
        CLOUD_DEFAULT_USD_PER_MIN
    };
    (total_audio_ms as f64 / 60_000.0) * per_minute
}

/// Normalizes a user-chosen language setting (`None` or `"auto"` -> `None`,
/// otherwise a validated lowercase ASCII language tag such as `"en"` or `"pt-br"`).
pub fn normalize_language_code(input: Option<&str>) -> Option<String> {
    let raw = input?.trim().to_ascii_lowercase();
    if raw.is_empty() || raw == "auto" {
        return None;
    }
    let valid = raw.len() <= 12
        && raw.split('-').all(|part| {
            (2..=4).contains(&part.len()) && part.chars().all(|c| c.is_ascii_lowercase())
        });
    valid.then_some(raw)
}

/// Lines dropped from a transcript as whisper hallucinations, compared by
/// their words (case and punctuation ignored). Whisper produces these from
/// silence, music, and noise; voice activity detection removes most of the
/// audio that causes them, and this catches the rest. Text wholly inside
/// brackets or parentheses ("[BLANK_AUDIO]", "(music)") is dropped too.
pub const HALLUCINATIONS: &[&str] = &[
    "Thank you.",
    "Thanks for watching!",
    "Thank you for watching.",
    "Thank you so much for watching.",
    "Please subscribe.",
    "Subtitles by the Amara.org community",
    "you",
    "[BLANK_AUDIO]",
];

/// Whisper decoding: beam search width (the spike's accuracy figures used 5).
pub const WHISPER_BEAM_SIZE: i32 = 5;
/// Whisper's no-speech probability above which a window is treated as
/// silence.
pub const WHISPER_NO_SPEECH_THRESHOLD: f32 = 0.55;

/// The transcription worker: wall-clock time allowed to load the models.
pub const WORKER_LOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// The fixed part of the time allowed for one segment request.
pub const WORKER_REQUEST_BASE_TIMEOUT: Duration = Duration::from_secs(60);
/// The part that scales with the request's audio: this many seconds of
/// wall-clock time per second of audio. Measured real-time factors are
/// 0.04 to 0.32, so 4 leaves room for slow Macs and a busy machine.
pub const WORKER_REQUEST_TIME_PER_AUDIO: u32 = 4;
/// Physical footprint the Fast model's worker may reach before it is
/// killed. A two-hour recording in the VM peaked at 700 MiB on Metal (its
/// paravirtual GPU; the developer's Mac must confirm), so 1.5 times that
/// would be 1,050 MiB; the budget keeps the floor of 1.5 times the spike's
/// 796 MB on the CPU instead. See `docs/meeting-recording-plan.md`
/// (Memory during long meetings).
pub const WORKER_MEMORY_FAST_BYTES: u64 = 1_150 * MIB;
/// The same for the Accurate model: it peaked at 1,152 MiB in the VM, and
/// 1.5 times the spike's 1,317 MB on the CPU (1,884 MiB) is the floor.
pub const WORKER_MEMORY_ACCURATE_BYTES: u64 = 1_900 * MIB;
/// Memory the Mac must have available, on top of the model's budget, before
/// a worker starts, so starting one never pushes the Mac into swap.
pub const WORKER_START_MARGIN_BYTES: u64 = 512 * MIB;
/// Transcribing during a recording: finished audio that must be waiting
/// before a worker starts. The worker transcribes what is waiting and then
/// exits, so the model is in memory for a minute or two at a time rather
/// than for the whole meeting.
pub const LIVE_BATCH: Duration = Duration::from_secs(5 * 60);
/// Largest frame either side of the worker protocol may send. One segment's
/// lines are a few kilobytes.
pub const WORKER_MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Largest segment file the worker reads: twice a full segment, so a
/// damaged or foreign file can't make it read without bound.
pub const WORKER_MAX_SEGMENT_FILE_BYTES: u64 =
    44 + 2 * SEGMENT_LENGTH.as_secs() * OUTPUT_SAMPLE_RATE as u64 * 2;
/// Scheduling priority (nice value) of the worker, so a transcription never
/// competes with the call it records.
pub const WORKER_NICE: i32 = 10;
/// How often the transcription thread looks for work without being woken
/// (new closed segments during a recording, a change of power source).
pub const TRANSCRIPTION_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Most whisper threads, whatever the core count.
pub const WORKER_MAX_THREADS: usize = 8;

/// Wall-clock time allowed for one segment request with this much audio.
/// The audio carried over from the previous segment is at most one span, so
/// it is added in.
pub fn worker_request_timeout(audio_ms: u64) -> Duration {
    let audio = Duration::from_millis(audio_ms + VAD_MAX_SPAN_MS as u64);
    WORKER_REQUEST_BASE_TIMEOUT + audio * WORKER_REQUEST_TIME_PER_AUDIO
}

/// The physical footprint a worker running `model` may reach.
pub const fn worker_memory_budget(model: TranscriptionModel) -> u64 {
    match model {
        TranscriptionModel::Fast => WORKER_MEMORY_FAST_BYTES,
        TranscriptionModel::Accurate => WORKER_MEMORY_ACCURATE_BYTES,
    }
}

/// Whether a worker for `model` may start with this much memory available:
/// its budget plus [`WORKER_START_MARGIN_BYTES`].
pub fn memory_allows_start(model: TranscriptionModel, available_bytes: u64) -> bool {
    available_bytes >= worker_memory_budget(model).saturating_add(WORKER_START_MARGIN_BYTES)
}

/// Whether this much finished, untranscribed audio of a recording in
/// progress is enough to start a batch.
pub fn live_batch_due(waiting_ms: u64) -> bool {
    waiting_ms >= LIVE_BATCH.as_millis() as u64
}

/// Whisper threads for a machine with this many cores: half of them, so the
/// call and the rest of the Mac stay responsive, at least one and at most
/// [`WORKER_MAX_THREADS`].
pub fn transcription_threads(cores: usize) -> usize {
    (cores / 2).clamp(1, WORKER_MAX_THREADS)
}

/// Model downloads: redirects followed at most, all over https to
/// [`model_host_allowed`] hosts.
pub const MODEL_DOWNLOAD_MAX_REDIRECTS: usize = 5;
/// Time allowed to connect to the download host.
pub const MODEL_DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for the next bytes of a download before it fails (and can
/// be resumed).
pub const MODEL_DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(60);
/// Shortest time between two download progress events (at most 4 a second).
pub const MODEL_PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

/// Whether a download may follow its `count`th redirect.
pub fn redirect_allowed(count: usize) -> bool {
    count <= MODEL_DOWNLOAD_MAX_REDIRECTS
}

/// Whether a model may be downloaded from (or redirected to) this host:
/// Hugging Face, which serves the pinned files and redirects to its own
/// content hosts. `huggingface.co` and its subdomains, and subdomains of
/// `hf.co`.
pub fn model_host_allowed(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "huggingface.co" || host.ends_with(".huggingface.co") || host.ends_with(".hf.co")
}

/// Whether a download progress event is due this long after the last one.
pub fn progress_due(since_last: Duration) -> bool {
    since_last >= MODEL_PROGRESS_INTERVAL
}

/// Whether a download of `remaining` more bytes leaves the floor recording
/// needs, [`MIN_FREE_DISK_BYTES`], free.
pub fn download_fits(free_bytes: u64, remaining: u64) -> bool {
    free_bytes >= remaining.saturating_add(MIN_FREE_DISK_BYTES)
}

/// Most transcript text sent in one recap request, in UTF-8 bytes. A starting
/// point: about a three-hour meeting, well inside current provider context
/// windows.
pub const MAX_RECAP_TRANSCRIPT_BYTES: usize = 400_000;
/// Longest recap summary, in words.
pub const MAX_RECAP_SUMMARY_WORDS: usize = 400;
/// Hard UTF-8 character limit for a summary stored inside a follow-through section.
pub const MAX_FOLLOW_THROUGH_SUMMARY_CHARS: usize = 4_000;
/// Maximum character length for user-authored meeting summary instructions.
pub const MAX_RECAP_INSTRUCTIONS_CHARS: usize = 2_000;

fn allowed_summary_character(c: char) -> bool {
    !c.is_control() || matches!(c, '\n' | '\r' | '\t')
}

/// Strips control characters from text before writing a settings
/// export. Line breaks and tabs are part of the user's
/// formatting and survive unchanged, including classic `\r\n` line endings in
/// exports written by older builds.
pub fn sanitize_meeting_summary_instructions(value: &str) -> String {
    value
        .chars()
        .filter(|c| allowed_summary_character(*c))
        .collect()
}

/// The single native validation rule for meeting summary instructions, shared
/// by settings transfer, synced preference ingestion, and recap requests.
/// Length is counted in Unicode characters, as in the webview's counter.
pub fn meeting_summary_instructions_valid(value: &str) -> bool {
    value.chars().count() <= MAX_RECAP_INSTRUCTIONS_CHARS
        && value.chars().all(allowed_summary_character)
}

/// A pinned model file the app may download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub file_name: &'static str,
    pub bytes: u64,
    /// Lowercase hex SHA-256 of the whole file.
    pub sha256: &'static str,
    pub url: &'static str,
}

/// The whisper model the user chose in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptionModel {
    Fast,
    Accurate,
}

impl TranscriptionModel {
    #[cfg(test)]
    pub const ALL: [Self; 2] = [Self::Fast, Self::Accurate];

    pub const fn file(self) -> ModelFile {
        match self {
            Self::Fast => ModelFile {
                file_name: "ggml-small.en-q5_1.bin",
                bytes: 190_098_681,
                sha256: "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
            },
            Self::Accurate => ModelFile {
                file_name: "ggml-large-v3-turbo-q5_0.bin",
                bytes: 574_041_195,
                sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
            },
        }
    }
}

/// The voice activity model, downloaded with the first transcription model.
pub const VAD_MODEL: ModelFile = ModelFile {
    file_name: "ggml-silero-v5.1.2.bin",
    bytes: 885_098,
    sha256: "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin",
};

/// Whether a recording that has run this long has reached the length limit.
pub fn length_limit_reached(elapsed: Duration) -> bool {
    elapsed >= MAX_RECORDING
}

/// Whether this much free space is below the floor recording needs.
pub fn disk_is_low(free_bytes: u64) -> bool {
    free_bytes < MIN_FREE_DISK_BYTES
}

/// Whether a transcript of this many bytes fits in one recap request.
pub fn recap_transcript_fits(bytes: usize) -> bool {
    bytes <= MAX_RECAP_TRANSCRIPT_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_audio_needs_macos_14_4() {
        assert!(!macos_has_system_audio(13, 6));
        assert!(!macos_has_system_audio(14, 3));
        assert!(macos_has_system_audio(14, 4));
        assert!(macos_has_system_audio(15, 0));
        assert!(macos_has_system_audio(26, 0));
    }

    #[test]
    fn length_limit_is_checked_below_at_and_above() {
        assert!(!length_limit_reached(
            MAX_RECORDING - Duration::from_millis(1)
        ));
        assert!(length_limit_reached(MAX_RECORDING));
        assert!(length_limit_reached(
            MAX_RECORDING + Duration::from_millis(1)
        ));
    }

    #[test]
    fn disk_floor_is_checked_below_at_and_above() {
        assert!(disk_is_low(MIN_FREE_DISK_BYTES - 1));
        assert!(!disk_is_low(MIN_FREE_DISK_BYTES));
        assert!(!disk_is_low(MIN_FREE_DISK_BYTES + 1));
    }

    #[test]
    fn recap_transcript_size_is_checked_below_at_and_above() {
        assert!(recap_transcript_fits(MAX_RECAP_TRANSCRIPT_BYTES - 1));
        assert!(recap_transcript_fits(MAX_RECAP_TRANSCRIPT_BYTES));
        assert!(!recap_transcript_fits(MAX_RECAP_TRANSCRIPT_BYTES + 1));
    }

    #[test]
    fn meeting_summary_instructions_validation_is_shared_and_narrow() {
        assert!(meeting_summary_instructions_valid(""));
        assert!(meeting_summary_instructions_valid("Lead with decisions."));
        // Line breaks and tabs are valid user formatting, including CRLF in
        // exports written before the webview normalized them.
        let multiline = "Overview\r\n\tOwners\nRisks";
        assert!(meeting_summary_instructions_valid(multiline));
        assert_eq!(sanitize_meeting_summary_instructions(multiline), multiline);

        assert!(meeting_summary_instructions_valid(
            &"é".repeat(MAX_RECAP_INSTRUCTIONS_CHARS)
        ));
        assert!(!meeting_summary_instructions_valid(
            &"é".repeat(MAX_RECAP_INSTRUCTIONS_CHARS + 1)
        ));
        for invalid in ["Good\n\tBad\u{0}", "Bad\u{7f}", "Bad\u{85}", "Bad\u{1f}"] {
            assert!(!meeting_summary_instructions_valid(invalid), "{invalid:?}");
        }
        // Sanitizing local text removes only the unsupported controls.
        assert_eq!(
            sanitize_meeting_summary_instructions("Good\n\tBad\u{0}\u{7f}"),
            "Good\n\tBad"
        );
    }

    #[test]
    fn model_pins_are_well_formed() {
        let mut files: Vec<ModelFile> = TranscriptionModel::ALL.iter().map(|m| m.file()).collect();
        files.push(VAD_MODEL);
        for file in files {
            assert_eq!(file.sha256.len(), 64, "{}", file.file_name);
            assert!(
                file.sha256
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                "{}",
                file.file_name
            );
            assert!(
                file.url.starts_with("https://huggingface.co/"),
                "{}",
                file.file_name
            );
            assert!(file.url.ends_with(file.file_name));
            assert!(file.bytes > 0);
        }
    }

    #[test]
    fn vad_padding_fits_within_the_span_limit() {
        assert!(VAD_PAD_BEFORE_MS + VAD_PAD_AFTER_MS < VAD_MAX_SPAN_MS);
    }

    #[test]
    fn request_timeouts_scale_with_audio() {
        assert_eq!(worker_request_timeout(0), Duration::from_secs(60 + 4 * 30));
        assert_eq!(
            worker_request_timeout(60_000),
            Duration::from_secs(60 + 4 * 90)
        );
        assert!(worker_request_timeout(60_001) > worker_request_timeout(60_000));
    }

    #[test]
    fn worker_memory_is_checked_per_model_below_at_and_above() {
        for (model, budget) in [
            (TranscriptionModel::Fast, WORKER_MEMORY_FAST_BYTES),
            (TranscriptionModel::Accurate, WORKER_MEMORY_ACCURATE_BYTES),
        ] {
            assert_eq!(worker_memory_budget(model), budget);
        }
        // No lower than 1.5 times the spike's peak on the CPU.
        assert!(WORKER_MEMORY_FAST_BYTES * 2 >= 3 * 796_000_000);
        assert!(WORKER_MEMORY_ACCURATE_BYTES * 2 >= 3 * 1_317_000_000);
    }

    #[test]
    fn a_worker_starts_only_with_its_budget_and_margin_available() {
        for model in TranscriptionModel::ALL {
            let needed = worker_memory_budget(model) + WORKER_START_MARGIN_BYTES;
            assert!(!memory_allows_start(model, needed - 1));
            assert!(memory_allows_start(model, needed));
            assert!(memory_allows_start(model, needed + 1));
        }
        assert!(!memory_allows_start(TranscriptionModel::Accurate, 0));
    }

    #[test]
    fn a_live_batch_is_due_below_at_and_above() {
        let batch = LIVE_BATCH.as_millis() as u64;
        assert_eq!(batch, 300_000);
        assert!(!live_batch_due(batch - 1));
        assert!(live_batch_due(batch));
        assert!(live_batch_due(batch + 1));
    }

    #[test]
    fn threads_are_half_the_cores_within_bounds() {
        assert_eq!(transcription_threads(0), 1);
        assert_eq!(transcription_threads(1), 1);
        assert_eq!(transcription_threads(6), 3);
        assert_eq!(
            transcription_threads(2 * WORKER_MAX_THREADS - 1),
            WORKER_MAX_THREADS - 1
        );
        assert_eq!(
            transcription_threads(2 * WORKER_MAX_THREADS),
            WORKER_MAX_THREADS
        );
        assert_eq!(
            transcription_threads(2 * WORKER_MAX_THREADS + 2),
            WORKER_MAX_THREADS
        );
    }

    #[test]
    fn redirects_are_capped_below_at_and_above() {
        assert!(redirect_allowed(MODEL_DOWNLOAD_MAX_REDIRECTS - 1));
        assert!(redirect_allowed(MODEL_DOWNLOAD_MAX_REDIRECTS));
        assert!(!redirect_allowed(MODEL_DOWNLOAD_MAX_REDIRECTS + 1));
    }

    #[test]
    fn progress_is_throttled_below_at_and_above() {
        let ms = Duration::from_millis(1);
        assert!(!progress_due(MODEL_PROGRESS_INTERVAL - ms));
        assert!(progress_due(MODEL_PROGRESS_INTERVAL));
        assert!(progress_due(MODEL_PROGRESS_INTERVAL + ms));
        assert_eq!(MODEL_PROGRESS_INTERVAL * 4, Duration::from_secs(1));
    }

    #[test]
    fn downloads_keep_the_disk_floor_below_at_and_above() {
        let remaining = 190_000_000;
        assert!(!download_fits(
            MIN_FREE_DISK_BYTES + remaining - 1,
            remaining
        ));
        assert!(download_fits(MIN_FREE_DISK_BYTES + remaining, remaining));
        assert!(download_fits(
            MIN_FREE_DISK_BYTES + remaining + 1,
            remaining
        ));
        assert!(!download_fits(u64::MAX - 1, u64::MAX));
    }

    #[test]
    fn only_hugging_face_hosts_serve_models() {
        for host in [
            "huggingface.co",
            "HuggingFace.co",
            "cdn-lfs.huggingface.co",
            "cdn-lfs-us-1.hf.co",
            "cas-bridge.xethub.hf.co",
            "huggingface.co.",
        ] {
            assert!(model_host_allowed(host), "{host}");
        }
        for host in [
            "hf.co",
            "evilhuggingface.co",
            "huggingface.co.evil.com",
            "huggingface.com",
            "xhf.co",
            "127.0.0.1",
            "",
        ] {
            assert!(!model_host_allowed(host), "{host}");
        }
    }

    #[test]
    fn segment_files_are_capped_at_twice_a_segment() {
        assert_eq!(WORKER_MAX_SEGMENT_FILE_BYTES, 44 + 2 * 1_920_000);
    }

    #[test]
    fn restart_backoff_doubles() {
        assert_eq!(RESTART_BACKOFF.map(|d| d.as_secs()), [1, 2, 4]);
    }

    #[test]
    fn initial_prompt_sanitizes_deduplicates_and_caps_tokens_and_chars() {
        assert_eq!(sanitize_initial_prompt_with_vocab("   ", &[], &[]), None);
        let prompt = sanitize_initial_prompt_with_vocab(
            "Q4\0 Roadmap\nSync",
            &["Alice".into(), "alice".into(), "Bob-Smith".into()],
            &[],
        )
        .unwrap();
        assert_eq!(prompt, "Q4, Roadmap, Sync, Alice, Bob-Smith");

        let many: Vec<String> = (0..120).map(|i| format!("Word{i}")).collect();
        let capped = sanitize_initial_prompt_with_vocab("Title", &many, &[]).unwrap();
        assert!(capped.split(", ").count() <= WHISPER_INITIAL_PROMPT_MAX_TOKENS);
        assert!(capped.len() <= WHISPER_INITIAL_PROMPT_MAX_CHARS);
    }

    #[test]
    fn language_codes_normalize_auto_and_reject_invalid() {
        assert_eq!(normalize_language_code(None), None);
        assert_eq!(normalize_language_code(Some("")), None);
        assert_eq!(normalize_language_code(Some("Auto")), None);
        assert_eq!(normalize_language_code(Some(" EN ")), Some("en".into()));
        assert_eq!(normalize_language_code(Some("pt-BR")), Some("pt-br".into()));
        assert_eq!(normalize_language_code(Some("en;rm")), None);
        assert_eq!(normalize_language_code(Some("x")), None);
    }

    #[test]
    fn offer_delay_and_silence_nudges_hold_below_at_and_above_thresholds() {
        let ms = Duration::from_millis(1);
        assert!(!offer_delay_elapsed(OFFER_MIC_DELAY - ms));
        assert!(offer_delay_elapsed(OFFER_MIC_DELAY));
        assert!(offer_delay_elapsed(OFFER_MIC_DELAY + ms));

        assert!(!still_recording_silence_reached(
            STILL_RECORDING_SILENCE - ms,
            false
        ));
        assert!(still_recording_silence_reached(
            STILL_RECORDING_SILENCE,
            false
        ));
        assert!(still_recording_silence_reached(
            STILL_RECORDING_SILENCE + ms,
            false
        ));

        assert!(!still_recording_silence_reached(
            STILL_RECORDING_PAST_END_SILENCE - ms,
            true
        ));
        assert!(still_recording_silence_reached(
            STILL_RECORDING_PAST_END_SILENCE,
            true
        ));

        // System-audio silence matrix (below, at, and above thresholds).
        assert!(!still_recording_system_silence_reached(
            STILL_RECORDING_PAST_END_OVERDUE_SYSTEM_SILENCE + ms,
            false,
            false
        ));
        assert!(!still_recording_system_silence_reached(
            STILL_RECORDING_SYSTEM_SILENCE - ms,
            false,
            true
        ));
        assert!(still_recording_system_silence_reached(
            STILL_RECORDING_SYSTEM_SILENCE,
            false,
            true
        ));
        assert!(!still_recording_system_silence_reached(
            STILL_RECORDING_PAST_END_SILENCE - ms,
            true,
            true
        ));
        assert!(still_recording_system_silence_reached(
            STILL_RECORDING_PAST_END_SILENCE,
            true,
            true
        ));
        assert!(!still_recording_system_silence_reached(
            STILL_RECORDING_PAST_END_OVERDUE_SYSTEM_SILENCE - ms,
            true,
            false
        ));
        assert!(still_recording_system_silence_reached(
            STILL_RECORDING_PAST_END_OVERDUE_SYSTEM_SILENCE,
            true,
            false
        ));

        assert!(!system_audio_sustained(0));
        assert!(!system_audio_sustained(SYSTEM_AUDIO_SUSTAINED_REPORTS - 1));
        assert!(system_audio_sustained(SYSTEM_AUDIO_SUSTAINED_REPORTS));
        assert!(system_audio_sustained(SYSTEM_AUDIO_SUSTAINED_REPORTS + 1));

        // Start notification grace window and stop-nudge snooze.
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let end = start + Duration::from_secs(1800);
        assert!(!start_offer_notify_window_open(
            start - ms,
            start,
            end,
            Duration::ZERO
        ));
        assert!(start_offer_notify_window_open(
            start,
            start,
            end,
            Duration::ZERO
        ));
        assert!(start_offer_notify_window_open(
            start + START_OFFER_NOTIFY_GRACE,
            start,
            end,
            Duration::ZERO
        ));
        assert!(!start_offer_notify_window_open(
            start + START_OFFER_NOTIFY_GRACE + ms,
            start,
            end,
            Duration::ZERO
        ));
        assert!(!start_offer_notify_window_open(
            end,
            start,
            end,
            Duration::ZERO
        ));
        let short_end = start + Duration::from_secs(60);
        assert!(!start_offer_notify_window_open(
            short_end,
            start,
            short_end,
            Duration::ZERO
        ));

        // With a join-lead, the window opens START_OFFER_JOIN_LEAD before the
        // start (inclusive) and stays shut any earlier; the grace end is unchanged.
        assert!(!start_offer_notify_window_open(
            start - START_OFFER_JOIN_LEAD - ms,
            start,
            end,
            START_OFFER_JOIN_LEAD
        ));
        assert!(start_offer_notify_window_open(
            start - START_OFFER_JOIN_LEAD,
            start,
            end,
            START_OFFER_JOIN_LEAD
        ));
        assert!(start_offer_notify_window_open(
            start - ms,
            start,
            end,
            START_OFFER_JOIN_LEAD
        ));
        assert!(start_offer_notify_window_open(
            start + START_OFFER_NOTIFY_GRACE,
            start,
            end,
            START_OFFER_JOIN_LEAD
        ));
        assert!(!start_offer_notify_window_open(
            start + START_OFFER_NOTIFY_GRACE + ms,
            start,
            end,
            START_OFFER_JOIN_LEAD
        ));
        // Without a join link (zero lead) the window never opens before the start.
        assert!(!start_offer_notify_window_open(
            start - START_OFFER_JOIN_LEAD,
            start,
            end,
            Duration::ZERO
        ));

        assert!(stop_nudge_snoozed(STILL_RECORDING_DISMISS_SNOOZE - ms));
        assert!(!stop_nudge_snoozed(STILL_RECORDING_DISMISS_SNOOZE));
        assert!(!stop_nudge_snoozed(STILL_RECORDING_DISMISS_SNOOZE + ms));
    }

    #[test]
    fn bundle_id_classifier_matches_conferencing_browsers_helpers_and_denylist() {
        assert_eq!(
            classify_bundle_id("us.zoom.xos"),
            MicProcessKind::Conferencing { app_name: "Zoom" }
        );
        assert_eq!(
            classify_bundle_id("com.tinyspeck.slackmacgap.helper"),
            MicProcessKind::Conferencing { app_name: "Slack" }
        );
        assert_eq!(
            classify_bundle_id("com.google.Chrome.helper.renderer"),
            MicProcessKind::Browser
        );
        assert_eq!(classify_bundle_id("com.apple.Siri"), MicProcessKind::Denied);
        assert_eq!(
            classify_bundle_id("com.electron.wispr-flow"),
            MicProcessKind::Denied
        );
        assert_eq!(
            classify_bundle_id("com.apple.VoiceMemos"),
            MicProcessKind::Denied
        );
        assert_eq!(
            classify_bundle_id("com.apple.QuickTimePlayerX.helper"),
            MicProcessKind::Denied
        );
        assert_eq!(classify_bundle_id("com.example.App"), MicProcessKind::Other);
        assert_eq!(classify_bundle_id("us.zoom.xosEvil"), MicProcessKind::Other);
        assert_eq!(classify_bundle_id(""), MicProcessKind::Other);
    }

    #[test]
    fn custom_vocabulary_sanitizes_deduplicates_and_enforces_caps() {
        let long_ok = "a".repeat(CUSTOM_VOCAB_MAX_TERM_CHARS);
        let too_long = "b".repeat(CUSTOM_VOCAB_MAX_TERM_CHARS + 1);
        let mut raw = vec![
            "  ThreeStrands\n ".to_string(),
            "threestrands".to_string(),
            long_ok.clone(),
            too_long,
            "   ".to_string(),
            "whisper.cpp".to_string(),
        ];
        for i in 0..(CUSTOM_VOCAB_MAX_TERMS + 10) {
            raw.push(format!("Term{i}"));
        }
        let cleaned = sanitize_custom_vocabulary(&raw);
        assert_eq!(cleaned.len(), CUSTOM_VOCAB_MAX_TERMS);
        assert_eq!(cleaned[0], "ThreeStrands");
        assert_eq!(cleaned[1], long_ok);
        assert_eq!(cleaned[2], "whisper.cpp");
    }

    #[test]
    fn initial_prompt_with_vocab_puts_meeting_context_before_custom_terms() {
        let prompt = sanitize_initial_prompt_with_vocab(
            "Launch Sync",
            &["Ann".into()],
            &[
                "ThreeStrands".into(),
                "Launch".into(),
                "SpeechAnalyzer".into(),
            ],
        )
        .unwrap();
        assert_eq!(prompt, "Launch, Sync, Ann, ThreeStrands, SpeechAnalyzer");
    }

    #[test]
    fn cloud_limits_and_estimates_stay_within_provider_caps() {
        // OpenRouter JSON base64 (4/3 + overhead) fits inside the 25 MB upload limit.
        assert!((CLOUD_OPENROUTER_MAX_RAW_BYTES * 4) / 3 <= CLOUD_TRANSCRIPTION_MAX_UPLOAD_BYTES);
        let one_chunk_wav = 44
            + (CLOUD_TRANSCRIPTION_MAX_CHUNK_MS / 1000) as usize * OUTPUT_SAMPLE_RATE as usize * 2;
        assert!(one_chunk_wav < CLOUD_OPENROUTER_MAX_RAW_BYTES);
        assert!(cloud_provider_supported(crate::ai::AiProvider::OpenRouter));
        assert!(cloud_provider_supported(crate::ai::AiProvider::OpenAi));
        assert!(cloud_provider_supported(crate::ai::AiProvider::Fireworks));
        assert!(cloud_provider_supported(crate::ai::AiProvider::Custom));
        assert!(!cloud_provider_supported(crate::ai::AiProvider::Anthropic));
        assert!(!cloud_provider_supported(crate::ai::AiProvider::None));
        let mai = estimate_cloud_transcription_cost_usd(
            crate::ai::AiProvider::OpenRouter,
            CLOUD_DEFAULT_MODEL_OPENROUTER,
            60 * 60 * 1000,
        );
        assert!((mai - 0.10).abs() < 1e-9);
        assert_eq!(
            estimate_cloud_transcription_cost_usd(
                crate::ai::AiProvider::OpenRouter,
                CLOUD_DEFAULT_MODEL_OPENROUTER,
                0
            ),
            0.0
        );
    }
}
