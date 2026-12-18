fn tray_menu<Tz: chrono::TimeZone>(
    status: &RecordingStatus,
    settings: &RecordingSettings,
    transcribing: Option<&TrayTranscription>,
    reviews: &[TrayReview],
    offers: &[TrayOffer],
    upcoming: &[TrayMeeting],
    now: chrono::DateTime<Tz>,
) -> Vec<MenuItemModel> {
    super::tray_menu(
        status,
        settings,
        transcribing,
        &TrayTranscriptionQueue::default(),
        reviews,
        offers,
        upcoming,
        now,
    )
}

use super::*;
use crate::recording::TrackStatus;

fn idle() -> RecordingStatus {
    RecordingStatus {
        state: RecordingPhase::Idle,
        recording_id: None,
        title: None,
        event_ref: None,
        elapsed_ms: 0,
        tracks: Vec::new(),
        system_audio: SystemAudioSupport::Available,
        system_audio_silent_warning: false,
        last_stop_reason: None,
        still_recording_nudge: false,
    }
}

fn recording(state: RecordingPhase, system: TrackRunState) -> RecordingStatus {
    RecordingStatus {
        state,
        recording_id: Some("r1".into()),
        title: Some("Weekly Sync".into()),
        elapsed_ms: 754_000,
        tracks: vec![
            TrackStatus {
                track: Track::Mic,
                state: TrackRunState::Active,
                signal_active: false,
            },
            TrackStatus {
                track: Track::System,
                state: system,
                signal_active: false,
            },
        ],
        ..idle()
    }
}

fn labels(items: &[MenuItemModel]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            MenuItemModel::Action { label, .. } => label.clone(),
            MenuItemModel::Status(text) => format!("[{text}]"),
            MenuItemModel::Separator => "---".into(),
        })
        .collect()
}

const FOOTER: [&str; 4] = ["---", "Open ThreeStrands", "Settings…", "Quit ThreeStrands"];

fn fixed_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::DateTime::parse_from_rfc3339("2026-11-27T10:00:00-05:00").unwrap()
}

fn rec_on() -> RecordingSettings {
    RecordingSettings {
        record_meetings: true,
        ..Default::default()
    }
}

fn meeting_at(
    id: &str,
    title: &str,
    start: &str,
    end: &str,
    join_url: Option<&str>,
    join_provider: Option<&str>,
    is_tomorrow: bool,
) -> TrayMeeting {
    TrayMeeting {
        event_ref: NoteReference {
            version: 1,
            kind: "event".into(),
            id: id.into(),
            account: Some("you@example.com".into()),
            calendar: Some("work".into()),
            note: None,
            contact: None,
            series: None,
        },
        title: title.into(),
        start: SystemTime::from(chrono::DateTime::parse_from_rfc3339(start).unwrap()),
        end: SystemTime::from(chrono::DateTime::parse_from_rfc3339(end).unwrap()),
        attendees: vec!["ann@example.org".into()],
        join_url: join_url.map(str::to_string),
        join_provider: join_provider.map(str::to_string),
        is_tomorrow,
    }
}

#[test]
fn idle_offers_start_and_the_app_items() {
    let menu = tray_menu(&idle(), &rec_on(), None, &[], &[], &[], fixed_now());
    let mut expected = vec!["Start Recording"];
    expected.extend(FOOTER);
    assert_eq!(labels(&menu), expected);
    assert_eq!(
        menu[0],
        MenuItemModel::Action {
            command: TrayCommand::Start,
            label: "Start Recording".into()
        }
    );
}

#[test]
fn recording_shows_a_status_line_pause_and_stop() {
    let status = recording(RecordingPhase::Recording, TrackRunState::Active);
    let menu = tray_menu(&status, &rec_on(), None, &[], &[], &[], fixed_now());
    let mut expected = vec![
        "[Recording “Weekly Sync” · 12:34]",
        "[Mic: Silent · System: Silent]",
        "Pause Recording",
        "Stop Recording",
    ];
    expected.extend(FOOTER);
    assert_eq!(labels(&menu), expected);
    assert!(menu.contains(&MenuItemModel::Action {
        command: TrayCommand::Pause,
        label: "Pause Recording".into()
    }));
}

#[test]
fn recording_shows_live_audio_monitors_and_silent_system_audio_warning() {
    let mut status = recording(RecordingPhase::Recording, TrackRunState::Active);
    let before = tray_menu(&status, &rec_on(), None, &[], &[], &[], fixed_now());
    status.tracks[0].signal_active = true;
    let mic_active = tray_menu(&status, &rec_on(), None, &[], &[], &[], fixed_now());
    assert!(same_shape(&before, &mic_active));
    assert_eq!(
        status_lines(&mic_active),
        [
            "Recording “Weekly Sync” · 12:34",
            "Mic: Active · System: Silent"
        ]
    );

    status.tracks[1].signal_active = true;
    let both_active = tray_menu(&status, &rec_on(), None, &[], &[], &[], fixed_now());
    assert_eq!(
        status_lines(&both_active),
        [
            "Recording “Weekly Sync” · 12:34",
            "Mic: Active · System: Active"
        ]
    );

    let mic_only = recording(RecordingPhase::Recording, TrackRunState::Unavailable);
    assert_eq!(
        status_lines(&tray_menu(
            &mic_only,
            &rec_on(),
            None,
            &[],
            &[],
            &[],
            fixed_now()
        )),
        [
            "Recording “Weekly Sync” · 12:34 · Microphone only",
            "Mic: Silent"
        ]
    );

    let mut warned = recording(RecordingPhase::Recording, TrackRunState::Active);
    warned.system_audio_silent_warning = true;
    let warned_menu = tray_menu(&warned, &rec_on(), None, &[], &[], &[], fixed_now());
    let mut expected = vec![
        "[Recording “Weekly Sync” · 12:34]",
        "[Mic: Silent · System: Silent]",
        "[System audio is silent]",
        "Check System Audio Permission…",
        "Pause Recording",
        "Stop Recording",
    ];
    expected.extend(FOOTER);
    assert_eq!(labels(&warned_menu), expected);
    assert!(warned_menu.contains(&MenuItemModel::Action {
        command: TrayCommand::OpenSystemAudioSettings,
        label: "Check System Audio Permission…".into(),
    }));
}

