//! Shared recording/transcript service helpers (bead
//! `threestrands-4xt.4`). The transcript read is pure database work, so
//! headless MCP sessions (no recording runtime, no Tauri app) can read a
//! transcript exactly like the desktop runtime does.

use crate::ai::{
    AiProvider, MeetingRecapRequest, Reasoning, RecapTimeRange, RecapTranscriptSegment,
};
use crate::db::recordings::{MeetingRecording, RecordingState};
use crate::db::Database;
use crate::recording::capture::Track;
use crate::recording::runtime::{RecordingTranscript, RecordingTranscriptLine, TranscriptSpeaker};
use crate::{AppError, AppResult};

/// A transcribed recording's transcript, in time order, without the
/// lines dropped as echo. Pure-DB: works headlessly even when no
/// recording runtime exists.
pub fn recording_transcript(database: &Database, id: &str) -> Result<RecordingTranscript, String> {
    let recording = database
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
    let lines = database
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

/// Options for a meeting recap, grouped under one command argument. Every
/// field defaults, so an omitted or partial `options` object is accepted.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecapOptions {
    pub include_my_notes: bool,
    pub range: Option<RecapTimeRange>,
    pub summary_instructions: Option<String>,
}

/// The recap prompt context assembled from the database for one recording.
/// Every read fails closed: a failed read is an error, never an empty or
/// fallback value, so a recap is never built on silently lost context.
#[derive(Debug, Clone)]
pub struct RecapContext {
    pub speaker_labels: bool,
    pub segments: Vec<RecapTranscriptSegment>,
    pub attendees: Vec<String>,
    pub own_addresses: Vec<String>,
    pub own_names: Vec<String>,
    pub user_notes: Option<String>,
    /// Whether any occurrence note is marked exclude-from-AI. Only read
    /// when `include_notes` asked for the notes; the review context passes
    /// true to learn it alongside the notes themselves.
    pub notes_excluded_from_ai: bool,
}

