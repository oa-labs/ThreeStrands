//! Meeting recordings, transcripts, context, and follow-through MCP
//! tools (`list_recordings`, `get_recording_transcript`,
//! `get_meeting_context`, `save_meeting_follow_through`), bead
//! `threestrands-4xt.4`, `docs/agent-domain-tools-design.md` Domain 4.
//!
//! Every tool honors `calendar_enabled` and scopes strictly to the
//! session's visible accounts: event accounts are checked with
//! `is_task_owner_visible` (mail plus calendar-only owners, intersected
//! with the stored selection and any capability token), meeting mail
//! with `visible_account_ids()`. Hidden accounts answer as not found.
//! Notes marked Exclude from AI never reach a result: the database
//! strips them from meeting context, and a follow-through destination
//! that is excluded, trashed, or missing refuses as "note not found".

use super::{
    check_id, emit_workspace_changed, fail, input_schema, map_db_error, ok, organize_access_ok,
    organize_annotations, output_schema, parse, read_annotations, WorkspaceKind, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::db::meeting_follow_through::{AcceptedFollowThrough, FollowThroughDestination};
use crate::db::meetings::{
    CommitmentOrigin, ConversationReason, FollowThroughRecord, MeetingCommitment,
    MeetingConversation, MeetingEventSnapshot, MeetingFile, MeetingNoteSource, MeetingOccurrence,
    MeetingPromise, MeetingSection, MeetingSourceKind, SectionStatus,
};
use crate::db::recordings::MeetingRecording;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::meeting_follow_through::FollowThroughItem;
use crate::note_entities::NoteReference;
use crate::recording::runtime::{RecordingTranscriptLine, TranscriptSpeaker};
use rmcp::model::{JsonObject, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ---- schemas (self-contained in this module) ------------------------------

/// An event occurrence reference: the calendar account, calendar, and
/// event id, plus the recurring series when there is one.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventRefIn {
    pub account: String,
    pub calendar: String,
    pub event_id: String,
    pub series: Option<String>,
}

impl EventRefIn {
    fn reference(&self) -> NoteReference {
        NoteReference {
            version: 1,
            kind: "event".into(),
            id: self.event_id.clone(),
            account: Some(self.account.clone()),
            calendar: Some(self.calendar.clone()),
            note: None,
            contact: None,
            series: self.series.clone(),
        }
    }

    fn check_ids(&self) -> Result<(), super::ToolReturn> {
        check_id("account", &self.account)?;
        check_id("calendar", &self.calendar)?;
        check_id("eventId", &self.event_id)?;
        if let Some(series) = &self.series {
            check_id("series", series)?;
        }
        Ok(())
    }
}

/// One event occurrence reference as outputs return it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventRefView {
    pub account: Option<String>,
    pub calendar: Option<String>,
    pub event_id: String,
    pub series: Option<String>,
}