#[test]
fn paused_offers_resume() {
    let mut status = recording(RecordingPhase::Paused, TrackRunState::Active);
    status.tracks[0].signal_active = true;
    let menu = tray_menu(&status, &rec_on(), None, &[], &[], &[], fixed_now());
    let mut expected = vec![
        "[Paused “Weekly Sync” · 12:34]",
        "Resume Recording",
        "Stop Recording",
    ];
    expected.extend(FOOTER);
    assert_eq!(labels(&menu), expected);
}

#[test]
fn the_status_line_says_microphone_only_without_system_audio() {
    for system in [TrackRunState::Unavailable, TrackRunState::Failed] {
        let status = recording(RecordingPhase::Recording, system);
        assert_eq!(
            status_line(&tray_menu(
                &status,
                &rec_on(),
                None,
                &[],
                &[],
                &[],
                fixed_now()
            )),
            Some("Recording “Weekly Sync” · 12:34 · Microphone only"),
            "{system:?}"
        );
    }
    // Restarting is not (yet) microphone-only.
    let status = recording(RecordingPhase::Recording, TrackRunState::Restarting);
    assert_eq!(
        status_line(&tray_menu(
            &status,
            &rec_on(),
            None,
            &[],
            &[],
            &[],
            fixed_now()
        )),
        Some("Recording “Weekly Sync” · 12:34")
    );
    let mut old_macos = recording(RecordingPhase::Recording, TrackRunState::Unavailable);
    old_macos.system_audio = SystemAudioSupport::NeedsMacos {
        major: 14,
        minor: 2,
    };
    old_macos.tracks.retain(|t| t.track == Track::Mic);
    assert!(status_line(&tray_menu(
        &old_macos,
        &rec_on(),
        None,
        &[],
        &[],
        &[],
        fixed_now()
    ))
    .unwrap()
    .ends_with(" · Microphone only"));
}

#[test]
fn long_titles_are_shortened_in_the_status_line() {
    let mut status = recording(RecordingPhase::Recording, TrackRunState::Active);
    status.title = Some("Quarterly planning review with the whole extended team".into());
    assert_eq!(
        status_line(&tray_menu(
            &status,
            &rec_on(),
            None,
            &[],
            &[],
            &[],
            fixed_now()
        )),
        Some("Recording “Quarterly planning review with the…” · 12:34")
    );
}

#[test]
fn elapsed_time_formats_minutes_then_hours() {
    assert_eq!(format_elapsed(0), "0:00");
    assert_eq!(format_elapsed(59_999), "0:59");
    assert_eq!(format_elapsed(754_000), "12:34");
    assert_eq!(format_elapsed(3_599_000), "59:59");
    assert_eq!(format_elapsed(3_600_000), "1:00:00");
    assert_eq!(format_elapsed(4 * 3_600_000 + 61_000), "4:01:01");
}

#[test]
fn only_the_status_line_changing_keeps_the_menu_shape() {
    let settings = rec_on();
    let mut status = recording(RecordingPhase::Recording, TrackRunState::Active);
    let before = tray_menu(&status, &settings, None, &[], &[], &[], fixed_now());
    status.elapsed_ms += 1000;
    let after = tray_menu(&status, &settings, None, &[], &[], &[], fixed_now());
    assert!(same_shape(&before, &after));
    assert_ne!(status_line(&before), status_line(&after));
    status.state = RecordingPhase::Paused;
    assert!(!same_shape(
        &before,
        &tray_menu(&status, &settings, None, &[], &[], &[], fixed_now())
    ));
    assert!(!same_shape(
        &before,
        &tray_menu(&idle(), &settings, None, &[], &[], &[], fixed_now())
    ));
}