/// Loads the shared recap context for `recording`: transcript segments,
/// attendees (the recording's own, merged case-insensitively with the
/// linked event's), the user's own addresses and names, and optionally the
/// occurrence's non-excluded notes. Segment IDs are assigned over every
/// non-echo row before any range filtering, so an ID stays stable across
/// ranges. A reference that is not a valid event occurrence skips only the
/// event-attendee enrichment; every database error propagates.
pub fn load_recap_context(
    database: &Database,
    recording: &MeetingRecording,
    range: Option<RecapTimeRange>,
    include_notes: bool,
) -> AppResult<RecapContext> {
    let speaker_labels = recording
        .tracks
        .iter()
        .any(|track| track.track == Track::System && track.first_frame_offset_ms.is_some());
    let rows = database.transcript_rows(&recording.id)?;
    let segments = rows
        .into_iter()
        .filter(|row| !row.dropped_as_echo)
        .enumerate()
        .filter_map(|(index, row)| {
            let start_ms = row.start_ms.max(0) as u64;
            let end_ms = row.end_ms.max(row.start_ms).max(0) as u64;
            if let Some(r) = range {
                if start_ms < r.start_ms || start_ms > r.end_ms {
                    return None;
                }
            }
            let speaker = if speaker_labels {
                Some(match row.track {
                    Track::Mic => TranscriptSpeaker::You,
                    Track::System => TranscriptSpeaker::Others,
                })
            } else {
                None
            };
            let speaker_tag = if speaker_labels && row.track == Track::System {
                row.speaker_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            Some(RecapTranscriptSegment {
                id: index + 1,
                speaker,
                speaker_tag,
                start_ms,
                end_ms,
                text: row.text,
            })
        })
        .collect();
    let mut attendees = database.recording_attendees(&recording.id)?;
    if let Some(reference) = recording.event_ref.as_ref() {
        if reference.kind == "event" && reference.validate() {
            let ctx = database.meeting_context(reference, None, chrono::Utc::now())?;
            if let Some(event) = ctx.event {
                for attendee in event.attendees {
                    if !attendees.iter().any(|a| a.eq_ignore_ascii_case(&attendee)) {
                        attendees.push(attendee);
                    }
                }
            }
        }
    }
    let own_addresses = database.recap_own_addresses()?;
    let accounts = database.list_accounts()?;
    let own_names: Vec<String> = accounts
        .iter()
        .filter_map(|account| account.display_name.clone())
        .collect();
    let (user_notes, notes_excluded_from_ai) = match recording.event_ref.as_ref() {
        Some(reference) if include_notes => {
            let (notes, excluded) = database.occurrence_notes_for_recap(reference)?;
            (notes, excluded)
        }
        _ => (None, false),
    };
    Ok(RecapContext {
        speaker_labels,
        segments,
        attendees,
        own_addresses,
        own_names,
        user_notes,
        notes_excluded_from_ai,
    })
}

/// Builds the meeting-recap request for a transcribed recording, failing
/// closed on every context read (see [`load_recap_context`]).
pub fn build_meeting_recap_request(
    database: &Database,
    id: &str,
    options: &RecapOptions,
    provider: AiProvider,
    model: String,
    endpoint: Option<String>,
    reasoning: Option<Reasoning>,
) -> AppResult<MeetingRecapRequest> {
    let recording = database
        .recording(id)?
        .ok_or_else(|| AppError::from("This recording no longer exists."))?;
    if recording.state != RecordingState::Transcribed {
        return Err(AppError::from(
            "This recording hasn't been transcribed yet.",
        ));
    }
    let ctx = load_recap_context(
        database,
        &recording,
        options.range,
        options.include_my_notes,
    )?;
    if ctx.segments.is_empty() {
        return Err(AppError::from(
            "There are no transcript segments in that range to summarize.",
        ));
    }
    Ok(MeetingRecapRequest {
        provider,
        model,
        endpoint,
        reasoning: reasoning.unwrap_or_default(),
        title: recording.title,
        started_at: recording.started_at,
        duration_ms: recording.duration_ms.max(0) as u64,
        speaker_labels: ctx.speaker_labels,
        attendees: ctx.attendees,
        own_addresses: ctx.own_addresses,
        own_names: ctx.own_names,
        segments: ctx.segments,
        user_notes: ctx.user_notes,
        summary_instructions: options.summary_instructions.clone(),
        range: options.range,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::recordings::{NewRecording, TrackState, TranscriptRow};
    use crate::db::DatabaseError;
    use crate::models::ScheduleEvent;
    use crate::note_entities::NoteReference;
    use crate::provider::SendingIdentity;

    const ME: &str = "me@example.com";

    fn occurrence(id: &str) -> NoteReference {
        NoteReference {
            version: 1,
            kind: "event".into(),
            id: id.into(),
            account: Some(ME.into()),
            calendar: Some("work".into()),
            note: None,
            contact: None,
            series: None,
        }
    }

    fn schedule_event(id: &str, attendees: &[&str]) -> ScheduleEvent {
        serde_json::from_value(serde_json::json!({
            "id": id, "seriesId": null, "accountId": ME, "calendarId": "work",
            "title": "Sync", "start": "2026-11-16T15:00:00Z",
            "end": "2026-11-16T16:00:00Z", "allDay": false,
            "attendees": attendees, "attendeeResponses": {},
            "canRespond": false, "canEdit": true
        }))
        .unwrap()
    }

    fn row(
        track: Track,
        start_ms: i64,
        end_ms: i64,
        text: &str,
        echo: bool,
        label: Option<&str>,
    ) -> TranscriptRow {
        TranscriptRow {
            track,
            start_ms,
            end_ms,
            text: text.into(),
            rms: None,
            dropped_as_echo: echo,
            speaker_label: label.map(str::to_string),
        }
    }

    fn one_row() -> Vec<TranscriptRow> {
        vec![row(Track::Mic, 0, 1000, "Hello.", false, None)]
    }

    fn seed(
        database: &Database,
        id: &str,
        event_ref: Option<&NoteReference>,
        attendees: &[String],
        rows: &[TranscriptRow],
        system_first_ms: Option<i64>,
    ) {
        database
            .create_recording(&NewRecording {
                id,
                event_ref,
                title: "Weekly Sync",
                attendees,
                started_at: "2026-11-16T09:30:00Z",
                audio_dir: "/tmp/audio",
                tracks: &[
                    (Track::Mic, TrackState::Active),
                    (Track::System, TrackState::Active),
                ],
            })
            .unwrap();
        database
            .save_transcript(id, rows, "test-engine", "test-model", system_first_ms)
            .unwrap();
    }

    fn build(
        database: &Database,
        id: &str,
        options: &RecapOptions,
    ) -> AppResult<MeetingRecapRequest> {
        build_meeting_recap_request(
            database,
            id,
            options,
            AiProvider::OpenAi,
            "gpt-4o".into(),
            None,
            None,
        )
    }

    fn error_text<T>(result: AppResult<T>) -> String {
        match result {
            Ok(_) => panic!("expected an error"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn missing_recording_reports_the_exact_message() {
        let database = Database::open_memory();
        assert_eq!(
            error_text(build(&database, "missing", &RecapOptions::default())),
            "This recording no longer exists."
        );
    }

    #[test]
    fn non_transcribed_recording_reports_the_exact_message() {
        let database = Database::open_memory();
        seed(&database, "r1", None, &[], &[], None);
        database
            .set_recording_state("r1", RecordingState::Recorded, None)
            .unwrap();
        assert_eq!(
            error_text(build(&database, "r1", &RecapOptions::default())),
            "This recording hasn't been transcribed yet."
        );
    }

    #[test]
    fn empty_range_reports_the_exact_message() {
        let database = Database::open_memory();
        seed(&database, "r1", None, &[], &one_row(), None);
        let options = RecapOptions {
            range: Some(RecapTimeRange {
                start_ms: 999_000,
                end_ms: 1_000_000,
            }),
            ..Default::default()
        };
        assert_eq!(
            error_text(build(&database, "r1", &options)),
            "There are no transcript segments in that range to summarize."
        );
    }

    #[test]
    fn corrupt_attendees_json_fails_closed_instead_of_dropping_attendees() {
        let database = Database::open_memory();
        seed(
            &database,
            "r1",
            None,
            &["Ann@Example.org".to_string()],
            &one_row(),
            None,
        );
        database
            .with_connection(|c| {
                c.execute(
                    "UPDATE meeting_recordings SET attendees_json='not json' WHERE id='r1'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        match build(&database, "r1", &RecapOptions::default()) {
            Err(AppError::Database(DatabaseError::Corrupt(_))) => {}
            Err(other) => panic!("expected a corrupt-database error, got {other}"),
            Ok(_) => panic!("expected an error, got a request with lost attendees"),
        }
    }

    #[test]
    fn accounts_read_failure_fails_closed_instead_of_falling_back() {
        let database = Database::open_memory();
        seed(&database, "r1", None, &[], &one_row(), None);
        database
            .with_connection(|c| {
                c.execute("DROP TABLE accounts", [])?;
                Ok(())
            })
            .unwrap();
        match build(&database, "r1", &RecapOptions::default()) {
            Err(AppError::Database(_)) => {}
            Err(other) => panic!("expected a database error, got {other}"),
            Ok(_) => panic!("expected an error, got a request without own addresses"),
        }
    }

    #[test]
    fn segment_ids_are_assigned_before_range_filtering_and_echo_rows_are_excluded() {
        let database = Database::open_memory();
        seed(
            &database,
            "r1",
            None,
            &[],
            &[
                row(Track::Mic, 0, 1000, "one", false, Some("Your mic")),
                row(Track::System, 1000, 2000, "echo", true, Some("Speaker 2")),
                row(
                    Track::System,
                    2000,
                    3000,
                    "three",
                    false,
                    Some(" Speaker 2 "),
                ),
                row(Track::Mic, 3000, 4000, "four", false, None),
            ],
            Some(10),
        );
        let full = build(&database, "r1", &RecapOptions::default()).unwrap();
        assert!(full.speaker_labels);
        let ids: Vec<usize> = full.segments.iter().map(|s| s.id).collect();
        assert_eq!(ids, [1, 2, 3], "echo rows get no segment and no ID");
        let texts: Vec<&str> = full.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["one", "three", "four"]);
        let speakers: Vec<Option<TranscriptSpeaker>> =
            full.segments.iter().map(|s| s.speaker).collect();
        assert_eq!(
            speakers,
            [
                Some(TranscriptSpeaker::You),
                Some(TranscriptSpeaker::Others),
                Some(TranscriptSpeaker::You)
            ]
        );
        let tags: Vec<Option<&str>> = full
            .segments
            .iter()
            .map(|s| s.speaker_tag.as_deref())
            .collect();
        assert_eq!(tags, [None, Some("Speaker 2"), None]);

        let ranged = build(
            &database,
            "r1",
            &RecapOptions {
                range: Some(RecapTimeRange {
                    start_ms: 1500,
                    end_ms: 2500,
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ranged.segments.len(), 1);
        assert_eq!(ranged.segments[0].id, 2, "IDs stay stable across ranges");
        assert_eq!(ranged.segments[0].text, "three");
        assert_eq!(ranged.segments[0].speaker_tag.as_deref(), Some("Speaker 2"));
    }

    #[test]
    fn without_speaker_labels_speakers_and_tags_are_hidden_and_times_clamped() {
        let database = Database::open_memory();
        seed(
            &database,
            "r1",
            None,
            &[],
            &[
                row(Track::Mic, -100, 500, "clamped", false, Some("Mic tag")),
                row(
                    Track::System,
                    1000,
                    2000,
                    "remote",
                    false,
                    Some("Speaker 2"),
                ),
            ],
            None,
        );
        let request = build(&database, "r1", &RecapOptions::default()).unwrap();
        assert!(!request.speaker_labels);
        assert_eq!(request.segments[0].start_ms, 0);
        assert_eq!(request.segments[0].end_ms, 500);
        assert!(request
            .segments
            .iter()
            .all(|s| s.speaker.is_none() && s.speaker_tag.is_none()));
    }

    #[test]
    fn event_attendees_merge_without_case_insensitive_duplicates() {
        let database = Database::open_memory();
        database.adopt_account(ME).unwrap();
        database.adopt_calendar_account(ME).unwrap();
        database
            .cache_note_events(
                ME,
                &[],
                "",
                "",
                &[schedule_event(
                    "evt-1",
                    &["ann@example.org", "Carol@Example.org", ME],
                )],
            )
            .unwrap();
        let reference = occurrence("evt-1");
        seed(
            &database,
            "r1",
            Some(&reference),
            &["Ann@Example.org".to_string(), "bob@example.org".to_string()],
            &one_row(),
            None,
        );
        let request = build(&database, "r1", &RecapOptions::default()).unwrap();
        // Event attendees arrive normalized to lowercase from the snapshot;
        // the recording's own spelling wins the case-insensitive dedup.
        assert_eq!(
            request.attendees,
            ["Ann@Example.org", "bob@example.org", "carol@example.org"]
        );
    }

    #[test]
    fn non_event_reference_skips_meeting_context_enrichment() {
        let database = Database::open_memory();
        seed(
            &database,
            "r1",
            None,
            &["Ann@Example.org".to_string()],
            &one_row(),
            None,
        );
        database
            .with_connection(|c| {
                c.execute(
                    "UPDATE meeting_recordings SET event_ref='{\"version\":1,\"kind\":\"note\",\"id\":\"x\"}' WHERE id='r1'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let request = build(&database, "r1", &RecapOptions::default()).unwrap();
        assert_eq!(request.attendees, ["Ann@Example.org"]);
    }

    #[test]
    fn own_addresses_include_calendar_and_sending_identities_and_names() {
        let database = Database::open_memory();
        database.adopt_account(ME).unwrap();
        database
            .set_account_display_name(ME, Some("Me Myself"))
            .unwrap();
        database.adopt_calendar_account("cal@example.com").unwrap();
        database
            .store_gmail_sending_identities(
                ME,
                &[
                    SendingIdentity {
                        address: ME.into(),
                        ..Default::default()
                    },
                    SendingIdentity {
                        address: "work@example.org".into(),
                        display_name: Some("Work".into()),
                        reply_to: None,
                        is_default: true,
                    },
                ],
                1000,
            )
            .unwrap();
        seed(&database, "r1", None, &[], &one_row(), None);
        let request = build(&database, "r1", &RecapOptions::default()).unwrap();
        assert_eq!(
            request.own_addresses,
            ["cal@example.com", "me@example.com", "work@example.org"]
        );
        assert_eq!(request.own_names, ["Me Myself"]);
    }

    #[test]
    fn included_notes_never_contain_exclude_from_ai_notes_and_omission_is_none() {
        let database = Database::open_memory();
        database.adopt_account(ME).unwrap();
        database.adopt_calendar_account(ME).unwrap();
        let reference = occurrence("evt-1");
        let href = reference.href().unwrap();
        database
            .save_daily_note(
                "2026-11-16",
                &format!("- [9:30am]({href}) for Sync\n  - Discuss launch milestones\n"),
            )
            .unwrap()
            .unwrap();
        let secret = database
            .create_note(
                "Private Sync Notes",
                &format!("About [Sync]({href}): TOP_SECRET_SALARY_DATA"),
            )
            .unwrap();
        database.set_note_exclude_from_ai(&secret.id, true).unwrap();
        seed(&database, "r1", Some(&reference), &[], &one_row(), None);

        let included = build(
            &database,
            "r1",
            &RecapOptions {
                include_my_notes: true,
                ..Default::default()
            },
        )
        .unwrap();
        let notes = included.user_notes.expect("non-excluded note is included");
        assert!(notes.contains("Discuss launch milestones"));
        assert!(!notes.contains("TOP_SECRET_SALARY_DATA"));

        let omitted = build(&database, "r1", &RecapOptions::default()).unwrap();
        assert_eq!(omitted.user_notes, None);
    }

    #[test]
    fn recap_options_deserialize_from_camel_case_with_defaults() {
        let options: RecapOptions = serde_json::from_value(serde_json::json!({
            "includeMyNotes": true,
            "range": { "startMs": 1, "endMs": 2 },
            "summaryInstructions": "be brief"
        }))
        .unwrap();
        assert!(options.include_my_notes);
        assert_eq!(
            options.range,
            Some(RecapTimeRange {
                start_ms: 1,
                end_ms: 2
            })
        );
        assert_eq!(options.summary_instructions.as_deref(), Some("be brief"));

        let defaulted: RecapOptions = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!defaulted.include_my_notes);
        assert_eq!(defaulted.range, None);
        assert_eq!(defaulted.summary_instructions, None);
    }

    #[test]
    fn shared_loader_context_matches_the_builder_payload_for_the_review_probe() {
        let database = Database::open_memory();
        database.adopt_account(ME).unwrap();
        database
            .set_account_display_name(ME, Some("Me Myself"))
            .unwrap();
        database.adopt_calendar_account("cal@example.com").unwrap();
        seed(
            &database,
            "r1",
            None,
            &["Ann@Example.org".to_string()],
            &one_row(),
            None,
        );
        let recording = database.recording("r1").unwrap().unwrap();
        let ctx = load_recap_context(&database, &recording, None, true).unwrap();
        let request = build(&database, "r1", &RecapOptions::default()).unwrap();
        assert_eq!(ctx.attendees, request.attendees);
        assert_eq!(ctx.own_addresses, request.own_addresses);
        assert_eq!(ctx.own_names, request.own_names);
        let ctx_bytes: usize = ctx.segments.iter().map(|s| s.text.len()).sum();
        let request_bytes: usize = request.segments.iter().map(|s| s.text.len()).sum();
        assert_eq!(ctx_bytes, request_bytes);
        assert_eq!(ctx.speaker_labels, request.speaker_labels);
    }
}
