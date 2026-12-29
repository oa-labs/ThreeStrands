//! Meeting recordings: one row per recording with its tracks, plus the
//! device-local Meeting Recording settings. Nothing here replicates or enters
//! settings transfer. Transcript lines have their own table,
//! `meeting_recording_segments`; deleting a recording cascades to tracks and
//! transcript lines.

use super::{serialization_error, Database, DatabaseError, DbResult};
use crate::note_entities::NoteReference;
use crate::recording::capture::Track;
use crate::recording::runtime::TranscriptSpeaker;
use crate::recording::settings::RecordingSettings;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingState {
    Recording,
    Interrupted,
    /// Stopped, waiting for transcription.
    Recorded,
    Transcribing,
    Transcribed,
    Failed,
}

impl RecordingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Interrupted => "interrupted",
            Self::Recorded => "recorded",
            Self::Transcribing => "transcribing",
            Self::Transcribed => "transcribed",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> DbResult<Self> {
        Ok(match value {
            "recording" => Self::Recording,
            "interrupted" => Self::Interrupted,
            "recorded" => Self::Recorded,
            "transcribing" => Self::Transcribing,
            "transcribed" => Self::Transcribed,
            "failed" => Self::Failed,
            other => {
                return Err(DatabaseError::corrupt(format!(
                    "Unknown recording state {other}"
                )))
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackState {
    Active,
    Failed,
    Unavailable,
}

impl TrackState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Failed => "failed",
            Self::Unavailable => "unavailable",
        }
    }

    fn parse(value: &str) -> DbResult<Self> {
        Ok(match value {
            "active" => Self::Active,
            "failed" => Self::Failed,
            "unavailable" => Self::Unavailable,
            other => {
                return Err(DatabaseError::corrupt(format!(
                    "Unknown track state {other}"
                )))
            }
        })
    }
}

/// A recording to create, with the starting state of each of its tracks.
pub struct NewRecording<'a> {
    pub id: &'a str,
    pub event_ref: Option<&'a NoteReference>,
    pub title: &'a str,
    pub attendees: &'a [String],
    pub started_at: &'a str,
    pub audio_dir: &'a str,
    pub tracks: &'a [(Track, TrackState)],
}

/// Fields of a track to change; `None` leaves a field as it is.
#[derive(Debug, Default, Clone)]
pub struct TrackPatch {
    pub state: Option<TrackState>,
    pub device_name: Option<String>,
    /// Where the track's first audio sits on the recording's clock.
    pub first_frame_offset_ms: Option<i64>,
    pub is_headphones: Option<bool>,
    pub error: Option<String>,
    /// Clears a previously saved error (a track starting again after an
    /// earlier failure, e.g. on a continued recording).
    pub clear_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingRecordingTrack {
    pub track: Track,
    pub state: TrackState,
    pub device_name: Option<String>,
    pub first_frame_offset_ms: Option<i64>,
    pub is_headphones: Option<bool>,
    pub error: Option<String>,
}

/// A recording as the app lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingRecording {
    pub id: String,
    pub event_ref: Option<NoteReference>,
    pub title: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub duration_ms: i64,
    pub state: RecordingState,
    pub error: Option<String>,
    pub tracks: Vec<MeetingRecordingTrack>,
    /// No audio of this recording exists on disk: deleted (retention or
    /// Delete Audio), or never saved. The database knows only the first;
    /// the recording runtime adds the second.
    pub audio_deleted: bool,
    /// Whole percent while `transcribing`; set by the recording runtime.
    pub transcription_percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcription_wait_reason: Option<&'static str>,
    pub has_recap: bool,
    pub reviewed_operation_id: Option<String>,
    /// The user dismissed this recording's review (Don't Review): it
    /// leaves the tray's Review list and automatic summaries, while the
    /// recording, its audio, and its transcript stay.
    pub review_dismissed: bool,
    /// The newest recording of an occurrence that ended unexpectedly and
    /// can be continued (see [`Database::continuable_recording`]); set by
    /// the recording runtime, which also checks the audio is on disk.
    #[serde(default)]
    pub continuable: bool,
    #[serde(skip)]
    pub audio_dir: String,
}

/// A transcript line to store.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptRow {
    pub track: Track,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub rms: Option<f32>,
    pub dropped_as_echo: bool,
    pub speaker_label: Option<String>,
}

/// A recording's audio, as retention and deletion see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingAudio {
    pub id: String,
    pub state: RecordingState,
    pub audio_dir: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub audio_deleted_at: Option<String>,
}

/// How an event occurrence is keyed: its reference without contact or series.
fn event_target(reference: &NoteReference) -> DbResult<String> {
    if reference.kind != "event" {
        return Err(DatabaseError::invalid(
            "A recording can only belong to an event",
        ));
    }
    reference.target().map_err(DatabaseError::invalid)
}

fn tracks_of(connection: &Connection, id: &str) -> DbResult<Vec<MeetingRecordingTrack>> {
    let mut statement = connection.prepare(
        "SELECT track,state,device_name,first_frame_offset_ms,is_headphones,error
         FROM meeting_recording_tracks WHERE recording_id=?1 ORDER BY track DESC",
    )?;
    let rows = statement.query_map([id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get::<_, Option<i64>>(4)?,
            row.get(5)?,
        ))
    })?;
    let mut tracks = Vec::new();
    for row in rows {
        let (track, state, device_name, first_frame_offset_ms, is_headphones, error) = row?;
        tracks.push(MeetingRecordingTrack {
            track: Track::parse(&track)
                .ok_or_else(|| DatabaseError::corrupt(format!("Unknown track {track}")))?,
            state: TrackState::parse(&state)?,
            device_name,
            first_frame_offset_ms,
            is_headphones: is_headphones.map(|value| value != 0),
            error,
        });
    }
    Ok(tracks)
}

/// Unreviewed transcribed recording ready for the tray's Review action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayReview {
    pub recording_id: String,
    pub title: String,
    /// Audio recorded, pauses excluded; tells apart two of one meeting.
    pub duration_ms: i64,
}

/// Saved recording available for the tray's Transcribe Now action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayWaitingRecording {
    pub recording_id: String,
    pub title: String,
    /// Audio recorded, pauses excluded; tells apart two of one meeting.
    pub duration_ms: i64,
}

const RECORDING_COLUMNS: &str =
    "id,event_ref,title,started_at,ended_at,duration_ms,state,error,audio_deleted_at,audio_dir,recap_json IS NOT NULL,reviewed_operation_id,review_dismissed_at IS NOT NULL";