#[test]
fn menu_ids_round_trip_and_ignore_other_menus() {
    for command in TrayCommand::STATIC {
        assert_eq!(TrayCommand::from_id(command.id().as_ref()), Some(command));
    }
    for i in 0..policy::MAX_TRAY_MEETINGS {
        assert_eq!(
            TrayCommand::from_id(TrayCommand::JoinMeeting(i).id().as_ref()),
            Some(TrayCommand::JoinMeeting(i))
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::OpenMeeting(i).id().as_ref()),
            Some(TrayCommand::OpenMeeting(i))
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::JoinAndRecordMeeting(i).id().as_ref()),
            Some(TrayCommand::JoinAndRecordMeeting(i))
        );
    }
    for i in 0..policy::MAX_TRAY_OFFERS {
        assert_eq!(
            TrayCommand::from_id(TrayCommand::RecordOffer(i).id().as_ref()),
            Some(TrayCommand::RecordOffer(i))
        );
    }
    assert_eq!(
        TrayCommand::from_id(&format!(
            "recording-tray-join-{}",
            policy::MAX_TRAY_MEETINGS
        )),
        None
    );
    assert_eq!(
        TrayCommand::from_id(&format!(
            "recording-tray-record-offer-{}",
            policy::MAX_TRAY_OFFERS
        )),
        None
    );
    assert_eq!(
        TrayCommand::from_id(&format!(
            "recording-tray-join-and-record-{}",
            policy::MAX_TRAY_MEETINGS
        )),
        None
    );
    assert_eq!(TrayCommand::from_id("recording-tray-join-+0"), None);
    assert_eq!(
        TrayCommand::from_id("recording-tray-join-and-record-+0"),
        None
    );
    assert_eq!(
        TrayCommand::from_id("recording-tray-join-and-record-"),
        None
    );
    assert_eq!(TrayCommand::from_id("recording-tray-open-meeting-99"), None);
    assert_eq!(TrayCommand::from_id("recording-tray-record-offer-+0"), None);
    assert_eq!(TrayCommand::from_id("quit"), None);
    assert_eq!(TrayCommand::from_id("recording-tray-status"), None);
}

#[test]
fn the_icon_shows_while_record_meetings_is_on_upcoming_meetings_show_or_a_recording_runs() {
    let on = rec_on();
    let off = RecordingSettings::default();
    let meetings_hidden = RecordingSettings {
        show_upcoming_meetings_in_tray: false,
        ..Default::default()
    };
    let live = recording(RecordingPhase::Recording, TrackRunState::Active);
    let paused = recording(RecordingPhase::Paused, TrackRunState::Active);
    assert!(tray_visible(&on, &idle(), false, false, true));
    assert!(!tray_visible(&off, &idle(), false, false, true));
    assert!(tray_visible(&off, &idle(), false, true, true));
    assert!(!tray_visible(&meetings_hidden, &idle(), false, true, true));
    assert!(
        tray_visible(&off, &live, false, false, true),
        "turned off mid-recording"
    );
    assert!(tray_visible(&off, &paused, false, false, true));
    assert!(
        !tray_visible(&on, &live, false, true, false),
        "never where recording is unsupported"
    );
}

#[test]
fn tray_start_brings_the_window_forward_when_the_webview_must_show_something() {
    let first = RecordingSettings {
        consent_acknowledged: false,
        remind_to_tell: false,
        ..Default::default()
    };
    assert!(start_shows_window(&first), "the consent dialog");
    let reminded = RecordingSettings {
        consent_acknowledged: true,
        remind_to_tell: true,
        ..Default::default()
    };
    assert!(start_shows_window(&reminded), "the reminder notice");
    let quiet = RecordingSettings {
        consent_acknowledged: true,
        remind_to_tell: false,
        ..Default::default()
    };
    assert!(!start_shows_window(&quiet));
    assert!(
        start_shows_window_with_continuable(&quiet, true),
        "the continue dialog lives in the window"
    );
    assert!(!start_shows_window_with_continuable(&quiet, false));
}

#[test]
fn icons_are_template_images_with_distinct_idle_and_recording_shapes() {
    let idle_icon = icon_rgba(TrayIconKind::Idle);
    let badged_icon = icon_rgba(TrayIconKind::IdleBadged);
    let live_icon = icon_rgba(TrayIconKind::Recording);
    for icon in [&idle_icon, &badged_icon, &live_icon] {
        assert_eq!(icon.len(), (ICON_PIXELS * ICON_PIXELS * 4) as usize);
        assert!(
            icon.chunks_exact(4)
                .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0),
            "template images are black; macOS tints them"
        );
        assert!(icon.chunks_exact(4).any(|p| p[3] == 255));
        assert_eq!(icon[3], 0, "the corner is transparent");
    }
    assert_ne!(idle_icon, live_icon);
    assert_ne!(idle_icon, badged_icon);
    let alpha_at = |icon: &[u8], x: u32, y: u32| icon[((y * ICON_PIXELS + x) * 4 + 3) as usize];
    // Idle has the three strands without badges; Recording adds the bottom-right dot; IdleBadged adds the top-right badge.
    assert_eq!(alpha_at(&idle_icon, 18, 18), 255);
    assert_eq!(alpha_at(&idle_icon, 30, 32), 0);
    assert_eq!(alpha_at(&live_icon, 30, 32), 255);
    assert_eq!(alpha_at(&idle_icon, 29, 7), 0);
    assert_eq!(alpha_at(&badged_icon, 29, 7), 255, "top-right offer badge");
    assert_eq!(icon_kind(&idle(), false, false), TrayIconKind::Idle);
    assert_eq!(icon_kind(&idle(), false, true), TrayIconKind::IdleBadged);
    assert_eq!(
        icon_kind(
            &recording(RecordingPhase::Paused, TrackRunState::Active),
            false,
            true
        ),
        TrayIconKind::Recording
    );
}

fn job(percent: u8) -> TrayTranscription {
    TrayTranscription {
        title: "Design Review".into(),
        percent,
        event_ref: None,
    }
}

