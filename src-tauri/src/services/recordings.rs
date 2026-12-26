//! Shared recording/transcript service helpers (bead
//! `threestrands-4xt.4`). The transcript read is pure database work, so
//! headless MCP sessions (no recording runtime, no Tauri app) can read a
//! transcript exactly like the desktop runtime does.

use crate::db::recordings::RecordingState;
use crate::db::Database;
use crate::recording::capture::Track;
use crate::recording::runtime::{RecordingTranscript, RecordingTranscriptLine, TranscriptSpeaker};

/// A transcribed recording's transcript, in time order, without the
/// lines dropped as echo. Pure-DB: works headlessly even when no
/// recording runtime exists.
pub(crate) fn recording_transcript(
    database: &Database,
    id: &str,
) -> Result<RecordingTranscript, String> {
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