fn read_recording(connection: &Connection, row: &rusqlite::Row<'_>) -> DbResult<MeetingRecording> {
    let id: String = row.get(0)?;
    let event_ref: Option<String> = row.get(1)?;
    let state: String = row.get(6)?;
    Ok(MeetingRecording {
        event_ref: event_ref
            .map(|json| serde_json::from_str(&json).map_err(serialization_error))
            .transpose()?,
        title: row.get(2)?,
        started_at: row.get(3)?,
        ended_at: row.get(4)?,
        duration_ms: row.get(5)?,
        state: RecordingState::parse(&state)?,
        error: row.get(7)?,
        tracks: tracks_of(connection, &id)?,
        audio_deleted: row.get::<_, Option<String>>(8)?.is_some(),
        transcription_percent: None,
        transcription_wait_reason: None,
        audio_dir: row.get(9)?,
        has_recap: row.get(10)?,
        reviewed_operation_id: row.get(11)?,
        review_dismissed: row.get(12)?,
        continuable: false,
        id,
    })
}

impl Database {
    /// Creates a recording in the `recording` state with its tracks.
    pub fn create_recording(&self, new: &NewRecording<'_>) -> DbResult<()> {
        let (event_json, target) = match new.event_ref {
            Some(reference) => (
                Some(serde_json::to_string(reference).map_err(serialization_error)?),
                Some(event_target(reference)?),
            ),
            None => (None, None),
        };
        let attendees_json = (!new.attendees.is_empty())
            .then(|| serde_json::to_string(new.attendees))
            .transpose()
            .map_err(serialization_error)?;
        self.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO meeting_recordings(id,event_ref,event_target,title,attendees_json,started_at,state,audio_dir)
                 VALUES(?1,?2,?3,?4,?5,?6,'recording',?7)",
                params![new.id, event_json, target, new.title, attendees_json, new.started_at, new.audio_dir],
            )?;
            for (track, state) in new.tracks {
                tx.execute(
                    "INSERT INTO meeting_recording_tracks(recording_id,track,state) VALUES(?1,?2,?3)",
                    params![new.id, track.as_str(), state.as_str()],
                )?;
            }
            Ok(())
        })
    }

    pub fn recording_attendees(&self, id: &str) -> DbResult<Vec<String>> {
        self.with_connection(|c| {
            let json: Option<String> = c
                .query_row(
                    "SELECT attendees_json FROM meeting_recordings WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            match json {
                Some(json) => {
                    serde_json::from_str(&json).map_err(|e| DatabaseError::corrupt(e.to_string()))
                }
                None => Ok(Vec::new()),
            }
        })
    }

    pub fn update_recording_track(
        &self,
        id: &str,
        track: Track,
        patch: &TrackPatch,
    ) -> DbResult<()> {
        self.with_connection(|c| {
            let changed = c.execute(
                "UPDATE meeting_recording_tracks SET
                    state=COALESCE(?3,state),
                    device_name=COALESCE(?4,device_name),
                    first_frame_offset_ms=COALESCE(?5,first_frame_offset_ms),
                    is_headphones=COALESCE(?6,is_headphones),
                    error=CASE WHEN ?8 THEN NULL ELSE COALESCE(?7,error) END
                 WHERE recording_id=?1 AND track=?2",
                params![
                    id,
                    track.as_str(),
                    patch.state.map(TrackState::as_str),
                    patch.device_name,
                    patch.first_frame_offset_ms,
                    patch.is_headphones.map(i64::from),
                    patch.error,
                    i64::from(patch.clear_error)
                ],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording track"));
            }
            Ok(())
        })
    }

    pub fn set_recording_state(
        &self,
        id: &str,
        state: RecordingState,
        error: Option<&str>,
    ) -> DbResult<()> {
        self.with_connection(|c| {
            let changed = c.execute(
                "UPDATE meeting_recordings SET state=?2,error=?3 WHERE id=?1",
                params![id, state.as_str(), error],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording"));
            }
            Ok(())
        })
    }

    /// Ends a recording: when it ended, how long it ran (pauses excluded),
    /// and the state it ends in. An `interrupted` ending stamps
    /// `interrupted_at` with `ended_at`; any other ending clears it, so a
    /// normal stop of a continued recording is no longer continuable.
    pub fn finish_recording(
        &self,
        id: &str,
        ended_at: &str,
        duration_ms: i64,
        state: RecordingState,
        error: Option<&str>,
    ) -> DbResult<()> {
        self.with_connection(|c| {
            let changed = c.execute(
                "UPDATE meeting_recordings SET ended_at=?2,duration_ms=?3,state=?4,error=?5,
                    interrupted_at=CASE WHEN ?4='interrupted' THEN ?2 ELSE NULL END
                 WHERE id=?1",
                params![id, ended_at, duration_ms, state.as_str(), error],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording"));
            }
            Ok(())
        })
    }

    pub fn recording(&self, id: &str) -> DbResult<Option<MeetingRecording>> {
        self.with_connection(|c| {
            c.query_row(
                &format!("SELECT {RECORDING_COLUMNS} FROM meeting_recordings WHERE id=?1"),
                [id],
                |row| Ok(read_recording(c, row)),
            )
            .optional()?
            .transpose()
        })
    }

    /// An event occurrence's recordings, newest first.
    pub fn list_recordings(&self, event: &NoteReference) -> DbResult<Vec<MeetingRecording>> {
        let target = event_target(event)?;
        self.with_connection(|c| {
            let mut statement = c.prepare(&format!(
                "SELECT {RECORDING_COLUMNS} FROM meeting_recordings
                 WHERE event_target=?1 ORDER BY started_at DESC, id DESC"
            ))?;
            let rows = statement.query_map([target], |row| Ok(read_recording(c, row)))?;
            rows.map(|row| row?).collect()
        })
    }

    /// Recent recordings visible to an assistant, newest first: ad-hoc
    /// recordings (no event) always, and event recordings only when the
    /// event's account is in `visible_accounts`. The filter runs in SQL
    /// before `LIMIT`/`OFFSET`, so hidden calendar accounts never distort
    /// pages. An empty `visible_accounts` returns ad-hoc recordings only
    /// and never errors.
    pub fn list_recent_recordings_for_accounts(
        &self,
        visible_accounts: &[String],
        limit: usize,
        offset: usize,
    ) -> DbResult<Vec<MeetingRecording>> {
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(200);
        let offset = i64::try_from(offset).unwrap_or(i64::MAX);
        self.with_connection(|c| {
            if visible_accounts.is_empty() {
                let mut statement = c.prepare(&format!(
                    "SELECT {RECORDING_COLUMNS} FROM meeting_recordings
                     WHERE event_ref IS NULL
                     ORDER BY started_at DESC, id DESC LIMIT ?1 OFFSET ?2"
                ))?;
                let rows = statement
                    .query_map(params![limit, offset], |row| Ok(read_recording(c, row)))?;
                return rows.map(|row| row?).collect();
            }
            let visible_json =
                serde_json::to_string(visible_accounts).map_err(serialization_error)?;
            let mut statement = c.prepare(&format!(
                "SELECT {RECORDING_COLUMNS} FROM meeting_recordings
                 WHERE event_ref IS NULL
                    OR lower(json_extract(event_ref, '$.account'))
                       IN (SELECT lower(value) FROM json_each(?1))
                 ORDER BY started_at DESC, id DESC LIMIT ?2 OFFSET ?3"
            ))?;
            let rows = statement.query_map(params![visible_json, limit, offset], |row| {
                Ok(read_recording(c, row))
            })?;
            rows.map(|row| row?).collect()
        })
    }

    /// The SQL part of "continuable" for an event occurrence: its newest
    /// recording (started_at DESC, id DESC), when that recording has an
    /// event reference, ended unexpectedly (`interrupted_at` set), is not
    /// still recording, has not had its audio deleted, and has no saved
    /// follow-through (`reviewed_operation_id` NULL). Whether the audio
    /// is actually on disk is the runtime's check. The state may be
    /// interrupted, recorded, transcribing, transcribed, or failed: a
    /// short clip is often transcribed at launch before the user presses
    /// Record again, so a transcribed one still qualifies.
    pub fn continuable_recording(
        &self,
        event: &NoteReference,
    ) -> DbResult<Option<MeetingRecording>> {
        let target = event_target(event)?;
        self.with_connection(|c| {
            c.query_row(
                &format!(
                    "SELECT {RECORDING_COLUMNS} FROM meeting_recordings
                     WHERE event_target=?1
                       AND event_ref IS NOT NULL
                       AND interrupted_at IS NOT NULL
                       AND state<>'recording'
                       AND audio_deleted_at IS NULL
                       AND reviewed_operation_id IS NULL
                       AND id=(SELECT id FROM meeting_recordings
                               WHERE event_target=?1
                               ORDER BY started_at DESC, id DESC LIMIT 1)"
                ),
                [target],
                |row| Ok(read_recording(c, row)),
            )
            .optional()?
            .transpose()
        })
    }

    /// Reopens a continuable recording for appending: back to `recording`
    /// with its ending, error, interruption, review dismissal, and
    /// transcription results cleared and its transcript lines deleted, in
    /// one transaction
    /// guarded by the same eligibility as [`Self::continuable_recording`]
    /// for the recording's own event. Keeps the id, started_at,
    /// duration_ms, title, attendees, event reference, audio_dir, and
    /// track rows. The recording's only derived data is its transcript
    /// segments, engine/model, and recap, all cleared here; a saved
    /// follow-through would be overwritten, so eligibility excludes one.
    pub fn reopen_recording(&self, id: &str) -> DbResult<()> {
        self.with_transaction(|tx| {
            let changed = tx.execute(
                "UPDATE meeting_recordings SET state='recording',ended_at=NULL,error=NULL,
                    interrupted_at=NULL,review_dismissed_at=NULL,engine=NULL,model=NULL,recap_json=NULL
                 WHERE id=?1
                   AND event_ref IS NOT NULL
                   AND event_target IS NOT NULL
                   AND interrupted_at IS NOT NULL
                   AND state<>'recording'
                   AND audio_deleted_at IS NULL
                   AND reviewed_operation_id IS NULL
                   AND id=(SELECT id FROM meeting_recordings AS newer
                           WHERE newer.event_target=meeting_recordings.event_target
                           ORDER BY newer.started_at DESC, newer.id DESC LIMIT 1)",
                [id],
            )?;
            if changed == 0 {
                return Err(DatabaseError::invalid("This recording can't be continued."));
            }
            tx.execute(
                "DELETE FROM meeting_recording_segments WHERE recording_id=?1",
                [id],
            )?;
            Ok(())
        })
    }

    /// Notes that the user dismissed this recording's review at `at`
    /// (Don't Review). The recording, its audio, and its transcript stay;
    /// only the tray's Review list, Review Last Recording, and automatic
    /// summaries stop offering it. Continuing an interrupted recording
    /// clears the dismissal (see [`Self::reopen_recording`]).
    pub fn dismiss_recording_review(&self, id: &str, at: &str) -> DbResult<()> {
        self.with_connection(|c| {
            let changed = c.execute(
                "UPDATE meeting_recordings SET review_dismissed_at=?2 WHERE id=?1",
                params![id, at],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording"));
            }
            Ok(())
        })
    }

    /// Deletes a recording; its tracks and segments go with it.
    pub fn delete_recording(&self, id: &str) -> DbResult<bool> {
        self.with_connection(|c| {
            Ok(c.execute("DELETE FROM meeting_recordings WHERE id=?1", [id])? > 0)
        })
    }

    /// Every recording's audio location and age, oldest first.
    pub fn recording_audio(&self) -> DbResult<Vec<RecordingAudio>> {
        self.with_read_connection(|c| {
            let mut statement = c.prepare(
                "SELECT id,state,audio_dir,started_at,ended_at,audio_deleted_at
                 FROM meeting_recordings ORDER BY started_at, id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })?;
            let mut audio = Vec::new();
            for row in rows {
                let (id, state, audio_dir, started_at, ended_at, audio_deleted_at) = row?;
                audio.push(RecordingAudio {
                    id,
                    state: RecordingState::parse(&state)?,
                    audio_dir,
                    started_at,
                    ended_at,
                    audio_deleted_at,
                });
            }
            Ok(audio)
        })
    }

    /// One recording's audio location, if the recording exists.
    pub fn recording_audio_of(&self, id: &str) -> DbResult<Option<RecordingAudio>> {
        Ok(self
            .recording_audio()?
            .into_iter()
            .find(|audio| audio.id == id))
    }

    /// Notes that a recording's audio files were deleted.
    pub fn mark_recording_audio_deleted(&self, id: &str, at: &str) -> DbResult<()> {
        self.with_connection(|c| {
            let changed = c.execute(
                "UPDATE meeting_recordings SET audio_deleted_at=?2 WHERE id=?1",
                params![id, at],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording"));
            }
            Ok(())
        })
    }

    pub fn recording_count(&self) -> DbResult<i64> {
        self.with_connection(|c| {
            Ok(
                c.query_row("SELECT COUNT(*) FROM meeting_recordings", [], |row| {
                    row.get(0)
                })?,
            )
        })
    }

    /// Startup crash recovery: a row still `recording` belongs to a process
    /// that is gone. Returns how many were marked.
    pub fn mark_interrupted_recordings(&self) -> DbResult<usize> {
        self.with_connection(|c| {
            Ok(c.execute(
                "UPDATE meeting_recordings
                 SET state='interrupted', interrupted_at=COALESCE(ended_at, started_at)
                 WHERE state='recording'",
                [],
            )?)
        })
    }

    /// Startup recovery: a transcription can't still be running in a new
    /// process, so its recording waits to be transcribed again. Returns how
    /// many were reset.
    pub fn reset_transcribing_recordings(&self) -> DbResult<usize> {
        self.with_connection(|c| {
            Ok(c.execute(
                "UPDATE meeting_recordings SET state='recorded' WHERE state='transcribing'",
                [],
            )?)
        })
    }

    /// Replaces a recording's transcript in one transaction and marks it
    /// transcribed by `engine` with `model`. `system_first_ms` is where the
    /// system track's audio starts, when it saved any; it fills in a first
    /// frame the track didn't record, so speaker labels follow the audio.
    pub fn save_transcript(
        &self,
        id: &str,
        rows: &[TranscriptRow],
        engine: &str,
        model: &str,
        system_first_ms: Option<i64>,
    ) -> DbResult<()> {
        self.with_transaction(|tx| {
            let changed = tx.execute(
                "UPDATE meeting_recordings SET state='transcribed',error=NULL,engine=?2,model=?3,recap_json=NULL WHERE id=?1",
                params![id, engine, model],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording"));
            }
            tx.execute(
                "DELETE FROM meeting_recording_segments WHERE recording_id=?1",
                [id],
            )?;
            for (seq, row) in rows.iter().enumerate() {
                tx.execute(
                    "INSERT INTO meeting_recording_segments
                        (recording_id,seq,track,start_ms,end_ms,text,rms,dropped_as_echo,speaker_label)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![
                        id,
                        seq as i64,
                        row.track.as_str(),
                        row.start_ms,
                        row.end_ms,
                        row.text,
                        row.rms.map(f64::from),
                        row.dropped_as_echo,
                        row.speaker_label
                    ],
                )?;
            }
            if let Some(first) = system_first_ms {
                tx.execute(
                    "UPDATE meeting_recording_tracks SET first_frame_offset_ms=?2
                     WHERE recording_id=?1 AND track='system' AND first_frame_offset_ms IS NULL",
                    params![id, first],
                )?;
            }
            Ok(())
        })
    }

    /// A recording's transcript lines in order, echo included.
    pub fn transcript_rows(&self, id: &str) -> DbResult<Vec<TranscriptRow>> {
        self.with_connection(|c| {
            let mut statement = c.prepare(
                "SELECT track,start_ms,end_ms,text,rms,dropped_as_echo,speaker_label
                 FROM meeting_recording_segments WHERE recording_id=?1 ORDER BY seq",
            )?;
            let rows = statement.query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get::<_, Option<f64>>(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (track, start_ms, end_ms, text, rms, dropped_as_echo, speaker_label) = row?;
                out.push(TranscriptRow {
                    track: Track::parse(&track)
                        .ok_or_else(|| DatabaseError::corrupt(format!("Unknown track {track}")))?,
                    start_ms,
                    end_ms,
                    text,
                    rms: rms.map(|v| v as f32),
                    dropped_as_echo,
                    speaker_label,
                });
            }
            Ok(out)
        })
    }

    pub fn save_recording_recap(&self, id: &str, recap_json: &str) -> DbResult<()> {
        self.with_connection(|c| {
            let changed = c.execute(
                "UPDATE meeting_recordings SET recap_json=?2 WHERE id=?1",
                params![id, recap_json],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Recording"));
            }
            Ok(())
        })
    }

    pub fn recording_recap_json(&self, id: &str) -> DbResult<Option<String>> {
        self.with_connection(|c| {
            Ok(c.query_row(
                "SELECT recap_json FROM meeting_recordings WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
        })
    }

    pub fn latest_transcribed_recording(&self) -> DbResult<Option<MeetingRecording>> {
        self.with_connection(|c| {
            c.query_row(
                &format!(
                    "SELECT {RECORDING_COLUMNS} FROM meeting_recordings
                     WHERE state='transcribed' AND review_dismissed_at IS NULL
                     ORDER BY started_at DESC, id DESC LIMIT 1"
                ),
                [],
                |row| Ok(read_recording(c, row)),
            )
            .optional()?
            .transpose()
        })
    }

    pub fn waiting_recordings_for_tray(&self) -> DbResult<Vec<TrayWaitingRecording>> {
        self.with_read_connection(|c| {
            let mut statement = c.prepare(
                "SELECT id, title, duration_ms FROM meeting_recordings
                 WHERE state IN ('recorded', 'interrupted')
                 AND audio_deleted_at IS NULL AND duration_ms > 0
                 ORDER BY started_at, id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(TrayWaitingRecording {
                    recording_id: row.get(0)?,
                    title: row.get(1)?,
                    duration_ms: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn unreviewed_transcribed_recordings(&self) -> DbResult<Vec<TrayReview>> {
        self.with_connection(|c| {
            let mut statement = c.prepare(
                "SELECT id, title, duration_ms FROM meeting_recordings
                 WHERE state='transcribed' AND reviewed_operation_id IS NULL
                   AND review_dismissed_at IS NULL
                 ORDER BY started_at DESC, id DESC",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(TrayReview {
                    recording_id: row.get(0)?,
                    title: row.get(1)?,
                    duration_ms: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// The engine and model a recording was transcribed with.
    #[cfg(test)]
    pub fn recording_engine(&self, id: &str) -> DbResult<Option<(Option<String>, Option<String>)>> {
        self.with_connection(|c| {
            Ok(c.query_row(
                "SELECT engine,model FROM meeting_recordings WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
        })
    }

    /// The device-local settings; defaults when none were saved.
    pub fn recording_settings(&self) -> DbResult<RecordingSettings> {
        self.with_connection(|c| {
            let json: Option<String> = c
                .query_row(
                    "SELECT settings_json FROM meeting_recording_settings WHERE id=1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            match json {
                Some(json) => {
                    serde_json::from_str(&json).map_err(|e| DatabaseError::corrupt(e.to_string()))
                }
                None => Ok(RecordingSettings::default()),
            }
        })
    }

    pub fn set_recording_settings(&self, settings: &RecordingSettings) -> DbResult<()> {
        let json = serde_json::to_string(settings).map_err(serialization_error)?;
        self.with_connection(|c| {
            c.execute(
                "INSERT INTO meeting_recording_settings(id,settings_json) VALUES(1,?1)
                 ON CONFLICT(id) DO UPDATE SET settings_json=excluded.settings_json",
                [json],
            )?;
            Ok(())
        })
    }

    /// Most recent sent messages (excluding received mail) for local custom
    /// vocabulary suggestion extraction, returning `(thread_id, subject, body)`.
    pub fn sent_message_texts_for_vocabulary(
        &self,
        limit: usize,
    ) -> DbResult<Vec<(String, String, String)>> {
        self.with_connection(|c| {
            let mut statement = c.prepare(
                "SELECT m.thread_id, t.subject, m.body_text, m.body_text_z
                 FROM messages m
                 JOIN threads t ON t.id = m.thread_id
                 WHERE EXISTS (
                     SELECT 1 FROM contact_interactions ci
                     WHERE ci.message_id = m.id
                       AND ci.account_id = t.account_id
                       AND ci.direction = 'sent'
                 )
                 OR lower(trim(m.sender)) = lower(trim(t.account_id))
                 OR lower(trim(m.sender)) LIKE '%<' || lower(trim(t.account_id)) || '>'
                 ORDER BY m.sent_at DESC
                 LIMIT ?1",
            )?;
            let rows = statement.query_map([limit as i64], |row| {
                let thread_id: String = row.get(0)?;
                let subject: String = row.get(1)?;
                let body = super::messages::resolve_body(2, row.get(2)?, row.get(3)?)?;
                Ok((thread_id, subject, body))
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }
}

/// Attachment file name for a saved transcript: `Transcript – <meeting> – <date>.md`.
pub fn transcript_attachment_filename(title: &str, date: &str) -> String {
    let clean_title: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '\0' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let name = if clean_title.is_empty() {
        "Meeting".to_string()
    } else {
        clean_title.chars().take(80).collect()
    };
    format!("Transcript \u{2013} {name} \u{2013} {date}.md")
}

/// Renders transcript rows as Markdown for note attachment.
pub fn format_transcript_markdown(
    title: &str,
    date: &str,
    speaker_labels: bool,
    rows: &[TranscriptRow],
) -> String {
    let mut out = format!("# Transcript: {}\n\nDate: {date}\n\n", title.trim());
    for row in rows.iter().filter(|r| !r.dropped_as_echo) {
        let secs = (row.start_ms.max(0) as u64) / 1000;
        let h = secs / 3600;
        let m = (secs / 60) % 60;
        let s = secs % 60;
        let stamp = if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        };
        if speaker_labels {
            let speaker = match row.track {
                Track::Mic => TranscriptSpeaker::You,
                Track::System => TranscriptSpeaker::Others,
            };
            let label = match speaker {
                TranscriptSpeaker::You => "You".to_string(),
                TranscriptSpeaker::Others => match row.speaker_label.as_deref() {
                    Some(remote) if !remote.trim().is_empty() => format!("Others ({remote})"),
                    _ => "Others".to_string(),
                },
            };
            out.push_str(&format!("- **[{stamp}] {label}:** {}\n", row.text.trim()));
        } else {
            out.push_str(&format!("- **[{stamp}]** {}\n", row.text.trim()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::settings::KeepAudio;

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

    fn create(database: &Database, id: &str, event_ref: Option<&NoteReference>, at: &str) {
        database
            .create_recording(&NewRecording {
                id,
                event_ref,
                title: "Weekly Sync",
                attendees: &[],
                started_at: at,
                audio_dir: "/audio/x",
                tracks: &[
                    (Track::Mic, TrackState::Active),
                    (Track::System, TrackState::Unavailable),
                ],
            })
            .unwrap();
    }

    #[test]
    fn a_new_recording_has_its_tracks_and_updates_apply() {
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        let recording = database.recording("r1").unwrap().unwrap();
        assert_eq!(recording.state, RecordingState::Recording);
        assert_eq!(recording.event_ref, Some(event("e1")));
        assert_eq!(recording.tracks.len(), 2);
        database
            .update_recording_track(
                "r1",
                Track::Mic,
                &TrackPatch {
                    device_name: Some("MacBook Mic".into()),
                    first_frame_offset_ms: Some(120),
                    ..Default::default()
                },
            )
            .unwrap();
        database
            .update_recording_track(
                "r1",
                Track::Mic,
                &TrackPatch {
                    state: Some(TrackState::Failed),
                    error: Some("Device lost".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let mic = &database.recording("r1").unwrap().unwrap().tracks;
        let mic = mic.iter().find(|t| t.track == Track::Mic).unwrap();
        assert_eq!(mic.state, TrackState::Failed);
        assert_eq!(mic.device_name.as_deref(), Some("MacBook Mic"));
        assert_eq!(mic.first_frame_offset_ms, Some(120));
        assert_eq!(mic.error.as_deref(), Some("Device lost"));
        assert!(matches!(
            database.update_recording_track("nope", Track::Mic, &TrackPatch::default()),
            Err(DatabaseError::NotFound(_))
        ));
    }

    #[test]
    fn state_and_finish_are_written() {
        let database = Database::open_memory();
        create(&database, "r1", None, "2026-11-27T10:00:00Z");
        database
            .set_recording_state("r1", RecordingState::Failed, Some("No audio was recorded."))
            .unwrap();
        let failed = database.recording("r1").unwrap().unwrap();
        assert_eq!(failed.error.as_deref(), Some("No audio was recorded."));
        database
            .finish_recording(
                "r1",
                "2026-11-27T10:30:00Z",
                1_800_000,
                RecordingState::Recorded,
                None,
            )
            .unwrap();
        let done = database.recording("r1").unwrap().unwrap();
        assert_eq!(done.state, RecordingState::Recorded);
        assert_eq!(done.ended_at.as_deref(), Some("2026-11-27T10:30:00Z"));
        assert_eq!(done.duration_ms, 1_800_000);
        assert_eq!(done.error, None);
        assert!(database.recording("missing").unwrap().is_none());
        assert!(matches!(
            database.set_recording_state("missing", RecordingState::Failed, None),
            Err(DatabaseError::NotFound(_))
        ));
    }

    #[test]
    fn listing_finds_one_occurrence_newest_first_and_ignores_series_and_contact_differences() {
        let database = Database::open_memory();
        create(&database, "old", Some(&event("e1")), "2026-11-27T09:00:00Z");
        create(&database, "new", Some(&event("e1")), "2026-11-27T11:00:00Z");
        create(
            &database,
            "other",
            Some(&event("e2")),
            "2026-11-27T12:00:00Z",
        );
        create(&database, "none", None, "2026-11-27T13:00:00Z");
        let mut with_series = event("e1");
        with_series.series = Some("weekly".into());
        let ids: Vec<String> = database
            .list_recordings(&with_series)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids, ["new", "old"]);
        let mut not_event = event("e1");
        not_event.kind = "note".into();
        assert!(database.list_recordings(&not_event).is_err());
    }

    #[test]
    fn deleting_cascades_to_tracks_and_segments() {
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        database
            .with_connection(|c| {
                c.execute(
                    "INSERT INTO meeting_recording_segments(recording_id,seq,track,start_ms,end_ms,text)
                     VALUES('r1',0,'mic',0,1000,'hello')",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        assert!(database.delete_recording("r1").unwrap());
        assert!(!database.delete_recording("r1").unwrap());
        for table in ["meeting_recording_tracks", "meeting_recording_segments"] {
            let count: i64 = database
                .with_connection(|c| {
                    Ok(c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
                })
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
    }

    fn row(track: Track, start_ms: i64, text: &str, echo: bool) -> TranscriptRow {
        TranscriptRow {
            track,
            start_ms,
            end_ms: start_ms + 1000,
            text: text.into(),
            rms: Some(0.1),
            dropped_as_echo: echo,
            speaker_label: None,
        }
    }

    #[test]
    fn a_saved_transcript_replaces_the_last_one_and_marks_the_recording() {
        let database = Database::open_memory();
        create(&database, "r1", None, "2026-11-27T10:00:00Z");
        database
            .set_recording_state("r1", RecordingState::Transcribing, None)
            .unwrap();
        database
            .save_transcript(
                "r1",
                &[row(Track::Mic, 0, "Old.", false)],
                "whisper.cpp",
                "a.bin",
                None,
            )
            .unwrap();
        let rows = vec![
            row(Track::Mic, 0, "Hello.", false),
            row(Track::System, 500, "Hi there.", false),
            row(Track::Mic, 600, "Hi there.", true),
        ];
        database
            .save_transcript(
                "r1",
                &rows,
                "whisper.cpp",
                "ggml-small.en-q5_1.bin",
                Some(250),
            )
            .unwrap();
        assert_eq!(
            database.transcript_rows("r1").unwrap(),
            rows,
            "in order, echo kept"
        );
        let recording = database.recording("r1").unwrap().unwrap();
        assert_eq!(recording.state, RecordingState::Transcribed);
        assert_eq!(recording.error, None);
        assert_eq!(
            database.recording_engine("r1").unwrap(),
            Some((
                Some("whisper.cpp".into()),
                Some("ggml-small.en-q5_1.bin".into())
            ))
        );
        let system = recording
            .tracks
            .iter()
            .find(|t| t.track == Track::System)
            .unwrap();
        assert_eq!(system.first_frame_offset_ms, Some(250));
        assert!(matches!(
            database.save_transcript("missing", &rows, "e", "m", None),
            Err(DatabaseError::NotFound(_))
        ));
        assert!(database.transcript_rows("missing").unwrap().is_empty());
    }

    #[test]
    fn a_first_frame_already_recorded_is_kept() {
        let database = Database::open_memory();
        create(&database, "r1", None, "2026-11-27T10:00:00Z");
        database
            .update_recording_track(
                "r1",
                Track::System,
                &TrackPatch {
                    first_frame_offset_ms: Some(5),
                    ..Default::default()
                },
            )
            .unwrap();
        database
            .save_transcript("r1", &[], "e", "m", Some(900))
            .unwrap();
        let recording = database.recording("r1").unwrap().unwrap();
        let system = recording
            .tracks
            .iter()
            .find(|t| t.track == Track::System)
            .unwrap();
        assert_eq!(system.first_frame_offset_ms, Some(5));
    }

    #[test]
    fn transcribing_rows_go_back_to_recorded_at_launch() {
        let database = Database::open_memory();
        create(&database, "a", None, "2026-11-27T10:00:00Z");
        create(&database, "b", None, "2026-11-27T11:00:00Z");
        database
            .set_recording_state("a", RecordingState::Transcribing, None)
            .unwrap();
        database
            .set_recording_state("b", RecordingState::Transcribed, None)
            .unwrap();
        assert_eq!(database.reset_transcribing_recordings().unwrap(), 1);
        assert_eq!(
            database.recording("a").unwrap().unwrap().state,
            RecordingState::Recorded
        );
        assert_eq!(
            database.recording("b").unwrap().unwrap().state,
            RecordingState::Transcribed
        );
    }

    #[test]
    fn tray_reviews_list_all_pending_transcripts_newest_first() {
        let database = Database::open_memory();
        create(&database, "older", None, "2026-11-27T10:00:00Z");
        create(&database, "newer", None, "2026-11-27T11:00:00Z");
        create(&database, "in-progress", None, "2026-11-27T12:00:00Z");
        for id in ["older", "newer"] {
            database.save_transcript(id, &[], "e", "m", None).unwrap();
        }

        let pending_ids = || {
            database
                .unreviewed_transcribed_recordings()
                .unwrap()
                .into_iter()
                .map(|review| review.recording_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(pending_ids(), ["newer", "older"]);

        database
            .with_connection(|c| {
                c.execute(
                    "UPDATE meeting_recordings SET reviewed_operation_id='review-op' WHERE id='newer'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(pending_ids(), ["older"]);
    }

    #[test]
    fn dismissing_a_review_takes_the_recording_out_of_the_tray_and_latest_choice() {
        let database = Database::open_memory();
        create(&database, "older", None, "2026-11-27T10:00:00Z");
        create(&database, "newer", None, "2026-11-27T11:00:00Z");
        for id in ["older", "newer"] {
            database.save_transcript(id, &[], "e", "m", None).unwrap();
        }
        assert_eq!(
            database.latest_transcribed_recording().unwrap().unwrap().id,
            "newer"
        );
        assert!(
            !database
                .recording("newer")
                .unwrap()
                .unwrap()
                .review_dismissed
        );

        database
            .dismiss_recording_review("newer", "2026-11-27T12:00:00Z")
            .unwrap();
        let dismissed = database.recording("newer").unwrap().unwrap();
        assert!(dismissed.review_dismissed);
        assert_eq!(
            serde_json::to_value(&dismissed).unwrap()["reviewDismissed"],
            true
        );
        assert_eq!(
            dismissed.state,
            RecordingState::Transcribed,
            "the recording, its audio, and its transcript stay"
        );
        let tray_ids = database
            .unreviewed_transcribed_recordings()
            .unwrap()
            .into_iter()
            .map(|review| review.recording_id)
            .collect::<Vec<_>>();
        assert_eq!(tray_ids, ["older"]);
        assert_eq!(
            database.latest_transcribed_recording().unwrap().unwrap().id,
            "older",
            "Review Last Recording takes the latest undismissed transcript"
        );

        database
            .dismiss_recording_review("older", "2026-11-27T12:05:00Z")
            .unwrap();
        assert!(database.latest_transcribed_recording().unwrap().is_none());
        assert!(database
            .unreviewed_transcribed_recordings()
            .unwrap()
            .is_empty());
        assert!(matches!(
            database.dismiss_recording_review("missing", "2026-11-27T12:06:00Z"),
            Err(DatabaseError::NotFound(_))
        ));
    }

    #[test]
    fn tray_rows_carry_each_recordings_length() {
        let database = Database::open_memory();
        create(&database, "waiting", None, "2026-11-27T10:00:00Z");
        create(&database, "done", None, "2026-11-27T11:00:00Z");
        for (id, ms) in [("waiting", 240_000), ("done", 1_620_000)] {
            database
                .finish_recording(
                    id,
                    "2026-11-27T12:00:00Z",
                    ms,
                    RecordingState::Recorded,
                    None,
                )
                .unwrap();
        }
        database
            .save_transcript("done", &[], "e", "m", None)
            .unwrap();

        let waiting = database.waiting_recordings_for_tray().unwrap();
        assert_eq!(
            waiting
                .iter()
                .map(|r| (r.recording_id.as_str(), r.duration_ms))
                .collect::<Vec<_>>(),
            [("waiting", 240_000)]
        );
        let reviews = database.unreviewed_transcribed_recordings().unwrap();
        assert_eq!(
            reviews
                .iter()
                .map(|r| (r.recording_id.as_str(), r.duration_ms))
                .collect::<Vec<_>>(),
            [("done", 1_620_000)]
        );
    }

    #[test]
    fn listed_recordings_say_whether_their_audio_was_deleted() {
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        let listed = &database.list_recordings(&event("e1")).unwrap()[0];
        assert!(!listed.audio_deleted);
        assert_eq!(listed.transcription_percent, None);
        let json = serde_json::to_value(listed).unwrap();
        assert_eq!(json["audioDeleted"], false);
        assert_eq!(json["continuable"], false);
        assert_eq!(json["transcriptionPercent"], serde_json::Value::Null);
        assert!(json.get("audioDir").is_none(), "the path stays native");
        database
            .mark_recording_audio_deleted("r1", "2026-11-28T10:00:00Z")
            .unwrap();
        assert!(database.list_recordings(&event("e1")).unwrap()[0].audio_deleted);
    }

    #[test]
    fn only_recording_rows_become_interrupted() {
        let database = Database::open_memory();
        create(&database, "live", None, "2026-11-27T10:00:00Z");
        create(&database, "done", None, "2026-11-27T09:00:00Z");
        database
            .finish_recording(
                "done",
                "2026-11-27T09:10:00Z",
                1,
                RecordingState::Recorded,
                None,
            )
            .unwrap();
        assert_eq!(database.mark_interrupted_recordings().unwrap(), 1);
        assert_eq!(
            database.recording("live").unwrap().unwrap().state,
            RecordingState::Interrupted
        );
        assert_eq!(
            database.recording("done").unwrap().unwrap().state,
            RecordingState::Recorded
        );
        assert_eq!(database.mark_interrupted_recordings().unwrap(), 0);
    }

    fn interrupted_at(database: &Database, id: &str) -> Option<String> {
        database
            .with_connection(|c| {
                Ok(c.query_row(
                    "SELECT interrupted_at FROM meeting_recordings WHERE id=?1",
                    [id],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    }

    fn finish_interrupted(database: &Database, id: &str, ended_at: &str, duration_ms: i64) {
        database
            .finish_recording(id, ended_at, duration_ms, RecordingState::Interrupted, None)
            .unwrap();
    }

    #[test]
    fn interrupted_at_is_stamped_by_finish_and_recovery_and_cleared_by_a_normal_stop() {
        let database = Database::open_memory();
        create(&database, "live", None, "2026-11-27T10:00:00Z");
        assert_eq!(interrupted_at(&database, "live"), None);
        assert_eq!(database.mark_interrupted_recordings().unwrap(), 1);
        assert_eq!(
            interrupted_at(&database, "live").as_deref(),
            Some("2026-11-27T10:00:00Z"),
            "no ended_at yet: the start stands in"
        );

        create(&database, "done", None, "2026-11-27T09:00:00Z");
        finish_interrupted(&database, "done", "2026-11-27T09:30:00Z", 1_800_000);
        assert_eq!(
            interrupted_at(&database, "done").as_deref(),
            Some("2026-11-27T09:30:00Z")
        );
        // A transcription reset leaves the stamp alone.
        database
            .set_recording_state("done", RecordingState::Transcribing, None)
            .unwrap();
        assert_eq!(database.reset_transcribing_recordings().unwrap(), 1);
        assert_eq!(
            interrupted_at(&database, "done").as_deref(),
            Some("2026-11-27T09:30:00Z")
        );
        // A normal stop (a continued recording stopped) clears it.
        database
            .finish_recording(
                "done",
                "2026-11-27T09:40:00Z",
                1_800_000,
                RecordingState::Recorded,
                None,
            )
            .unwrap();
        assert_eq!(interrupted_at(&database, "done"), None);
    }

    #[test]
    fn continuable_is_only_the_newest_interrupted_recording_of_the_occurrence() {
        let database = Database::open_memory();
        create(
            &database,
            "older",
            Some(&event("e1")),
            "2026-11-27T09:00:00Z",
        );
        finish_interrupted(&database, "older", "2026-11-27T09:10:00Z", 600_000);
        create(
            &database,
            "newer",
            Some(&event("e1")),
            "2026-11-27T11:00:00Z",
        );
        finish_interrupted(&database, "newer", "2026-11-27T11:10:00Z", 600_000);
        let mut with_series = event("e1");
        with_series.series = Some("weekly".into());
        assert_eq!(
            database
                .continuable_recording(&with_series)
                .unwrap()
                .unwrap()
                .id,
            "newer"
        );
        // A newer recording of the same occurrence ends the offer, even
        // though the older interrupted one is still there.
        create(
            &database,
            "plain",
            Some(&event("e1")),
            "2026-11-27T12:00:00Z",
        );
        database
            .finish_recording(
                "plain",
                "2026-11-27T12:10:00Z",
                600_000,
                RecordingState::Recorded,
                None,
            )
            .unwrap();
        assert!(database
            .continuable_recording(&event("e1"))
            .unwrap()
            .is_none());
        assert!(matches!(
            database.reopen_recording("newer"),
            Err(DatabaseError::Validation(_))
        ));
    }

    #[test]
    fn continuable_excludes_reviewed_deleted_recording_uninterrupted_and_no_event_rows() {
        // Reviewed: a saved follow-through is never orphaned.
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        finish_interrupted(&database, "r1", "2026-11-27T10:10:00Z", 600_000);
        database
            .with_connection(|c| {
                c.execute(
                    "UPDATE meeting_recordings SET reviewed_operation_id='op' WHERE id='r1'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        assert!(database
            .continuable_recording(&event("e1"))
            .unwrap()
            .is_none());
        assert!(database.reopen_recording("r1").is_err());

        // Deleted audio.
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        finish_interrupted(&database, "r1", "2026-11-27T10:10:00Z", 600_000);
        database
            .mark_recording_audio_deleted("r1", "2026-11-28T10:00:00Z")
            .unwrap();
        assert!(database
            .continuable_recording(&event("e1"))
            .unwrap()
            .is_none());

        // Never interrupted: a normal stop's stamp is NULL.
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        database
            .finish_recording(
                "r1",
                "2026-11-27T10:10:00Z",
                600_000,
                RecordingState::Recorded,
                None,
            )
            .unwrap();
        assert!(database
            .continuable_recording(&event("e1"))
            .unwrap()
            .is_none());
        assert!(database.reopen_recording("r1").is_err());

        // Still recording, stamp or not.
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        database
            .with_connection(|c| {
                c.execute(
                    "UPDATE meeting_recordings SET interrupted_at='2026-11-27T10:05:00Z' WHERE id='r1'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        assert!(database
            .continuable_recording(&event("e1"))
            .unwrap()
            .is_none());
        assert!(database.reopen_recording("r1").is_err());

        // Ad-hoc: no event reference, never continuable.
        let database = Database::open_memory();
        create(&database, "r1", None, "2026-11-27T10:00:00Z");
        finish_interrupted(&database, "r1", "2026-11-27T10:10:00Z", 600_000);
        assert!(database
            .continuable_recording(&event("e1"))
            .unwrap()
            .is_none());
        assert!(database.reopen_recording("r1").is_err());
    }

    #[test]
    fn interrupted_recordings_transcribed_or_failed_since_are_still_continuable() {
        let database = Database::open_memory();
        create(&database, "r1", Some(&event("e1")), "2026-11-27T10:00:00Z");
        finish_interrupted(&database, "r1", "2026-11-27T10:10:00Z", 600_000);
        database
            .save_transcript(
                "r1",
                &[row(Track::Mic, 0, "Hello.", false)],
                "whisper.cpp",
                "a.bin",
                None,
            )
            .unwrap();
        assert_eq!(
            database
                .continuable_recording(&event("e1"))
                .unwrap()
                .unwrap()
                .state,
            RecordingState::Transcribed
        );
        database
            .set_recording_state("r1", RecordingState::Failed, Some("nope"))
            .unwrap();
        assert_eq!(
            database
                .continuable_recording(&event("e1"))
                .unwrap()
                .unwrap()
                .id,
            "r1",
            "a failed transcription keeps the stamp"
        );
    }

    #[test]
    fn reopening_clears_the_transcript_recap_engine_and_review_dismissal_and_keeps_the_recording() {
        let database = Database::open_memory();
        let reference = event("e1");
        database
            .create_recording(&NewRecording {
                id: "r1",
                event_ref: Some(&reference),
                title: "Weekly Sync",
                attendees: &["Jo".to_string()],
                started_at: "2026-11-27T10:00:00Z",
                audio_dir: "/audio/r1",
                tracks: &[
                    (Track::Mic, TrackState::Active),
                    (Track::System, TrackState::Unavailable),
                ],
            })
            .unwrap();
        database
            .finish_recording(
                "r1",
                "2026-11-27T10:10:00Z",
                60_000,
                RecordingState::Interrupted,
                Some("The app quit."),
            )
            .unwrap();
        database
            .save_transcript(
                "r1",
                &[row(Track::Mic, 0, "Hello.", false)],
                "whisper.cpp",
                "a.bin",
                None,
            )
            .unwrap();
        database.save_recording_recap("r1", "{}").unwrap();
        database
            .dismiss_recording_review("r1", "2026-11-27T10:20:00Z")
            .unwrap();
        assert!(database.recording("r1").unwrap().unwrap().review_dismissed);
        assert_eq!(
            database
                .continuable_recording(&reference)
                .unwrap()
                .unwrap()
                .id,
            "r1",
            "a dismissed interrupted recording can still be continued"
        );

        database.reopen_recording("r1").unwrap();
        let recording = database.recording("r1").unwrap().unwrap();
        assert_eq!(recording.state, RecordingState::Recording);
        assert_eq!(recording.ended_at, None);
        assert_eq!(recording.error, None);
        assert_eq!(recording.duration_ms, 60_000, "the old length is kept");
        assert_eq!(recording.started_at, "2026-11-27T10:00:00Z");
        assert_eq!(recording.title, "Weekly Sync");
        assert!(
            !recording.review_dismissed,
            "reopening clears the dismissal"
        );
        assert_eq!(recording.event_ref, Some(reference));
        assert_eq!(recording.audio_dir, "/audio/r1");
        assert_eq!(recording.tracks.len(), 2, "track rows are kept");
        assert!(!recording.has_recap);
        assert_eq!(interrupted_at(&database, "r1"), None);
        assert_eq!(
            database.recording_engine("r1").unwrap(),
            Some((None, None)),
            "engine and model are cleared"
        );
        assert_eq!(database.recording_recap_json("r1").unwrap(), None);
        assert!(
            database.transcript_rows("r1").unwrap().is_empty(),
            "the old transcript is gone"
        );
        assert_eq!(
            database.recording_attendees("r1").unwrap(),
            ["Jo".to_string()]
        );
        assert!(database.reopen_recording("r1").is_err(), "not twice");
        assert!(database.reopen_recording("missing").is_err());
    }

    #[test]
    fn settings_default_when_missing_and_round_trip() {
        let database = Database::open_memory();
        assert_eq!(
            database.recording_settings().unwrap(),
            RecordingSettings::default()
        );
        let settings = RecordingSettings {
            record_meetings: true,
            keep_audio: KeepAudio::UntilDeleted,
            ..Default::default()
        };
        database.set_recording_settings(&settings).unwrap();
        assert_eq!(database.recording_settings().unwrap(), settings);
        database
            .set_recording_settings(&RecordingSettings::default())
            .unwrap();
        assert_eq!(
            database.recording_settings().unwrap(),
            RecordingSettings::default()
        );
    }

    #[test]
    fn stored_settings_from_an_older_build_still_load() {
        let database = Database::open_memory();
        database
            .with_connection(|c| {
                c.execute(
                    "INSERT INTO meeting_recording_settings(id,settings_json) VALUES(1,'{\"recordMeetings\":true,\"removedField\":3}')",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let settings = database.recording_settings().unwrap();
        assert!(settings.record_meetings);
        assert!(settings.offer_to_record);
    }

    #[test]
    fn recent_for_accounts_keeps_ad_hoc_filters_hidden_in_sql_and_paginates_exactly() {
        let database = Database::open_memory();
        let hidden_event = NoteReference {
            version: 1,
            kind: "event".into(),
            id: "hidden-evt".into(),
            account: Some("hidden@example.com".into()),
            calendar: Some("primary".into()),
            note: None,
            contact: None,
            series: None,
        };
        create(&database, "r-adhoc-old", None, "2026-01-01T10:00:00Z");
        create(
            &database,
            "r-visible",
            Some(&event("e1")),
            "2026-01-02T10:00:00Z",
        );
        create(
            &database,
            "r-hidden",
            Some(&hidden_event),
            "2026-01-03T10:00:00Z",
        );
        create(&database, "r-adhoc-new", None, "2026-01-04T10:00:00Z");
        create(
            &database,
            "r-visible-new",
            Some(&event("e2")),
            "2026-01-05T10:00:00Z",
        );
        let visible = vec!["you@example.com".to_string()];
        fn ids<'a>(rows: &'a [MeetingRecording]) -> Vec<&'a str> {
            rows.iter().map(|row| row.id.as_str()).collect()
        }
        // Hidden recordings never appear and never shrink a page: the
        // SQL filter runs before LIMIT/OFFSET.
        let page1 = database
            .list_recent_recordings_for_accounts(&visible, 2, 0)
            .unwrap();
        assert_eq!(ids(&page1), ["r-visible-new", "r-adhoc-new"]);
        let page2 = database
            .list_recent_recordings_for_accounts(&visible, 2, 2)
            .unwrap();
        assert_eq!(ids(&page2), ["r-visible", "r-adhoc-old"]);
        let page3 = database
            .list_recent_recordings_for_accounts(&visible, 2, 4)
            .unwrap();
        assert!(page3.is_empty());
        // Empty visible set: ad-hoc only, never an error.
        let adhoc = database
            .list_recent_recordings_for_accounts(&[], 10, 0)
            .unwrap();
        assert_eq!(ids(&adhoc), ["r-adhoc-new", "r-adhoc-old"]);
        // Limit clamps to at least one (and at most 200).
        let clamped = database
            .list_recent_recordings_for_accounts(&visible, 0, 0)
            .unwrap();
        assert_eq!(ids(&clamped), ["r-visible-new"]);
        let wide = database
            .list_recent_recordings_for_accounts(&visible, 10_000, 0)
            .unwrap();
        assert_eq!(wide.len(), 4);
    }
}