#[test]
fn a_transcription_after_stop_gets_its_own_status_line() {
    let settings = rec_on();
    let menu = tray_menu(
        &idle(),
        &settings,
        Some(&job(40)),
        &[],
        &[],
        &[],
        fixed_now(),
    );
    let mut expected = vec![
        "Start Recording",
        "---",
        "[Transcribing “Design Review”… 40%]",
    ];
    expected.extend(FOOTER);
    assert_eq!(labels(&menu), expected);
    // While another recording runs, both lines show.
    let live = recording(RecordingPhase::Recording, TrackRunState::Active);
    let both = tray_menu(&live, &settings, Some(&job(40)), &[], &[], &[], fixed_now());
    assert_eq!(
        status_lines(&both),
        [
            "Recording “Weekly Sync” · 12:34",
            "Mic: Silent · System: Silent",
            "Transcribing “Design Review”… 40%"
        ]
    );
    // Progress only changes text, so the menu is updated in place.
    assert!(same_shape(
        &menu,
        &tray_menu(
            &idle(),
            &settings,
            Some(&job(41)),
            &[],
            &[],
            &[],
            fixed_now()
        )
    ));
    assert!(!same_shape(
        &menu,
        &tray_menu(&idle(), &settings, None, &[], &[], &[], fixed_now())
    ));
    let mut long = job(5);
    long.title = "Quarterly planning review with the whole extended team".into();
    assert_eq!(
        status_lines(&tray_menu(
            &idle(),
            &settings,
            Some(&long),
            &[],
            &[],
            &[],
            fixed_now()
        )),
        ["Transcribing “Quarterly planning review with the…”… 5%"]
    );
}

#[test]
fn each_unreviewed_recording_has_its_own_tray_action() {
    let newer = TrayReview {
        recording_id: "rec-10".into(),
        title: "Planning".into(),
        duration_ms: 32 * 60_000,
    };
    let older = TrayReview {
        recording_id: "rec-9".into(),
        title: "Design Review".into(),
        duration_ms: 5 * 60_000,
    };
    let menu = tray_menu(
        &idle(),
        &rec_on(),
        Some(&job(40)),
        &[newer, older.clone()],
        &[],
        &[],
        fixed_now(),
    );
    let mut expected = vec![
        "Start Recording",
        "---",
        "[Transcribing “Design Review”… 40%]",
        "Review “Planning” · 32 min",
        "Review “Design Review” · 5 min",
    ];
    expected.extend(FOOTER);
    assert_eq!(labels(&menu), expected);

    let remaining = tray_menu(&idle(), &rec_on(), None, &[older], &[], &[], fixed_now());
    let MenuItemModel::Action { command, .. } = &menu[4] else {
        panic!("expected a review action");
    };
    assert_eq!(&remaining[2], &menu[4]);
    assert_eq!(
        TrayCommand::from_id(command.id().as_ref()),
        Some(TrayCommand::Review("rec-9".into())),
    );
    assert_eq!(TrayCommand::from_id("recording-tray-review-"), None);
}

#[test]
fn queued_audio_has_a_wait_reason_and_a_recording_specific_transcribe_action() {
    use crate::db::recordings::TrayWaitingRecording;

    let queue = TrayTranscriptionQueue {
        recordings: vec![
            TrayWaitingRecording {
                recording_id: "first".into(),
                title: "Planning".into(),
                duration_ms: 4 * 60_000,
            },
            TrayWaitingRecording {
                recording_id: "second".into(),
                title: "Planning".into(),
                duration_ms: 27 * 60_000,
            },
        ],
        wait_reason: Some("Waiting for available memory"),
    };
    let menu = super::tray_menu(&idle(), &rec_on(), None, &queue, &[], &[], &[], fixed_now());
    assert_eq!(status_lines(&menu), ["Waiting for available memory"]);
    // Two recordings of one meeting are told apart by their length.
    for ((row, menu_index), label) in queue.recordings.iter().zip([3, 4]).zip([
        "Transcribe Now · “Planning” · 4 min",
        "Transcribe Now · “Planning” · 27 min",
    ]) {
        let command = TrayCommand::Transcribe(row.recording_id.clone());
        assert_eq!(menu[menu_index], action(command.clone(), label));
        assert_eq!(TrayCommand::from_id(command.id().as_ref()), Some(command));
    }
    assert_eq!(TrayCommand::from_id("recording-tray-transcribe-"), None);
}

#[test]
fn saved_lengths_round_to_whole_minutes_and_never_show_zero() {
    assert_eq!(format_minutes(0), "1 min");
    assert_eq!(format_minutes(-5), "1 min");
    assert_eq!(format_minutes(89_999), "1 min");
    assert_eq!(format_minutes(90_000), "2 min");
    assert_eq!(format_minutes(75 * 60_000), "75 min");
}