impl From<&NoteReference> for EventRefView {
    fn from(reference: &NoteReference) -> Self {
        EventRefView {
            account: reference.account.clone(),
            calendar: reference.calendar.clone(),
            event_id: reference.id.clone(),
            series: reference.series.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListRecordingsIn {
    /// One occurrence's recordings. Omit for recent recordings across
    /// the visible accounts (ad-hoc recordings included).
    pub event_ref: Option<EventRefIn>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecordingView {
    pub id: String,
    pub event_ref: Option<EventRefView>,
    pub title: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub duration_ms: i64,
    pub state: String,
    pub has_recap: bool,
}

impl From<&MeetingRecording> for RecordingView {
    fn from(recording: &MeetingRecording) -> Self {
        RecordingView {
            id: recording.id.clone(),
            event_ref: recording.event_ref.as_ref().map(EventRefView::from),
            title: recording.title.clone(),
            started_at: recording.started_at.clone(),
            ended_at: recording.ended_at.clone(),
            duration_ms: recording.duration_ms,
            state: recording.state.as_str().to_string(),
            has_recap: recording.has_recap,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListRecordingsOut {
    pub recordings: Vec<RecordingView>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetRecordingTranscriptIn {
    pub recording_id: String,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptLineView {
    pub start_ms: i64,
    pub end_ms: i64,
    /// `you` or `others` when speaker labels are available.
    pub speaker: Option<String>,
    pub speaker_label: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetRecordingTranscriptOut {
    pub recording_id: String,
    pub title: String,
    pub started_at: String,
    pub speaker_labels: bool,
    pub lines: Vec<TranscriptLineView>,
    pub total_lines: usize,
    pub has_more: bool,
    pub next_offset: Option<usize>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetMeetingContextIn {
    pub account: String,
    pub calendar: String,
    pub event_id: String,
    pub series: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SectionOut<T: JsonSchema> {
    pub status: String,
    pub items: Vec<T>,
    pub omitted: usize,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventSnapshotView {
    pub title: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub series_id: Option<String>,
    pub attendees: Vec<String>,
    pub attendees_omitted: usize,
    pub response_status: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteSourceView {
    pub note_id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub revision: String,
    pub kind: String,
    pub text: String,
    pub truncated: bool,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceView {
    pub reference: EventRefView,
    pub start: Option<String>,
    pub date: Option<String>,
    pub sources: Vec<NoteSourceView>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConversationView {
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub last_message_at: String,
    pub reason: String,
    pub attendees: Vec<String>,
    pub related: bool,
    pub snippet: Option<String>,
    pub unread: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentView {
    pub id: String,
    pub title: String,
    pub status: String,
    pub kind: String,
    pub note_id: Option<String>,
    pub thread_id: Option<String>,
    pub account_id: Option<String>,
    pub origin: String,
    pub candidate: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromiseView {
    pub message_id: String,
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub recipients: Vec<String>,
    pub excerpt: String,
    pub sent_at: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    pub source: String,
    pub account_id: Option<String>,
    pub thread_id: Option<String>,
    pub message_id: Option<String>,
    pub note_id: Option<String>,
    pub attachment_id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: u64,
    pub sent_at: String,
    pub starred: bool,
    pub context_label: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FollowThroughView {
    pub note_id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub revision: String,
    pub date: Option<String>,
    pub text: String,
    pub truncated: bool,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMeetingContextOut {
    pub reference: EventRefView,
    pub event: Option<EventSnapshotView>,
    pub mail_scope: Vec<String>,
    pub this_meeting: SectionOut<NoteSourceView>,
    pub previous_meetings: SectionOut<OccurrenceView>,
    pub series_notes: SectionOut<NoteSourceView>,
    pub related_notes: SectionOut<NoteSourceView>,
    pub conversations: SectionOut<ConversationView>,
    pub commitments: SectionOut<CommitmentView>,
    pub promises: SectionOut<PromiseView>,
    pub files: SectionOut<FileView>,
    pub follow_through: SectionOut<FollowThroughView>,
}

/// A task an existing-task follow-through item links to.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskRefIn {
    pub id: String,
    /// The owning note's id, for a task that lives in a note.
    pub note: Option<String>,
}

/// One decision or action the user accepted, mirroring the review
/// dialog's item kinds.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum FollowThroughItemIn {
    Decision {
        text: String,
    },
    Task {
        text: String,
        #[serde(default)]
        origin: Option<String>,
    },
    Checklist {
        text: String,
    },
    Action {
        text: String,
    },
    Question {
        text: String,
    },
    Link {
        task: TaskRefIn,
        title: String,
    },
    Waiting {
        text: String,
        #[serde(rename = "followUp")]
        follow_up: String,
        #[serde(rename = "accountId")]
        account_id: String,
    },
}

impl FollowThroughItemIn {
    fn to_domain(&self) -> FollowThroughItem {
        match self {
            FollowThroughItemIn::Decision { text } => {
                FollowThroughItem::Decision { text: text.clone() }
            }
            FollowThroughItemIn::Task { text, origin } => FollowThroughItem::Task {
                text: text.clone(),
                origin: origin.clone(),
            },
            FollowThroughItemIn::Checklist { text } => {
                FollowThroughItem::Checklist { text: text.clone() }
            }
            FollowThroughItemIn::Action { text } => {
                FollowThroughItem::Action { text: text.clone() }
            }
            FollowThroughItemIn::Question { text } => {
                FollowThroughItem::Question { text: text.clone() }
            }
            FollowThroughItemIn::Link { task, title } => FollowThroughItem::Link {
                task: NoteReference {
                    version: 1,
                    kind: "task".into(),
                    id: task.id.clone(),
                    account: None,
                    calendar: None,
                    note: task.note.clone(),
                    contact: None,
                    series: None,
                },
                title: title.clone(),
            },
            FollowThroughItemIn::Waiting {
                text,
                follow_up,
                account_id,
            } => FollowThroughItem::Waiting {
                text: text.clone(),
                follow_up: follow_up.clone(),
                account_id: account_id.clone(),
            },
        }
    }

    fn waiting_account(&self) -> Option<&str> {
        match self {
            FollowThroughItemIn::Waiting { account_id, .. } => Some(account_id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SaveMeetingFollowThroughIn {
    pub event_ref: EventRefIn,
    pub destination_note_id: String,
    pub expected_revision: String,
    pub operation_id: String,
    /// The review day (`YYYY-MM-DD`) written on the section's line.
    pub date: String,
    /// The meeting's name.
    pub meeting: String,
    pub summary: Option<String>,
    pub items: Vec<FollowThroughItemIn>,
    pub recording_id: Option<String>,
    pub attach_transcript: Option<bool>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SaveMeetingFollowThroughOut {
    pub operation_id: String,
    pub note_id: String,
    pub note_updated_at: String,
    pub section: String,
    pub task_ids: Vec<String>,
    pub checklist_ids: Vec<String>,
    pub waiting_task_ids: Vec<String>,
    pub attachment_id: Option<String>,
    pub replayed: bool,
}

// ---- definitions -----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define_read(
            "list_recordings",
            "List meeting recordings for one event, or recent recordings across the visible accounts (ad-hoc recordings with no event included). Recordings of hidden calendar accounts are never listed.",
            input_schema::<ListRecordingsIn>(),
            output_schema::<ListRecordingsOut>(),
        ),
        define_read(
            "get_recording_transcript",
            "Read one recording's transcript page by page (speaker labels included when the recording has them). Each line's text is capped at 60,000 characters. A recording of a hidden calendar account answers as not found.",
            input_schema::<GetRecordingTranscriptIn>(),
            output_schema::<GetRecordingTranscriptOut>(),
        ),
        define_read(
            "get_meeting_context",
            "Read everything on this device about one meeting occurrence: its notes, earlier occurrences, related mail, open commitments, promises, and files. Mail is scoped to the visible accounts and notes marked Exclude from AI are stripped from every section.",
            input_schema::<GetMeetingContextIn>(),
            output_schema::<GetMeetingContextOut>(),
        ),
        define_write(
            "save_meeting_follow_through",
            "Save the reviewed follow-through for a meeting into one of its occurrence notes: decisions, round tasks, checklist items, and waiting-for tasks. Retrying with the same operationId returns the first result without writing again. A destination note that is missing, trashed, or marked Exclude from AI answers as not found.",
            input_schema::<SaveMeetingFollowThroughIn>(),
            output_schema::<SaveMeetingFollowThroughOut>(),
        ),
    ]
}

const KNOWN_TOOLS: &[&str] = &[
    "list_recordings",
    "get_recording_transcript",
    "get_meeting_context",
    "save_meeting_follow_through",
];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

fn define_read(
    name: &'static str,
    description: &str,
    input: JsonObject,
    output: JsonObject,
) -> Tool {
    Tool::new(
        name,
        format!("{description} {UNTRUSTED_GUARD}"),
        std::sync::Arc::new(input),
    )
    .with_raw_output_schema(std::sync::Arc::new(output))
    .with_annotations(read_annotations(false))
}

fn define_write(
    name: &'static str,
    description: &'static str,
    input: JsonObject,
    output: JsonObject,
) -> Tool {
    Tool::new(name, description, std::sync::Arc::new(input))
        .with_raw_output_schema(std::sync::Arc::new(output))
        // Idempotent: `operationId` replays the first save's receipt.
        .with_annotations(organize_annotations(false, true))
}

// ---- helpers ---------------------------------------------------------------

fn read_ok(context: &ToolContext) -> Result<(), super::ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Every meetings tool honors the calendar toggle in Settings →
/// Connected Assistants.
fn calendar_tool_enabled(context: &ToolContext) -> Result<(), super::ToolReturn> {
    if context.settings_snapshot().calendar_enabled {
        Ok(())
    } else {
        Err(fail(
            "calendar is turned off in Settings → Connected Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

fn notes_tool_enabled(context: &ToolContext) -> Result<(), super::ToolReturn> {
    if context.settings_snapshot().notes_enabled {
        Ok(())
    } else {
        Err(fail(
            "notes are turned off in Settings → Connected Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

fn db_fail(error: crate::AppError) -> super::ToolReturn {
    let (message, outcome) = map_db_error(error);
    fail(message, outcome, None, None, None)
}

fn refused(message: impl Into<String>) -> super::ToolReturn {
    fail(message, McpActivityOutcome::Refused, None, None, None)
}

fn offset_of(requested: Option<i64>) -> usize {
    requested.unwrap_or(0).clamp(0, i64::MAX) as usize
}

/// Whether a recording's event (if any) belongs to a visible account.
/// Ad-hoc recordings have no event and pass; an event without an
/// account cannot be shown visible and refuses.
async fn recording_event_visible(context: &ToolContext, recording: &MeetingRecording) -> bool {
    match &recording.event_ref {
        None => true,
        Some(event) => match &event.account {
            Some(account) => context.is_task_owner_visible(account).await,
            None => false,
        },
    }
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    match name {
        "list_recordings" => list_recordings(context, arguments).await,
        "get_recording_transcript" => get_recording_transcript(context, arguments).await,
        "get_meeting_context" => get_meeting_context(context, arguments).await,
        "save_meeting_follow_through" => save_meeting_follow_through(context, arguments).await,
        other => refused(format!("unknown tool: {other}")),
    }
}

// ---- list_recordings ---------------------------------------------------------

async fn list_recordings(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = calendar_tool_enabled(context) {
        return ret;
    }
    let input: ListRecordingsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let limit = policy::page_size(input.limit);
    let offset = offset_of(input.offset);
    if let Some(event_ref) = &input.event_ref {
        if let Err(ret) = event_ref.check_ids() {
            return ret;
        }
        if !context.is_task_owner_visible(&event_ref.account).await {
            return refused("account not visible");
        }
        let reference = event_ref.reference();
        let database = context.database.clone();
        let all = match crate::run_database_task(move || database.list_recordings(&reference)).await
        {
            Ok(recordings) => recordings,
            Err(error) => return db_fail(error),
        };
        let has_more = offset.saturating_add(limit) < all.len();
        let recordings: Vec<RecordingView> = all
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|recording| RecordingView::from(&recording))
            .collect();
        let count = recordings.len() as i64;
        return ok(
            ListRecordingsOut {
                recordings,
                has_more,
            },
            None,
            None,
            None,
            Some(count),
        );
    }
    let visible = context.visible_task_owner_ids().await;
    let fetch = limit.saturating_add(1);
    let database = context.database.clone();
    let mut rows = match crate::run_database_task(move || {
        database.list_recent_recordings_for_accounts(&visible, fetch, offset)
    })
    .await
    {
        Ok(rows) => rows,
        Err(error) => return db_fail(error),
    };
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let recordings: Vec<RecordingView> = rows.iter().map(RecordingView::from).collect();
    let count = recordings.len() as i64;
    ok(
        ListRecordingsOut {
            recordings,
            has_more,
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- get_recording_transcript ----------------------------------------------

const MAX_SPEAKER_LABEL_CHARS: usize = 120;
const CONTEXT_NOTE_ITEM_CHARS: usize = 4_000;
const CONTEXT_SHORT_ITEM_CHARS: usize = 1_000;
const CONTEXT_TOTAL_TEXT_CHARS: usize = 120_000;

fn transcript_line_view(line: &RecordingTranscriptLine, text: String) -> TranscriptLineView {
    TranscriptLineView {
        start_ms: line.start_ms,
        end_ms: line.end_ms,
        speaker: line.speaker.map(|speaker| match speaker {
            TranscriptSpeaker::You => "you".to_string(),
            TranscriptSpeaker::Others => "others".to_string(),
        }),
        speaker_label: line
            .speaker_label
            .as_deref()
            .map(|label| policy::truncate_chars(label, MAX_SPEAKER_LABEL_CHARS).0),
        text,
    }
}

async fn get_recording_transcript(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = calendar_tool_enabled(context) {
        return ret;
    }
    let input: GetRecordingTranscriptIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("recordingId", &input.recording_id) {
        return ret;
    }
    let database = context.database.clone();
    let recording_id = input.recording_id.clone();
    let recording = match crate::run_database_task(move || database.recording(&recording_id)).await
    {
        Ok(recording) => recording,
        Err(error) => return db_fail(error),
    };
    let Some(recording) = recording else {
        return refused("recording not found");
    };
    if !recording_event_visible(context, &recording).await {
        return refused("recording not found");
    }
    let database = context.database.clone();
    let recording_id = input.recording_id.clone();
    // Pure-DB read: works headlessly with no recording runtime.
    let transcript = match crate::run_database_task(move || {
        crate::services::recordings::recording_transcript(&database, &recording_id)
    })
    .await
    {
        Ok(transcript) => transcript,
        Err(error) => return refused(error.to_string()),
    };
    let total_lines = transcript.lines.len();
    let offset = offset_of(input.offset);
    let page_size = policy::transcript_page_size(input.limit);
    let mut lines: Vec<TranscriptLineView> = Vec::new();
    let mut used_chars = 0usize;
    let mut truncated = false;
    for line in transcript.lines.iter().skip(offset) {
        if lines.len() >= page_size {
            break;
        }
        let line_chars = line.text.chars().count();
        if used_chars.saturating_add(line_chars) > policy::MAX_TRANSCRIPT_CHARS {
            if lines.is_empty() {
                let text: String = line
                    .text
                    .chars()
                    .take(policy::MAX_TRANSCRIPT_CHARS)
                    .collect();
                lines.push(transcript_line_view(line, text));
            }
            truncated = true;
            break;
        }
        used_chars += line_chars;
        lines.push(transcript_line_view(line, line.text.clone()));
    }
    let next_offset_value = offset.saturating_add(lines.len());
    let has_more = next_offset_value < total_lines;
    let next_offset = has_more.then_some(next_offset_value);
    let count = lines.len() as i64;
    ok(
        GetRecordingTranscriptOut {
            recording_id: transcript.recording_id,
            title: recording.title,
            started_at: recording.started_at,
            speaker_labels: transcript.speaker_labels,
            lines,
            total_lines,
            has_more,
            next_offset,
            truncated,
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- get_meeting_context -----------------------------------------------------

fn status_str(status: SectionStatus) -> String {
    match status {
        SectionStatus::Ready => "ready".to_string(),
        SectionStatus::Limited => "limited".to_string(),
        SectionStatus::ScopeRequired => "scopeRequired".to_string(),
        SectionStatus::Unavailable => "unavailable".to_string(),
    }
}

/// Bounds one text field against both a per-field limit and the shared
/// response-wide character budget so even large meetings degrade via
/// truncation instead of failing host `TOOL_RESPONSE_MAX_BYTES`.
fn bound_with_budget(text: &str, item_limit: usize, remaining: &mut usize) -> (String, bool) {
    let cap = item_limit.min(*remaining);
    let (kept, cut) = policy::truncate_chars(text, cap);
    *remaining = remaining.saturating_sub(kept.chars().count());
    (kept, cut)
}

fn note_source_view(source: MeetingNoteSource, remaining: &mut usize) -> NoteSourceView {
    let (text, cut) = bound_with_budget(&source.text, CONTEXT_NOTE_ITEM_CHARS, remaining);
    NoteSourceView {
        note_id: source.note_id,
        title: bound_with_budget(&source.title, CONTEXT_SHORT_ITEM_CHARS, remaining).0,
        daily_date: source.daily_date,
        revision: source.revision,
        kind: match source.kind {
            MeetingSourceKind::Excerpt => "excerpt".to_string(),
            MeetingSourceKind::Reference => "reference".to_string(),
            MeetingSourceKind::LinkedNote => "linkedNote".to_string(),
        },
        text,
        truncated: source.truncated || cut,
        start: source.start,
        end: source.end,
    }
}

fn follow_through_view(record: FollowThroughRecord, remaining: &mut usize) -> FollowThroughView {
    let (text, cut) = bound_with_budget(&record.text, CONTEXT_NOTE_ITEM_CHARS, remaining);
    FollowThroughView {
        note_id: record.note_id,
        title: bound_with_budget(&record.title, CONTEXT_SHORT_ITEM_CHARS, remaining).0,
        daily_date: record.daily_date,
        revision: record.revision,
        date: record.date,
        text,
        truncated: record.truncated || cut,
        start: record.start,
        end: record.end,
    }
}

fn section_out<T, U>(section: MeetingSection<T>, mut map: impl FnMut(T) -> U) -> SectionOut<U>
where
    U: JsonSchema,
{
    SectionOut {
        status: status_str(section.status),
        items: section.items.into_iter().map(&mut map).collect(),
        omitted: section.omitted,
        message: section.message,
    }
}

fn meeting_context_out(ctx: crate::db::meetings::MeetingContext) -> GetMeetingContextOut {
    let mut remaining = CONTEXT_TOTAL_TEXT_CHARS;
    GetMeetingContextOut {
        reference: EventRefView::from(&ctx.reference),
        event: ctx
            .event
            .map(|event: MeetingEventSnapshot| EventSnapshotView {
                title: bound_with_budget(&event.title, CONTEXT_SHORT_ITEM_CHARS, &mut remaining).0,
                start: event.start,
                end: event.end,
                all_day: event.all_day,
                series_id: event.series_id,
                attendees: event.attendees,
                attendees_omitted: event.attendees_omitted,
                response_status: event.response_status,
                description: event.description.map(|text| {
                    bound_with_budget(&text, CONTEXT_SHORT_ITEM_CHARS, &mut remaining).0
                }),
            }),
        mail_scope: ctx.mail_scope,
        this_meeting: section_out(ctx.this_meeting, |source| {
            note_source_view(source, &mut remaining)
        }),
        previous_meetings: section_out(ctx.previous_meetings, |occurrence: MeetingOccurrence| {
            OccurrenceView {
                reference: EventRefView::from(&occurrence.reference),
                start: occurrence.start,
                date: occurrence.date,
                sources: occurrence
                    .sources
                    .into_iter()
                    .map(|source| note_source_view(source, &mut remaining))
                    .collect(),
            }
        }),
        series_notes: section_out(ctx.series_notes, |source| {
            note_source_view(source, &mut remaining)
        }),
        related_notes: section_out(ctx.related_notes, |source| {
            note_source_view(source, &mut remaining)
        }),
        conversations: section_out(ctx.conversations, |conv: MeetingConversation| {
            ConversationView {
                thread_id: conv.thread_id,
                account_id: conv.account_id,
                subject: bound_with_budget(&conv.subject, CONTEXT_SHORT_ITEM_CHARS, &mut remaining)
                    .0,
                last_message_at: conv.last_message_at,
                reason: match conv.reason {
                    ConversationReason::Origin => "origin".to_string(),
                    ConversationReason::Title => "title".to_string(),
                    ConversationReason::Attendees => "attendees".to_string(),
                },
                attendees: conv.attendees,
                related: conv.related,
                snippet: conv.snippet.map(|text| {
                    bound_with_budget(&text, CONTEXT_SHORT_ITEM_CHARS, &mut remaining).0
                }),
                unread: conv.unread,
            }
        }),
        commitments: section_out(ctx.commitments, |item: MeetingCommitment| CommitmentView {
            id: item.id,
            title: bound_with_budget(&item.title, CONTEXT_SHORT_ITEM_CHARS, &mut remaining).0,
            status: item.status,
            kind: item.kind,
            note_id: item.note_id,
            thread_id: item.thread_id,
            account_id: item.account_id,
            origin: match item.origin {
                CommitmentOrigin::MeetingNote => "meetingNote".to_string(),
                CommitmentOrigin::PreviousMeetingNote => "previousMeetingNote".to_string(),
                CommitmentOrigin::OriginConversation => "originConversation".to_string(),
                CommitmentOrigin::TitleConversation => "titleConversation".to_string(),
                CommitmentOrigin::AttendeeConversation => "attendeeConversation".to_string(),
            },
            candidate: item.candidate,
        }),
        promises: section_out(ctx.promises, |promise: MeetingPromise| PromiseView {
            message_id: promise.message_id,
            thread_id: promise.thread_id,
            account_id: promise.account_id,
            subject: bound_with_budget(&promise.subject, CONTEXT_SHORT_ITEM_CHARS, &mut remaining)
                .0,
            recipients: promise.recipients,
            excerpt: bound_with_budget(&promise.excerpt, CONTEXT_SHORT_ITEM_CHARS, &mut remaining)
                .0,
            sent_at: promise.sent_at,
        }),
        files: section_out(ctx.files, |file: MeetingFile| FileView {
            source: file.source,
            account_id: file.account_id,
            thread_id: file.thread_id,
            message_id: file.message_id,
            note_id: file.note_id,
            attachment_id: file.attachment_id,
            filename: file.filename,
            mime_type: file.mime_type,
            size: file.size,
            sent_at: file.sent_at,
            starred: file.starred,
            context_label: bound_with_budget(
                &file.context_label,
                CONTEXT_SHORT_ITEM_CHARS,
                &mut remaining,
            )
            .0,
        }),
        follow_through: section_out(ctx.follow_through, |record| {
            follow_through_view(record, &mut remaining)
        }),
    }
}

async fn get_meeting_context(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = calendar_tool_enabled(context) {
        return ret;
    }
    let input: GetMeetingContextIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("account", &input.account) {
        return ret;
    }
    if let Err(ret) = check_id("calendar", &input.calendar) {
        return ret;
    }
    if let Err(ret) = check_id("eventId", &input.event_id) {
        return ret;
    }
    if let Some(series) = &input.series {
        if let Err(ret) = check_id("series", series) {
            return ret;
        }
    }
    if !context.is_task_owner_visible(&input.account).await {
        return refused("account not visible");
    }
    let visible_mail = context.visible_account_ids().await;
    let visible_owners = context.visible_task_owner_ids().await;
    let include_notes = context.settings_snapshot().notes_enabled;
    let reference = NoteReference {
        version: 1,
        kind: "event".into(),
        id: input.event_id.clone(),
        account: Some(input.account.clone()),
        calendar: Some(input.calendar.clone()),
        note: None,
        contact: None,
        series: input.series.clone(),
    };
    let now = chrono::Utc::now();
    let database = context.database.clone();
    let ctx = match crate::run_database_task(move || {
        database.meeting_context_for_ai(
            &reference,
            &visible_mail,
            &visible_owners,
            include_notes,
            now,
        )
    })
    .await
    {
        Ok(ctx) => ctx,
        Err(error) => return db_fail(error),
    };
    let count = ctx.this_meeting.items.len() as i64;
    let out = meeting_context_out(ctx);
    ok(out, None, None, None, Some(count))
}

// ---- save_meeting_follow_through -------------------------------------------

async fn save_meeting_follow_through(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = calendar_tool_enabled(context) {
        return ret;
    }
    if let Err(ret) = notes_tool_enabled(context) {
        return ret;
    }
    let input: SaveMeetingFollowThroughIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = input.event_ref.check_ids() {
        return ret;
    }
    if !context
        .is_task_owner_visible(&input.event_ref.account)
        .await
    {
        return refused("account not visible");
    }
    if let Err(error) = policy::check_iso_date("date", &input.date) {
        return refused(error);
    }
    if input.items.len() > policy::MAX_FOLLOW_THROUGH_ITEMS {
        return refused(format!(
            "at most {} follow-through items per call",
            policy::MAX_FOLLOW_THROUGH_ITEMS
        ));
    }
    if let Err(ret) = check_id("destinationNoteId", &input.destination_note_id) {
        return ret;
    }
    if let Err(ret) = check_id("expectedRevision", &input.expected_revision) {
        return ret;
    }
    if let Err(ret) = check_id("operationId", &input.operation_id) {
        return ret;
    }
    if let Some(recording_id) = &input.recording_id {
        if let Err(ret) = check_id("recordingId", recording_id) {
            return ret;
        }
    }
    // Waiting items create standalone tasks: they need the tasks
    // toggle and a visible owner account each.
    let waiting_accounts: Vec<&str> = input
        .items
        .iter()
        .filter_map(FollowThroughItemIn::waiting_account)
        .collect();
    if !waiting_accounts.is_empty() {
        if !context.settings_snapshot().tasks_enabled {
            return refused("tasks are turned off in Settings → Connected Assistants");
        }
        for account in waiting_accounts {
            if let Err(ret) = check_id("accountId", account) {
                return ret;
            }
            if !context.is_task_owner_visible(account).await {
                return refused("account not visible");
            }
        }
    }
    if let Some(recording_id) = &input.recording_id {
        let database = context.database.clone();
        let recording_id = recording_id.clone();
        let recording =
            match crate::run_database_task(move || database.recording(&recording_id)).await {
                Ok(recording) => recording,
                Err(error) => return db_fail(error),
            };
        match recording {
            None => return refused("recording not found"),
            Some(recording) => {
                if !recording_event_visible(context, &recording).await {
                    return refused("recording not found");
                }
            }
        }
    }
    let accepted = AcceptedFollowThrough {
        date: input.date.clone(),
        meeting: input.meeting.clone(),
        summary: input.summary.clone(),
        items: input
            .items
            .iter()
            .map(FollowThroughItemIn::to_domain)
            .collect(),
        recording_id: input.recording_id.clone(),
        attach_transcript: input.attach_transcript.unwrap_or(false),
        date_format: Default::default(),
    };
    let reference = input.event_ref.reference();
    let destination = FollowThroughDestination {
        note_id: input.destination_note_id.clone(),
    };
    let visible_owners = context.visible_task_owner_ids().await;
    let expected_revision = input.expected_revision.clone();
    let operation_id = input.operation_id.clone();
    let database = context.database.clone();
    let save = match crate::run_database_task(move || {
        database.save_meeting_follow_through_for_ai(
            &reference,
            &destination,
            &expected_revision,
            &operation_id,
            &accepted,
            &visible_owners,
        )
    })
    .await
    {
        Ok(save) => save,
        Err(crate::AppError::Database(crate::db::DatabaseError::NotFound("Note"))) => {
            return refused("note not found");
        }
        Err(error) => return db_fail(error),
    };
    if !save.replayed {
        crate::services::kick_if_active(&context.database, context.replicated_sync.as_ref());
        emit_workspace_changed(&context.events, WorkspaceKind::Notes);
        if !save.task_ids.is_empty() || !save.waiting_task_ids.is_empty() {
            emit_workspace_changed(&context.events, WorkspaceKind::Tasks);
        }
        if let Some(recording) = &context.recording {
            recording.refresh_tray_for_review();
        }
    }
    ok(
        SaveMeetingFollowThroughOut {
            operation_id: save.operation_id.clone(),
            note_id: save.note.id.clone(),
            note_updated_at: save.note.updated_at.clone(),
            section: save.section.clone(),
            task_ids: save.task_ids.clone(),
            checklist_ids: save.checklist_ids.clone(),
            waiting_task_ids: save.waiting_task_ids.clone(),
            attachment_id: save.attachment_id.clone(),
            replayed: save.replayed,
        },
        Some(&input.event_ref.account),
        None,
        None,
        Some(1),
    )
}

impl serde::Serialize for EventRefIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("account", &self.account)?;
        map.serialize_entry("calendar", &self.calendar)?;
        map.serialize_entry("eventId", &self.event_id)?;
        if let Some(series) = &self.series {
            map.serialize_entry("series", series)?;
        }
        map.end()
    }
}

impl serde::Serialize for TaskRefIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        if let Some(note) = &self.note {
            map.serialize_entry("note", note)?;
        }
        map.end()
    }
}

impl serde::Serialize for FollowThroughItemIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            FollowThroughItemIn::Decision { text } => {
                map.serialize_entry("kind", "decision")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Task { text, origin } => {
                map.serialize_entry("kind", "task")?;
                map.serialize_entry("text", text)?;
                if let Some(origin) = origin {
                    map.serialize_entry("origin", origin)?;
                }
            }
            FollowThroughItemIn::Checklist { text } => {
                map.serialize_entry("kind", "checklist")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Action { text } => {
                map.serialize_entry("kind", "action")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Question { text } => {
                map.serialize_entry("kind", "question")?;
                map.serialize_entry("text", text)?;
            }
            FollowThroughItemIn::Link { task, title } => {
                map.serialize_entry("kind", "link")?;
                map.serialize_entry("task", task)?;
                map.serialize_entry("title", title)?;
            }
            FollowThroughItemIn::Waiting {
                text,
                follow_up,
                account_id,
            } => {
                map.serialize_entry("kind", "waiting")?;
                map.serialize_entry("text", text)?;
                map.serialize_entry("followUp", follow_up)?;
                map.serialize_entry("accountId", account_id)?;
            }
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::db::recordings::{NewRecording, TrackPatch, TrackState, TranscriptRow};
    use crate::models::Note;
    use crate::note_entities::NoteReference;
    use crate::recording::capture::Track;
    use crate::runtime_events::{AppEventSink, BroadcastEventSink, RuntimeEvent};
    use rmcp::model::ContentBlock;
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const VISIBLE: &str = "you@example.com";
    const HIDDEN: &str = "hidden@example.com";
    const CALONLY: &str = "calonly@example.com";
    const OP1: &str = "11111111-1111-4111-8111-111111111111";
    const OP2: &str = "22222222-2222-4222-8222-222222222222";
    const OP3: &str = "33333333-3333-4333-8333-333333333333";
    const OP4: &str = "44444444-4444-4444-8444-444444444444";

    fn new_db() -> Arc<crate::db::Database> {
        Arc::new(crate::db::Database::open_memory())
    }

    fn test_settings(access: McpAccessLevel, visible: Option<&[&str]>) -> McpSettings {
        McpSettings {
            enabled: true,
            access_level: access,
            visible_accounts: visible.map(|accounts| {
                accounts
                    .iter()
                    .map(|a| a.to_string())
                    .collect::<BTreeSet<_>>()
            }),
            ..Default::default()
        }
    }

    fn test_context(
        database: Arc<crate::db::Database>,
        settings: McpSettings,
        events: Option<Arc<dyn AppEventSink>>,
    ) -> ToolContext {
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(crate::scheduled_send::keychain_identity),
            accounts: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            database: database.clone(),
            root: std::env::temp_dir(),
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::default(),
        };
        ToolContext {
            database,
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            // Headless: no recording runtime. Transcript reads must
            // still succeed through the pure-DB service.
            recording: None,
            events,
            replicated_sync: None,
            settings: Arc::new(RwLock::new(settings)),
            client_name: Arc::new(RwLock::new("MeetingsTest".to_string())),
            client_version: Arc::new(RwLock::new("test".to_string())),
            session_id: "meetings-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(crate::mcp::host::SessionAuth::Interactive)),
        }
    }

    fn organized(database: Arc<crate::db::Database>) -> ToolContext {
        test_context(
            database,
            test_settings(McpAccessLevel::ReadOrganize, Some(&[VISIBLE])),
            None,
        )
    }

    async fn call(
        context: &ToolContext,
        name: &str,
        args: serde_json::Value,
    ) -> super::super::ToolReturn {
        let object = args.as_object().cloned().unwrap_or_default();
        dispatch(context, name, Some(object)).await
    }

    fn structured(ret: &super::super::ToolReturn) -> serde_json::Value {
        ret.result
            .structured_content
            .clone()
            .unwrap_or_else(|| panic!("expected structured content, got {:?}", ret.result))
    }

    fn error_text(ret: &super::super::ToolReturn) -> String {
        ret.result
            .content
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => text.text.clone(),
                other => format!("{other:?}"),
            })
            .collect::<Vec<String>>()
            .join("\n")
    }

    fn assert_refused(ret: &super::super::ToolReturn) {
        assert_eq!(ret.result.is_error, Some(true), "{}", error_text(ret));
    }

    fn assert_ok(ret: &super::super::ToolReturn) {
        assert_ne!(ret.result.is_error, Some(true), "{}", error_text(ret));
    }

    fn event_ref(account: &str, event_id: &str) -> NoteReference {
        NoteReference {
            version: 1,
            kind: "event".into(),
            id: event_id.into(),
            account: Some(account.into()),
            calendar: Some("work".into()),
            note: None,
            contact: None,
            series: None,
        }
    }

    fn seed_accounts(db: &crate::db::Database) {
        db.adopt_account(VISIBLE).unwrap();
        db.adopt_account(HIDDEN).unwrap();
        db.adopt_calendar_account(CALONLY).unwrap();
    }

    fn add_recording(
        db: &crate::db::Database,
        id: &str,
        event: Option<&NoteReference>,
        started_at: &str,
    ) {
        db.create_recording(&NewRecording {
            id,
            event_ref: event,
            title: "Weekly Sync",
            attendees: &[],
            started_at,
            audio_dir: "/audio/x",
            tracks: &[
                (Track::Mic, TrackState::Active),
                (Track::System, TrackState::Active),
            ],
        })
        .unwrap();
    }

    fn transcribe(
        db: &crate::db::Database,
        id: &str,
        rows: Vec<TranscriptRow>,
        speaker_labels: bool,
    ) {
        if speaker_labels {
            db.update_recording_track(
                id,
                Track::System,
                &TrackPatch {
                    first_frame_offset_ms: Some(10),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        db.save_transcript(id, &rows, "test-engine", "test-model", None)
            .unwrap();
    }

    fn row(
        track: Track,
        text: String,
        dropped_as_echo: bool,
        speaker_label: Option<String>,
    ) -> TranscriptRow {
        TranscriptRow {
            track,
            start_ms: 0,
            end_ms: 1000,
            text,
            rms: None,
            dropped_as_echo,
            speaker_label,
        }
    }

    fn daily_note(db: &crate::db::Database) -> Note {
        db.save_daily_note(
            "2026-11-16",
            &format!(
                "## Meetings\n\n- [9:30am]({}) for Sync\n  - Agenda\n",
                event_ref(VISIBLE, "evt-1").href().unwrap()
            ),
        )
        .unwrap()
        .unwrap()
    }

    fn save_args(note: &Note, operation_id: &str, items: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "eventRef": { "account": VISIBLE, "calendar": "work", "eventId": "evt-1" },
            "destinationNoteId": note.id,
            "expectedRevision": note.updated_at,
            "operationId": operation_id,
            "date": "2026-11-16",
            "meeting": "Sync",
            "items": items,
        })
    }

    fn drain_kinds(receiver: &mut tokio::sync::broadcast::Receiver<RuntimeEvent>) -> Vec<String> {
        let mut kinds = Vec::new();
        loop {
            match receiver.try_recv() {
                Ok(event) => {
                    assert_eq!(event.event, "workspace-data-changed");
                    kinds.push(
                        event.payload["kind"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    );
                }
                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                Err(error) => panic!("unexpected broadcast error: {error}"),
            }
        }
        kinds
    }

    #[tokio::test]
    async fn headless_transcript_reads_with_speakers_pagination_and_char_budget() {
        let db = new_db();
        seed_accounts(&db);
        add_recording(
            &db,
            "r1",
            Some(&event_ref(VISIBLE, "evt-1")),
            "2026-01-01T10:00:00Z",
        );
        transcribe(
            &db,
            "r1",
            vec![
                row(Track::Mic, "Hello from me".into(), false, None),
                row(
                    Track::System,
                    "Hello from them".into(),
                    false,
                    Some("Taylor".into()),
                ),
                row(Track::Mic, "echo echo".into(), true, None),
            ],
            true,
        );
        add_recording(&db, "r-huge", None, "2026-01-02T10:00:00Z");
        transcribe(
            &db,
            "r-huge",
            vec![row(Track::Mic, "x".repeat(70_000), false, None)],
            false,
        );
        add_recording(&db, "r-lines", None, "2026-01-03T10:00:00Z");
        transcribe(
            &db,
            "r-lines",
            (0..4)
                .map(|_| row(Track::Mic, "y".repeat(20_000), false, None))
                .collect(),
            false,
        );
        let context = test_context(
            db,
            test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE])),
            None,
        );

        let full = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r1" }),
        )
        .await;
        assert_ok(&full);
        let full = structured(&full);
        assert_eq!(full["recordingId"], "r1");
        assert_eq!(full["title"], "Weekly Sync");
        assert_eq!(full["speakerLabels"], true);
        assert_eq!(full["totalLines"], 2);
        let lines = full["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["speaker"], "you");
        assert_eq!(lines[0]["text"], "Hello from me");
        assert_eq!(lines[1]["speaker"], "others");
        assert_eq!(lines[1]["speakerLabel"], "Taylor");
        assert_eq!(full["hasMore"], false);
        assert_eq!(full["nextOffset"], serde_json::Value::Null);
        assert_eq!(full["truncated"], false);

        let page1 = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r1", "limit": 1, "offset": 0 }),
        )
        .await;
        assert_ok(&page1);
        let page1 = structured(&page1);
        assert_eq!(page1["lines"].as_array().unwrap().len(), 1);
        assert_eq!(page1["hasMore"], true);
        assert_eq!(page1["nextOffset"], 1);
        let page2 = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r1", "limit": 1, "offset": 1 }),
        )
        .await;
        assert_ok(&page2);
        let page2 = structured(&page2);
        assert_eq!(
            page2["lines"].as_array().unwrap()[0]["speakerLabel"],
            "Taylor"
        );
        assert_eq!(page2["hasMore"], false);

        // A single line over the character budget truncates to the budget.
        let huge = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r-huge" }),
        )
        .await;
        assert_ok(&huge);
        let huge = structured(&huge);
        assert_eq!(huge["truncated"], true);
        assert_eq!(huge["hasMore"], false);
        assert_eq!(huge["nextOffset"], serde_json::Value::Null);
        assert_eq!(
            huge["lines"][0]["text"].as_str().unwrap().chars().count(),
            60_000
        );

        // The budget stops on a line boundary with more to page to.
        let lines_page = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r-lines", "limit": 500 }),
        )
        .await;
        assert_ok(&lines_page);
        let lines_page = structured(&lines_page);
        assert_eq!(lines_page["lines"].as_array().unwrap().len(), 3);
        assert_eq!(lines_page["totalLines"], 4);
        assert_eq!(lines_page["truncated"], true);
        assert_eq!(lines_page["hasMore"], true);
        assert_eq!(lines_page["nextOffset"], 3);
        let rest = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r-lines", "offset": 3 }),
        )
        .await;
        assert_ok(&rest);
        let rest = structured(&rest);
        assert_eq!(rest["lines"].as_array().unwrap().len(), 1);
        assert_eq!(rest["hasMore"], false);
        assert_eq!(rest["truncated"], false);
    }

    fn recording_ids(page: &serde_json::Value) -> Vec<&str> {
        page["recordings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["id"].as_str())
            .collect()
    }

    #[tokio::test]
    async fn list_recordings_event_and_recent_modes_hide_hidden_accounts() {
        let db = new_db();
        seed_accounts(&db);
        add_recording(
            &db,
            "r-old-visible",
            Some(&event_ref(VISIBLE, "evt-1")),
            "2026-01-01T10:00:00Z",
        );
        add_recording(
            &db,
            "r-hidden",
            Some(&event_ref(HIDDEN, "evt-9")),
            "2026-01-02T10:00:00Z",
        );
        add_recording(&db, "r-adhoc", None, "2026-01-03T10:00:00Z");
        add_recording(
            &db,
            "r-new-visible",
            Some(&event_ref(VISIBLE, "evt-2")),
            "2026-01-04T10:00:00Z",
        );
        add_recording(
            &db,
            "r-cal",
            Some(&event_ref(CALONLY, "evt-c")),
            "2026-01-05T10:00:00Z",
        );
        let context = test_context(
            db.clone(),
            test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE])),
            None,
        );

        // Recent mode: hidden mail and hidden calendar-only recordings
        // are filtered in SQL, so pages stay full and exact.
        let page1 = call(
            &context,
            "list_recordings",
            serde_json::json!({ "limit": 2, "offset": 0 }),
        )
        .await;
        assert_ok(&page1);
        let page1 = structured(&page1);
        assert_eq!(recording_ids(&page1), ["r-new-visible", "r-adhoc"]);
        assert_eq!(page1["hasMore"], true);
        assert_eq!(page1["recordings"][0]["eventRef"]["account"], VISIBLE);
        assert_eq!(page1["recordings"][1]["eventRef"], serde_json::Value::Null);
        let page2 = call(
            &context,
            "list_recordings",
            serde_json::json!({ "limit": 2, "offset": 2 }),
        )
        .await;
        assert_ok(&page2);
        let page2 = structured(&page2);
        assert_eq!(recording_ids(&page2), ["r-old-visible"]);
        assert_eq!(page2["hasMore"], false);

        // Event mode for a visible account lists that occurrence only.
        let by_event = call(
            &context,
            "list_recordings",
            serde_json::json!({ "eventRef": { "account": VISIBLE, "calendar": "work", "eventId": "evt-1" } }),
        )
        .await;
        assert_ok(&by_event);
        let by_event = structured(&by_event);
        assert_eq!(recording_ids(&by_event), ["r-old-visible"]);
        assert_eq!(by_event["hasMore"], false);

        // Hidden accounts refuse in both modes.
        let hidden_event = call(
            &context,
            "list_recordings",
            serde_json::json!({ "eventRef": { "account": HIDDEN, "calendar": "work", "eventId": "evt-9" } }),
        )
        .await;
        assert_refused(&hidden_event);
        let calonly_hidden = call(
            &context,
            "list_recordings",
            serde_json::json!({ "eventRef": { "account": CALONLY, "calendar": "work", "eventId": "evt-c" } }),
        )
        .await;
        assert_refused(&calonly_hidden);

        // A calendar-only account becomes visible through the stored
        // selection (is_task_owner_visible covers calendar owners).
        let cal_context = test_context(
            db,
            test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE, CALONLY])),
            None,
        );
        let cal_event = call(
            &cal_context,
            "list_recordings",
            serde_json::json!({ "eventRef": { "account": CALONLY, "calendar": "work", "eventId": "evt-c" } }),
        )
        .await;
        assert_ok(&cal_event);
        assert_eq!(recording_ids(&structured(&cal_event)), ["r-cal"]);
    }

    #[tokio::test]
    async fn hidden_recording_transcript_context_and_missing_refuse_as_not_found() {
        let db = new_db();
        seed_accounts(&db);
        add_recording(
            &db,
            "r-hidden",
            Some(&event_ref(HIDDEN, "evt-9")),
            "2026-01-01T10:00:00Z",
        );
        transcribe(
            &db,
            "r-hidden",
            vec![row(Track::Mic, "secret words".into(), false, None)],
            false,
        );
        let context = test_context(
            db,
            test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE])),
            None,
        );

        let hidden = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "r-hidden" }),
        )
        .await;
        assert_refused(&hidden);
        assert!(
            error_text(&hidden).contains("recording not found"),
            "{}",
            error_text(&hidden)
        );
        assert!(!error_text(&hidden).contains("secret words"));

        let missing = call(
            &context,
            "get_recording_transcript",
            serde_json::json!({ "recordingId": "no-such-recording" }),
        )
        .await;
        assert_refused(&missing);
        assert!(error_text(&missing).contains("recording not found"));

        let hidden_context = call(
            &context,
            "get_meeting_context",
            serde_json::json!({ "account": HIDDEN, "calendar": "work", "eventId": "evt-9" }),
        )
        .await;
        assert_refused(&hidden_context);
    }

    fn schedule_event(id: &str, account: &str) -> crate::models::ScheduleEvent {
        serde_json::from_value(serde_json::json!({
            "id": id, "seriesId": null, "accountId": account, "calendarId": "work",
            "title": "Weekly", "start": "2026-11-16T15:00:00Z", "end": "2026-11-16T16:00:00Z",
            "allDay": false, "attendees": ["taylor@example.org"], "attendeeResponses": {},
            "canRespond": false, "canEdit": true
        }))
        .unwrap()
    }

    fn seed_context_db() -> (Arc<crate::db::Database>, Note, Note) {
        let db = new_db();
        seed_accounts(&db);
        db.adopt_calendar_account(VISIBLE).unwrap();
        db.cache_note_events(VISIBLE, &[], "", "", &[schedule_event("evt-1", VISIBLE)])
            .unwrap();
        let visible = db
            .save_daily_note(
                "2026-11-16",
                &format!(
                    "## Meetings\n\n- [3pm]({})\n  - Current visible notes\n  - ( ) Visible task\n",
                    event_ref(VISIBLE, "evt-1").href().unwrap()
                ),
            )
            .unwrap()
            .unwrap();
        let secret = db
            .create_note(
                "Secret current",
                &format!(
                    "- [3pm]({})\n  - Current secret notes\n",
                    event_ref(VISIBLE, "evt-1").href().unwrap()
                ),
            )
            .unwrap();
        db.set_note_exclude_from_ai(&secret.id, true).unwrap();
        // Mail on the visible account and a newer thread on the hidden one.
        let visible_msg = {
            let mut m = crate::db::test_support::message(
                "m-visible",
                "t-visible",
                "2026-11-14T10:00:00Z",
                "Body",
            );
            m.subject = "Weekly sync".into();
            m.from = "Taylor <taylor@example.org>".into();
            m.to = vec![VISIBLE.into()];
            m
        };
        db.upsert_thread(VISIBLE, &[visible_msg]).unwrap();
        let hidden_msg = {
            let mut m = crate::db::test_support::message(
                "m-hidden",
                "t-hidden",
                "2026-11-15T10:00:00Z",
                "Body",
            );
            m.subject = "Weekly sync".into();
            m.from = "Taylor <taylor@example.org>".into();
            m.to = vec![HIDDEN.into()];
            m
        };
        db.upsert_thread(HIDDEN, &[hidden_msg]).unwrap();
        (db, visible, secret)
    }

    #[tokio::test]
    async fn meeting_context_strips_excluded_and_scopes_mail_to_visible() {
        let (db, visible, _secret) = seed_context_db();
        let context = test_context(
            db,
            test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE])),
            None,
        );
        let ret = call(
            &context,
            "get_meeting_context",
            serde_json::json!({ "account": VISIBLE, "calendar": "work", "eventId": "evt-1" }),
        )
        .await;
        assert_ok(&ret);
        let out = structured(&ret);
        assert_eq!(out["mailScope"], serde_json::json!([VISIBLE]));
        assert_eq!(out["event"]["title"], "Weekly");
        let this_ids: Vec<&str> = out["thisMeeting"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["noteId"].as_str())
            .collect();
        assert_eq!(this_ids, [visible.id.as_str()]);
        let titles: Vec<&str> = out["commitments"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["title"].as_str())
            .collect();
        assert!(titles.contains(&"Visible task"), "{titles:?}");
        let thread_ids: Vec<&str> = out["conversations"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["threadId"].as_str())
            .collect();
        assert!(
            thread_ids.contains(&format!("{VISIBLE}:t-visible").as_str()),
            "{thread_ids:?}"
        );
        assert!(!thread_ids.contains(&format!("{HIDDEN}:t-hidden").as_str()));
        let serialized = serde_json::to_string(&out).unwrap();
        assert!(!serialized.contains("secret"), "{serialized}");
        assert!(!serialized.contains("Secret"), "{serialized}");
    }

    #[tokio::test]
    async fn meeting_context_with_notes_off_unavailable_sections_and_no_note_items() {
        let (db, _visible, _secret) = seed_context_db();
        let mut settings = test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE]));
        settings.notes_enabled = false;
        let context = test_context(db, settings, None);
        let ret = call(
            &context,
            "get_meeting_context",
            serde_json::json!({ "account": VISIBLE, "calendar": "work", "eventId": "evt-1" }),
        )
        .await;
        assert_ok(&ret);
        let out = structured(&ret);
        for section in [
            "thisMeeting",
            "previousMeetings",
            "seriesNotes",
            "relatedNotes",
            "followThrough",
        ] {
            assert_eq!(out[section]["status"], "unavailable", "{section}: {out}");
            assert_eq!(
                out[section]["items"].as_array().unwrap().len(),
                0,
                "{section}"
            );
            assert!(
                out[section]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("turned off"),
                "{section}: {out}"
            );
        }
        assert_eq!(out["event"]["title"], "Weekly");
        assert!(out["commitments"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["noteId"] == serde_json::Value::Null));
        let serialized = serde_json::to_string(&out).unwrap();
        assert!(
            !serialized.contains("Current visible notes"),
            "{serialized}"
        );
        assert!(!serialized.contains("Visible task"), "{serialized}");
    }

    #[tokio::test]
    async fn save_follow_through_happy_replay_waiting_and_workspace_events() {
        let db = new_db();
        seed_accounts(&db);
        let daily = daily_note(&db);
        let sink = BroadcastEventSink::new();
        let mut receiver = sink.subscribe();
        let events: Option<Arc<dyn AppEventSink>> = Some(Arc::new(sink));
        let context = test_context(
            db.clone(),
            test_settings(McpAccessLevel::ReadOrganize, Some(&[VISIBLE])),
            events,
        );

        let args = save_args(
            &daily,
            OP1,
            serde_json::json!([
                { "kind": "task", "text": "Send the deck" },
                { "kind": "decision", "text": "Ship on Friday" }
            ]),
        );
        let saved = call(&context, "save_meeting_follow_through", args.clone()).await;
        assert_ok(&saved);
        let saved = structured(&saved);
        assert_eq!(saved["operationId"], OP1);
        assert_eq!(saved["noteId"], daily.id.as_str());
        assert_eq!(saved["replayed"], false);
        assert_eq!(saved["taskIds"].as_array().unwrap().len(), 1);
        assert_eq!(saved["checklistIds"].as_array().unwrap().len(), 0);
        assert_eq!(saved["waitingTaskIds"].as_array().unwrap().len(), 0);
        assert!(saved["section"]
            .as_str()
            .unwrap()
            .contains("Ship on Friday"));
        assert_eq!(drain_kinds(&mut receiver), ["notes", "tasks"]);

        // Idempotent replay: same operationId, no new write, no events.
        let replayed = call(&context, "save_meeting_follow_through", args).await;
        assert_ok(&replayed);
        let replayed = structured(&replayed);
        assert_eq!(replayed["replayed"], true);
        assert_eq!(replayed["noteUpdatedAt"], saved["noteUpdatedAt"]);
        assert!(drain_kinds(&mut receiver).is_empty());
        let body = db.get_note(&daily.id).unwrap().unwrap().body;
        assert_eq!(body.matches("threestrands-follow-through").count(), 1);

        // A waiting item creates its standalone task for a visible owner.
        let fresh = db.get_note(&daily.id).unwrap().unwrap();
        let waiting_args = save_args(
            &fresh,
            OP2,
            serde_json::json!([
                { "kind": "waiting", "text": "Dana to reply", "followUp": "2026-12-01", "accountId": VISIBLE }
            ]),
        );
        let waiting = call(&context, "save_meeting_follow_through", waiting_args).await;
        assert_ok(&waiting);
        let waiting = structured(&waiting);
        assert_eq!(waiting["waitingTaskIds"].as_array().unwrap().len(), 1);
        assert_eq!(drain_kinds(&mut receiver), ["notes", "tasks"]);

        // A decision-only save emits Notes but not Tasks.
        let fresh = db.get_note(&daily.id).unwrap().unwrap();
        let decision_args = save_args(
            &fresh,
            OP3,
            serde_json::json!([{ "kind": "decision", "text": "Ship on Friday" }]),
        );
        let decision = call(&context, "save_meeting_follow_through", decision_args).await;
        assert_ok(&decision);
        assert_eq!(drain_kinds(&mut receiver), ["notes"]);
    }

    #[tokio::test]
    async fn save_follow_through_refusals_cover_access_notes_tasks_recording_and_bounds() {
        let db = new_db();
        seed_accounts(&db);
        let daily = daily_note(&db);
        let secret = db
            .create_note(
                "Secret dest",
                &format!(
                    "- [9:30am]({}) for Sync\n  - Secret agenda\n",
                    event_ref(VISIBLE, "evt-1").href().unwrap()
                ),
            )
            .unwrap();
        db.set_note_exclude_from_ai(&secret.id, true).unwrap();
        let trashed = db.create_note("Trashed dest", "body").unwrap();
        db.trash_note(&trashed.id).unwrap();
        add_recording(
            &db,
            "r-hidden",
            Some(&event_ref(HIDDEN, "evt-9")),
            "2026-01-01T10:00:00Z",
        );
        let decision = serde_json::json!([{ "kind": "decision", "text": "Ship on Friday" }]);

        // ReadOnly refuses the write tool.
        let readonly = test_context(
            db.clone(),
            test_settings(McpAccessLevel::ReadOnly, Some(&[VISIBLE])),
            None,
        );
        let ret = call(
            &readonly,
            "save_meeting_follow_through",
            save_args(&daily, OP1, decision.clone()),
        )
        .await;
        assert_refused(&ret);

        let context = organized(db.clone());

        // Excluded, trashed, and missing destinations are identical.
        for (note_id, op) in [
            (secret.id.as_str(), OP1),
            (trashed.id.as_str(), OP2),
            ("no-such-note", OP3),
        ] {
            let mut args = save_args(&daily, op, decision.clone());
            args["destinationNoteId"] = serde_json::json!(note_id);
            let ret = call(&context, "save_meeting_follow_through", args).await;
            assert_refused(&ret);
            assert!(
                error_text(&ret).contains("note not found"),
                "{note_id}: {}",
                error_text(&ret)
            );
            assert!(!error_text(&ret).contains("Secret agenda"), "{note_id}");
        }

        // Replay after the destination is later excluded also refuses.
        let good = save_args(&daily, OP4, decision.clone());
        let saved = call(&context, "save_meeting_follow_through", good.clone()).await;
        assert_ok(&saved);
        db.set_note_exclude_from_ai(&daily.id, true).unwrap();
        let replay = call(&context, "save_meeting_follow_through", good).await;
        assert_refused(&replay);
        assert!(
            error_text(&replay).contains("note not found"),
            "{}",
            error_text(&replay)
        );
        db.set_note_exclude_from_ai(&daily.id, false).unwrap();
        let fresh = db.get_note(&daily.id).unwrap().unwrap();

        // Hidden waiting-task owner refuses.
        let waiting_hidden = save_args(
            &fresh,
            OP1,
            serde_json::json!([
                { "kind": "waiting", "text": "Dana to reply", "followUp": "2026-12-01", "accountId": HIDDEN }
            ]),
        );
        // OP1 was consumed by the refused excluded-destination attempt
        // only if it saved; refusals write no receipt, so reuse is safe.
        let ret = call(&context, "save_meeting_follow_through", waiting_hidden).await;
        assert_refused(&ret);

        // tasks_enabled = false refuses waiting items (but not decisions).
        let mut no_tasks = test_settings(McpAccessLevel::ReadOrganize, Some(&[VISIBLE]));
        no_tasks.tasks_enabled = false;
        let no_tasks_context = test_context(db.clone(), no_tasks, None);
        let waiting = save_args(
            &fresh,
            OP2,
            serde_json::json!([
                { "kind": "waiting", "text": "Dana to reply", "followUp": "2026-12-01", "accountId": VISIBLE }
            ]),
        );
        let ret = call(&no_tasks_context, "save_meeting_follow_through", waiting).await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("tasks are turned off"),
            "{}",
            error_text(&ret)
        );

        // Hidden or missing recording ids refuse as not found.
        for recording_id in ["r-hidden", "no-such-recording"] {
            let mut args = save_args(&fresh, OP3, decision.clone());
            args["recordingId"] = serde_json::json!(recording_id);
            let ret = call(&context, "save_meeting_follow_through", args).await;
            assert_refused(&ret);
            assert!(
                error_text(&ret).contains("recording not found"),
                "{recording_id}: {}",
                error_text(&ret)
            );
        }

        // Bad date and too many items refuse.
        let mut bad_date = save_args(&fresh, OP1, decision.clone());
        bad_date["date"] = serde_json::json!("2026-13-40");
        let ret = call(&context, "save_meeting_follow_through", bad_date).await;
        assert_refused(&ret);
        assert!(error_text(&ret).contains("date"), "{}", error_text(&ret));

        let many: Vec<serde_json::Value> = (0..51)
            .map(|i| serde_json::json!({ "kind": "decision", "text": format!("Decision {i}") }))
            .collect();
        let too_many = save_args(&fresh, OP2, serde_json::json!(many));
        let ret = call(&context, "save_meeting_follow_through", too_many).await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("at most 50"),
            "{}",
            error_text(&ret)
        );

        // Hidden event account refuses before any write.
        let mut hidden_event = save_args(&fresh, OP3, decision.clone());
        hidden_event["eventRef"]["account"] = serde_json::json!(HIDDEN);
        let ret = call(&context, "save_meeting_follow_through", hidden_event).await;
        assert_refused(&ret);
    }

    #[tokio::test]
    async fn calendar_disabled_refuses_all_four_tools() {
        let db = new_db();
        seed_accounts(&db);
        let daily = daily_note(&db);
        let mut settings = test_settings(McpAccessLevel::ReadOrganize, Some(&[VISIBLE]));
        settings.calendar_enabled = false;
        let context = test_context(db, settings, None);
        let calls: [(&str, serde_json::Value); 4] = [
            ("list_recordings", serde_json::json!({})),
            (
                "get_recording_transcript",
                serde_json::json!({ "recordingId": "r1" }),
            ),
            (
                "get_meeting_context",
                serde_json::json!({ "account": VISIBLE, "calendar": "work", "eventId": "evt-1" }),
            ),
            (
                "save_meeting_follow_through",
                save_args(
                    &daily,
                    OP1,
                    serde_json::json!([{ "kind": "decision", "text": "Ship" }]),
                ),
            ),
        ];
        for (name, args) in calls {
            let ret = call(&context, name, args).await;
            assert_refused(&ret);
            assert!(
                error_text(&ret).contains("calendar is turned off"),
                "{name}: {}",
                error_text(&ret)
            );
        }
    }

    #[test]
    fn context_budget_caps_total_text_and_speaker_labels() {
        let mut remaining = 100usize;
        let (first, cut1) = bound_with_budget(&"a".repeat(80), 4_000, &mut remaining);
        assert_eq!(first.len(), 80);
        assert!(!cut1);
        assert_eq!(remaining, 20);
        let (second, cut2) = bound_with_budget(&"b".repeat(80), 4_000, &mut remaining);
        assert_eq!(second.len(), 20);
        assert!(cut2);
        assert_eq!(remaining, 0);
        let (third, cut3) = bound_with_budget("c", 4_000, &mut remaining);
        assert!(third.is_empty());
        assert!(cut3);

        let line = RecordingTranscriptLine {
            start_ms: 0,
            end_ms: 1000,
            speaker: Some(TranscriptSpeaker::Others),
            speaker_label: Some("S".repeat(300)),
            text: "hi".into(),
        };
        let view = transcript_line_view(&line, "hi".into());
        assert_eq!(
            view.speaker_label.unwrap().chars().count(),
            MAX_SPEAKER_LABEL_CHARS
        );
    }

    #[test]
    fn event_snapshot_view_omits_source_message_id() {
        let schema = serde_json::to_string(&output_schema::<EventSnapshotView>()).unwrap();
        assert!(!schema.contains("sourceMessageId"), "{schema}");
    }
}