#[test]
fn an_offer_and_silence_nudge_render_when_enabled() {
    let settings = RecordingSettings {
        record_meetings: true,
        offer_to_record: true,
        ..Default::default()
    };
    let offer = TrayOffer {
        event_ref: None,
        title: "Zoom Call".into(),
        attendees: Vec::new(),
        badged: true,
        join_url: None,
    };
    let offered = tray_menu(
        &idle(),
        &settings,
        None,
        &[],
        std::slice::from_ref(&offer),
        &[],
        fixed_now(),
    );
    assert_eq!(
        offered[0],
        MenuItemModel::Action {
            command: TrayCommand::RecordOffer(0),
            label: "Record “Zoom Call”".into(),
        }
    );
    assert_eq!(
        offered[1],
        MenuItemModel::Action {
            command: TrayCommand::Start,
            label: "Start Recording".into(),
        }
    );

    let overlapping = vec![
        TrayOffer {
            event_ref: None,
            title: "Weekly Sync".into(),
            attendees: Vec::new(),
            badged: false,
            join_url: None,
        },
        TrayOffer {
            event_ref: None,
            title: "Design Review".into(),
            attendees: Vec::new(),
            badged: false,
            join_url: None,
        },
    ];
    let multi = tray_menu(
        &idle(),
        &settings,
        None,
        &[],
        &overlapping,
        &[],
        fixed_now(),
    );
    assert_eq!(
        multi[0],
        MenuItemModel::Action {
            command: TrayCommand::RecordOffer(0),
            label: "Record “Weekly Sync”".into(),
        }
    );
    assert_eq!(
        multi[1],
        MenuItemModel::Action {
            command: TrayCommand::RecordOffer(1),
            label: "Record “Design Review”".into(),
        }
    );
    assert_eq!(
        multi[2],
        MenuItemModel::Action {
            command: TrayCommand::Start,
            label: "Start Recording".into(),
        }
    );

    let disabled = RecordingSettings {
        record_meetings: true,
        offer_to_record: false,
        ..Default::default()
    };
    let suppressed = tray_menu(
        &idle(),
        &disabled,
        None,
        &[],
        std::slice::from_ref(&offer),
        &[],
        fixed_now(),
    );
    assert_eq!(labels(&suppressed)[0], "Start Recording");

    let mut live = recording(RecordingPhase::Recording, TrackRunState::Active);
    live.still_recording_nudge = true;
    let nudged = tray_menu(&live, &settings, None, &[], &[], &[], fixed_now());
    assert_eq!(
        status_lines(&nudged),
        [
            "Recording “Weekly Sync” · 12:34",
            "Mic: Silent · System: Silent",
            "Still recording — Stop?"
        ]
    );
}

#[test]
fn a_transcription_keeps_the_icon_shown_and_has_its_own_icon() {
    let off = RecordingSettings::default();
    assert!(
        tray_visible(&off, &idle(), true, false, true),
        "turned off mid-transcription"
    );
    assert!(!tray_visible(&off, &idle(), true, false, false));
    assert_eq!(icon_kind(&idle(), true, true), TrayIconKind::Transcribing);
    let live = recording(RecordingPhase::Recording, TrackRunState::Active);
    assert_eq!(
        icon_kind(&live, true, true),
        TrayIconKind::Recording,
        "recording wins"
    );
    let idle_icon = icon_rgba(TrayIconKind::Idle);
    let badged_icon = icon_rgba(TrayIconKind::IdleBadged);
    let rec_icon = icon_rgba(TrayIconKind::Recording);
    let transcribing_icon = icon_rgba(TrayIconKind::Transcribing);
    for variant in [&idle_icon, &badged_icon, &rec_icon, &transcribing_icon] {
        assert_eq!(variant.len(), (ICON_PIXELS * ICON_PIXELS * 4) as usize);
        assert!(variant
            .chunks_exact(4)
            .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));
    }
    assert_ne!(idle_icon, badged_icon);
    assert_ne!(idle_icon, rec_icon);
    assert_ne!(idle_icon, transcribing_icon);
    assert_ne!(badged_icon, rec_icon);
    assert_ne!(badged_icon, transcribing_icon);
    assert_ne!(rec_icon, transcribing_icon);

    let alpha_at = |bytes: &[u8], x: u32, y: u32| bytes[((y * ICON_PIXELS + x) * 4 + 3) as usize];
    // Transparent corners and no outer circle ring at top center.
    assert_eq!(alpha_at(&idle_icon, 1, 1), 0);
    assert_eq!(alpha_at(&idle_icon, 18, 5), 0);
    // Three stacked wavy strands: top crest, middle crossing, bottom trough.
    assert_eq!(alpha_at(&idle_icon, 11, 6), 255);
    assert_eq!(alpha_at(&idle_icon, 18, 18), 255);
    assert_eq!(alpha_at(&idle_icon, 25, 29), 255);
    // Offer badge dot + cutout halo.
    assert_eq!(alpha_at(&badged_icon, 29, 7), 255);
    assert_eq!(alpha_at(&badged_icon, 24, 7), 0);
    // Recording dot + cutout halo.
    assert_eq!(alpha_at(&rec_icon, 28, 28), 255);
    assert_eq!(alpha_at(&rec_icon, 22, 28), 0);
    // Transcribing three bottom progress dots.
    assert_eq!(alpha_at(&transcribing_icon, 11, 30), 255);
    assert_eq!(alpha_at(&transcribing_icon, 18, 30), 255);
    assert_eq!(alpha_at(&transcribing_icon, 25, 30), 255);
}

#[test]
fn closing_the_window_hides_it_while_recording_is_on_or_running() {
    assert_eq!(
        close_action(false, false, false),
        CloseAction::ExitHandshake
    );
    assert_eq!(close_action(false, true, false), CloseAction::Hide);
    assert_eq!(close_action(false, false, true), CloseAction::Hide);
    assert_eq!(close_action(false, true, true), CloseAction::Hide);
    for hide in [false, true] {
        for active in [false, true] {
            assert_eq!(close_action(true, hide, active), CloseAction::Close);
        }
    }
}

#[test]
fn quitting_while_recording_asks_first() {
    assert_eq!(exit_action(false, false), ExitAction::ExitHandshake);
    assert_eq!(exit_action(false, true), ExitAction::ConfirmRecordingQuit);
    assert_eq!(exit_action(true, true), ExitAction::Exit);
    assert_eq!(exit_action(true, false), ExitAction::Exit);
}

#[test]
fn upcoming_meetings_render_with_join_or_open_commands_and_tomorrow_heading() {
    let now = fixed_now();
    let meetings = vec![
        meeting_at(
            "m1",
            "Weekly Sync",
            "2026-11-27T09:45:00-05:00",
            "2026-11-27T10:15:00-05:00",
            Some("https://meet.google.com/aaa-bbbb-ccc"),
            Some("Google Meet"),
            false,
        ),
        meeting_at(
            "m2",
            "Design Review",
            "2026-11-27T14:00:00-05:00",
            "2026-11-27T14:30:00-05:00",
            Some("https://call.example.com/123"),
            None,
            false,
        ),
        meeting_at(
            "m3",
            "Coffee Chat",
            "2026-11-27T15:30:00-05:00",
            "2026-11-27T16:00:00-05:00",
            None,
            None,
            false,
        ),
    ];

    // Recording off: only upcoming meetings + footer appear.
    let rec_off = RecordingSettings::default();
    let menu_off = tray_menu(&idle(), &rec_off, None, &[], &[], &meetings, now);
    assert_eq!(
        labels(&menu_off),
        [
            "[Upcoming Today]",
            "Now · Weekly Sync · Join Google Meet",
            "2:00 PM · Design Review · Join",
            "3:30 PM · Coffee Chat",
            "---",
            "Open ThreeStrands",
            "Settings…",
            "Quit ThreeStrands",
        ]
    );
    assert_eq!(
        menu_off[1],
        MenuItemModel::Action {
            command: TrayCommand::JoinMeeting(0),
            label: "Now · Weekly Sync · Join Google Meet".into(),
        }
    );
    assert_eq!(
        menu_off[3],
        MenuItemModel::Action {
            command: TrayCommand::OpenMeeting(2),
            label: "3:30 PM · Coffee Chat".into(),
        }
    );

    // Recording on + offer: upcoming section followed by recording section.
    let offer = TrayOffer {
        event_ref: None,
        title: "Weekly Sync".into(),
        attendees: Vec::new(),
        badged: false,
        join_url: None,
    };
    let menu_on = tray_menu(
        &idle(),
        &rec_on(),
        None,
        &[],
        std::slice::from_ref(&offer),
        &meetings,
        now,
    );
    assert_eq!(
        labels(&menu_on),
        [
            "[Upcoming Today]",
            "Now · Weekly Sync · Join Google Meet",
            "Join & Record “Weekly Sync”",
            "2:00 PM · Design Review · Join",
            "3:30 PM · Coffee Chat",
            "---",
            "Record “Weekly Sync”",
            "Start Recording",
            "---",
            "Open ThreeStrands",
            "Settings…",
            "Quit ThreeStrands",
        ]
    );
    assert_eq!(
        menu_on[2],
        MenuItemModel::Action {
            command: TrayCommand::JoinAndRecordMeeting(0),
            label: "Join & Record “Weekly Sync”".into(),
        }
    );

    // Tomorrow fallback uses Tomorrow heading.
    let tomorrow_only = vec![meeting_at(
        "t1",
        "Tomorrow Kickoff",
        "2026-11-28T09:00:00-05:00",
        "2026-11-28T09:30:00-05:00",
        Some("https://zoom.us/j/123"),
        Some("Zoom"),
        true,
    )];
    let menu_tmr = tray_menu(&idle(), &rec_off, None, &[], &[], &tomorrow_only, now);
    assert_eq!(
        labels(&menu_tmr),
        [
            "[Tomorrow]",
            "9:00 AM · Tomorrow Kickoff · Join Zoom",
            "---",
            "Open ThreeStrands",
            "Settings…",
            "Quit ThreeStrands",
        ]
    );
}

#[test]
fn join_and_record_appears_only_for_imminent_linked_meetings_while_idle() {
    let now = fixed_now();
    let link = Some("https://zoom.us/j/123456");
    let soon = meeting_at(
        "soon",
        "Soon Sync",
        "2026-11-27T10:05:00-05:00",
        "2026-11-27T11:00:00-05:00",
        link,
        Some("Zoom"),
        false,
    );
    let at_boundary = meeting_at(
        "boundary",
        "Boundary Sync",
        "2026-11-27T10:10:00-05:00",
        "2026-11-27T11:00:00-05:00",
        link,
        Some("Zoom"),
        false,
    );
    let just_outside = meeting_at(
        "outside",
        "Outside Sync",
        "2026-11-27T10:10:01-05:00",
        "2026-11-27T11:00:00-05:00",
        link,
        Some("Zoom"),
        false,
    );
    let live_linked = meeting_at(
        "live",
        "Live Sync",
        "2026-11-27T09:45:00-05:00",
        "2026-11-27T10:30:00-05:00",
        link,
        Some("Zoom"),
        false,
    );
    let live_plain = meeting_at(
        "plain",
        "Plain Sync",
        "2026-11-27T09:45:00-05:00",
        "2026-11-27T10:30:00-05:00",
        None,
        None,
        false,
    );
    let finished = meeting_at(
        "done",
        "Done Sync",
        "2026-11-27T09:00:00-05:00",
        "2026-11-27T10:00:00-05:00",
        link,
        Some("Zoom"),
        false,
    );
    let tomorrow = meeting_at(
        "tmr",
        "Tomorrow Sync",
        "2026-11-28T09:00:00-05:00",
        "2026-11-28T09:30:00-05:00",
        link,
        Some("Zoom"),
        true,
    );
    let has_join_and_record = |menu: &[MenuItemModel]| {
        labels(menu)
            .iter()
            .any(|label| label.starts_with("Join & Record"))
    };

    // Under way or starting within the offer window (inclusive), with a
    // link, while recording is on and nothing is recording: the item sits
    // directly below the meeting's row.
    for meeting in [&soon, &at_boundary, &live_linked] {
        let menu = tray_menu(
            &idle(),
            &rec_on(),
            None,
            &[],
            &[],
            std::slice::from_ref(meeting),
            now,
        );
        assert!(has_join_and_record(&menu), "{}", meeting.title);
        assert_eq!(
            menu[2],
            MenuItemModel::Action {
                command: TrayCommand::JoinAndRecordMeeting(0),
                label: format!("Join & Record “{}”", meeting.title),
            },
            "{}",
            meeting.title
        );
    }

    // Outside the window, without a link, already finished, or tomorrow:
    // no Join & Record item.
    for meeting in [&just_outside, &live_plain, &finished, &tomorrow] {
        let menu = tray_menu(
            &idle(),
            &rec_on(),
            None,
            &[],
            &[],
            std::slice::from_ref(meeting),
            now,
        );
        assert!(!has_join_and_record(&menu), "{}", meeting.title);
    }

    // Meeting Recording off, or something already recording or paused:
    // no Join & Record item even for a live linked meeting.
    let rec_off = RecordingSettings::default();
    assert!(!has_join_and_record(&tray_menu(
        &idle(),
        &rec_off,
        None,
        &[],
        &[],
        std::slice::from_ref(&live_linked),
        now,
    )));
    for state in [RecordingPhase::Recording, RecordingPhase::Paused] {
        let status = recording(state, TrackRunState::Active);
        assert!(
            !has_join_and_record(&tray_menu(
                &status,
                &rec_on(),
                None,
                &[],
                &[],
                std::slice::from_ref(&live_linked),
                now,
            )),
            "{state:?}"
        );
    }
}

#[test]
fn tray_title_formats_countdown_and_respects_window_and_mode() {
    let now = fixed_now();
    let active = vec![meeting_at(
        "m1",
        "Weekly Sync",
        "2026-11-27T09:42:00-05:00",
        "2026-11-27T10:18:00-05:00",
        None,
        None,
        false,
    )];
    let soon = vec![meeting_at(
        "m2",
        "Quarterly Planning Discussion With Team",
        "2026-11-27T10:12:00-05:00",
        "2026-11-27T11:00:00-05:00",
        None,
        None,
        false,
    )];
    let in_90 = vec![meeting_at(
        "m3",
        "Design Review",
        "2026-11-27T11:30:00-05:00",
        "2026-11-27T12:00:00-05:00",
        None,
        None,
        false,
    )];
    let far = vec![meeting_at(
        "m4",
        "Afternoon Sync",
        "2026-11-27T12:01:00-05:00",
        "2026-11-27T12:30:00-05:00",
        None,
        None,
        false,
    )];

    let defaults = RecordingSettings::default();
    assert_eq!(
        tray_title(&idle(), &defaults, None, &active, now).as_deref(),
        Some("Weekly Sync · 18m left")
    );
    assert_eq!(
        tray_title(&idle(), &defaults, None, &soon, now).as_deref(),
        Some("Quarterly Planning… · in 12m")
    );
    assert_eq!(
        tray_title(&idle(), &defaults, None, &in_90, now).as_deref(),
        Some("Design Review · in 1h 30m")
    );
    assert_eq!(tray_title(&idle(), &defaults, None, &far, now), None);

    let time_only = RecordingSettings {
        tray_next_meeting_title: TrayNextMeetingTitle::TimeOnly,
        ..Default::default()
    };
    assert_eq!(
        tray_title(&idle(), &time_only, None, &soon, now).as_deref(),
        Some("in 12m")
    );
    assert_eq!(
        tray_title(&idle(), &time_only, None, &active, now).as_deref(),
        Some("18m left")
    );

    let off = RecordingSettings {
        tray_next_meeting_title: TrayNextMeetingTitle::Off,
        ..Default::default()
    };
    assert_eq!(tray_title(&idle(), &off, None, &active, now), None);

    // Active recording with only the current active meeting shows only elapsed time.
    let live = recording(RecordingPhase::Recording, TrackRunState::Active);
    assert_eq!(
        tray_title(&live, &defaults, None, &active, now).as_deref(),
        Some("12:34")
    );
    assert_eq!(
        tray_title(&live, &off, None, &active, now).as_deref(),
        Some("12:34")
    );
    let tray_hidden_meetings = RecordingSettings {
        show_upcoming_meetings_in_tray: false,
        ..Default::default()
    };
    assert_eq!(
        tray_title(&live, &tray_hidden_meetings, None, &active, now).as_deref(),
        Some("12:34")
    );

    // Active recording + upcoming next meeting within window shows countdown alongside timer.
    let active_and_soon = vec![active[0].clone(), soon[0].clone()];
    assert_eq!(
        tray_title(&live, &defaults, None, &active_and_soon, now).as_deref(),
        Some("12:34 · Next: Quarterly… in 12m")
    );
    assert_eq!(
        tray_title(&live, &time_only, None, &active_and_soon, now).as_deref(),
        Some("12:34 · Next in 12m")
    );
    assert_eq!(
        tray_title(&live, &off, None, &active_and_soon, now).as_deref(),
        Some("12:34")
    );
    assert_eq!(
        tray_title(&live, &tray_hidden_meetings, None, &active_and_soon, now).as_deref(),
        Some("12:34")
    );

    // While recording, the next meeting appears only once it starts within
    // the wrap-up window, even though idle shows it up to two hours ahead.
    let starting_at = |start: &str| {
        vec![
            active[0].clone(),
            meeting_at(
                "m5",
                "Design Review",
                start,
                "2026-11-27T11:00:00-05:00",
                None,
                None,
                false,
            ),
        ]
    };
    assert_eq!(
        tray_title(
            &live,
            &defaults,
            None,
            &starting_at("2026-11-27T10:14:00-05:00"),
            now
        )
        .as_deref(),
        Some("12:34 · Next: Design Review in 14m")
    );
    assert_eq!(
        tray_title(
            &live,
            &defaults,
            None,
            &starting_at("2026-11-27T10:15:00-05:00"),
            now
        )
        .as_deref(),
        Some("12:34 · Next: Design Review in 15m")
    );
    assert_eq!(
        tray_title(
            &live,
            &defaults,
            None,
            &starting_at("2026-11-27T10:15:01-05:00"),
            now
        )
        .as_deref(),
        Some("12:34")
    );
    assert_eq!(
        tray_title(
            &live,
            &time_only,
            None,
            &starting_at("2026-11-27T10:15:01-05:00"),
            now
        )
        .as_deref(),
        Some("12:34")
    );
    let active_and_later = vec![active[0].clone(), in_90[0].clone()];
    assert_eq!(
        tray_title(&live, &defaults, None, &active_and_later, now).as_deref(),
        Some("12:34")
    );
    assert_eq!(
        tray_title(
            &recording(RecordingPhase::Paused, TrackRunState::Active),
            &defaults,
            None,
            &active_and_later,
            now
        )
        .as_deref(),
        Some("Paused · 12:34")
    );
    assert_eq!(
        tray_title(&idle(), &defaults, None, &in_90, now).as_deref(),
        Some("Design Review · in 1h 30m")
    );

    // Still recording nudge takes precedence over next meeting during active recording.
    let mut live_nudged = live.clone();
    live_nudged.still_recording_nudge = true;
    assert_eq!(
        tray_title(&live_nudged, &defaults, None, &active_and_soon, now).as_deref(),
        Some("12:34 · Stop?")
    );

    // Paused shows next meeting too, and suppresses Stop?.
    let mut paused = recording(RecordingPhase::Paused, TrackRunState::Active);
    paused.still_recording_nudge = true;
    assert_eq!(
        tray_title(&paused, &defaults, None, &active, now).as_deref(),
        Some("Paused · 12:34")
    );
    assert_eq!(
        tray_title(&paused, &defaults, None, &active_and_soon, now).as_deref(),
        Some("Paused · 12:34 · Next: Quarterly… in 12m")
    );

    // Post-stop transcription skips the meeting just recorded (if stopped early) and shows the next one.
    let transcribing_active = TrayTranscription {
        title: "Weekly Sync".into(),
        percent: 40,
        event_ref: Some(active[0].event_ref.clone()),
    };
    assert_eq!(
        tray_title(
            &idle(),
            &defaults,
            Some(&transcribing_active),
            &active_and_soon,
            now
        )
        .as_deref(),
        Some("Quarterly Planning… · in 12m")
    );
    assert_eq!(
        tray_title(&idle(), &defaults, Some(&transcribing_active), &active, now),
        None
    );
}

#[test]
fn event_payloads_use_the_contract_shape() {
    assert_eq!(
        serde_json::to_value(TrayCommandEvent {
            command: TrayRequest::OpenSettings,
            recording_id: None,
            start_request: None,
            meeting_event: None,
        })
        .unwrap(),
        serde_json::json!({ "command": "openSettings" })
    );
    assert_eq!(
        serde_json::to_value(TrayCommandEvent {
            command: TrayRequest::Start,
            recording_id: None,
            start_request: None,
            meeting_event: None,
        })
        .unwrap(),
        serde_json::json!({ "command": "start" })
    );
    assert_eq!(
        serde_json::to_value(TrayCommandEvent {
            command: TrayRequest::StartOffer,
            recording_id: None,
            start_request: Some(TrayStartRequest {
                event_ref: None,
                title: "Zoom Call".into(),
                attendees: Vec::new(),
            }),
            meeting_event: None,
        })
        .unwrap(),
        serde_json::json!({
            "command": "startOffer",
            "startRequest": { "eventRef": null, "title": "Zoom Call", "attendees": [] }
        })
    );
    assert_eq!(
        serde_json::to_value(TrayCommandEvent {
            command: TrayRequest::Review,
            recording_id: Some("r1".into()),
            start_request: None,
            meeting_event: None,
        })
        .unwrap(),
        serde_json::json!({ "command": "review", "recordingId": "r1" })
    );
    assert_eq!(
        serde_json::to_value(RecordingsChanged {
            recording_id: "r1".into()
        })
        .unwrap(),
        serde_json::json!({ "recordingId": "r1" })
    );
    assert_eq!(
        serde_json::to_value(TranscriptionProgress {
            recording_id: "r1".into(),
            percent: 40
        })
        .unwrap(),
        serde_json::json!({ "recordingId": "r1", "percent": 40 })
    );
}
