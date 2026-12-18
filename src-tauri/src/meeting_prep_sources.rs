//! Selects meeting preparation sources and builds the preview and AI payload.

use crate::{
    ai::manifest::{PreparedContext, SourceScope},
    db::{
        meetings::{MeetingContext, MeetingEventSnapshot, MeetingNoteSource},
        serialization_error, DatabaseError, DbResult,
    },
    meeting_policy as policy,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// Explicit user source selection for one AI meeting preparation brief.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingPrepSelection {
    pub note_ids: Option<Vec<String>>,
    pub thread_ids: Option<Vec<String>>,
    pub include_invite_description: Option<bool>,
    pub include_commitments: Option<bool>,
    pub include_promises: Option<bool>,
    pub include_files: Option<bool>,
}

/// One candidate source in a meeting AI source preview manifest.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingPrepSourceItem {
    pub source_id: String,
    pub kind: String,
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub revision: String,
    pub characters: usize,
    pub truncated: bool,
    pub selected: bool,
    pub excluded_by_note_setting: bool,
}

/// Native preview of the exact bounded sources that would enter a meeting AI request.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSourcePreview {
    pub payload_revision: String,
    pub sources: Vec<MeetingPrepSourceItem>,
    pub excluded_note_titles: Vec<String>,
    pub total_selected_characters: usize,
    pub budget_characters: usize,
    pub over_budget: bool,
}

pub(crate) fn bound_chars(text: &str, max_chars: usize) -> (String, bool) {
    let mut out = String::new();
    let mut count = 0;
    for ch in text.chars() {
        if count >= max_chars {
            return (out, true);
        }
        out.push(ch);
        count += 1;
    }
    (out, false)
}

pub(crate) struct ThreadAiExcerpt {
    pub(crate) text: String,
    pub(crate) revision: String,
    pub(crate) truncated: bool,
}

/// The SQLite-supplied facts the pure preview assembly needs: which notes
/// are excluded from AI, and one excerpt per conversation in
/// `ctx.conversations.items`, in the same order.
pub(crate) struct AiPreviewInputs {
    pub(crate) excluded_note_ids: HashSet<String>,
    pub(crate) thread_excerpts: Vec<ThreadAiExcerpt>,
}

/// Keep the first occurrence of each note so its most direct category supplies
/// the preview label and the default selection.
pub(crate) fn note_candidates(
    ctx: &MeetingContext,
) -> Vec<(&MeetingNoteSource, &'static str, bool)> {
    let mut candidates = Vec::new();
    candidates.extend(
        ctx.this_meeting
            .items
            .iter()
            .map(|note| (note, "This meeting", true)),
    );
    for occurrence in &ctx.previous_meetings.items {
        candidates.extend(
            occurrence
                .sources
                .iter()
                .map(|note| (note, "Previous meeting", true)),
        );
    }
    candidates.extend(
        ctx.series_notes
            .items
            .iter()
            .map(|note| (note, "Series note", true)),
    );
    candidates.extend(
        ctx.related_notes
            .items
            .iter()
            .enumerate()
            .map(|(idx, note)| (note, "Related note", idx < 3)),
    );
    let mut seen = HashSet::new();
    candidates.retain(|(note, _, _)| seen.insert(note.note_id.as_str()));
    candidates
}

#[derive(Default)]
struct PreviewSources {
    items: Vec<MeetingPrepSourceItem>,
    selected: Vec<Value>,
    total_characters: usize,
}

impl PreviewSources {
    fn push(&mut self, item: MeetingPrepSourceItem, payload: impl FnOnce(&str) -> Value) {
        if item.selected {
            self.total_characters += item.characters;
            self.selected.push(payload(&item.source_id));
        }
        self.items.push(item);
    }
}

/// Purely selects the meeting AI sources from the read context and inputs,
/// accounts for the character budget, and serializes the exact outbound
/// payload. Source order is invite description, notes, conversations,
/// promises, commitments, then files. An explicit note/thread selection
/// replaces the defaults and is not capped by count or budget — the
/// preview still reports the over-budget total — but a note with
/// `exclude_from_ai` is never selected, and neither is a commitment or
/// file sourced from such a note.
pub(crate) fn assemble_meeting_source_preview(
    snapshot: &MeetingEventSnapshot,
    ctx: &MeetingContext,
    inputs: &AiPreviewInputs,
    selection: Option<&MeetingPrepSelection>,
) -> DbResult<(MeetingSourcePreview, PreparedContext)> {
    let explicit_notes: Option<HashSet<&str>> = selection
        .and_then(|sel| sel.note_ids.as_ref())
        .map(|ids| ids.iter().map(String::as_str).collect());
    let explicit_threads: Option<HashSet<&str>> = selection
        .and_then(|sel| sel.thread_ids.as_ref())
        .map(|ids| ids.iter().map(String::as_str).collect());
    let include_desc = selection
        .and_then(|sel| sel.include_invite_description)
        .unwrap_or(true);
    let include_commitments = selection
        .and_then(|sel| sel.include_commitments)
        .unwrap_or(true);
    let include_promises = selection
        .and_then(|sel| sel.include_promises)
        .unwrap_or(true);
    let include_files = selection.and_then(|sel| sel.include_files).unwrap_or(true);

    let mut sources = PreviewSources::default();
    let mut excluded_note_titles = Vec::new();

    // 1. Invite description (if present).
    if let Some(description) = snapshot.description.as_deref().filter(|d| !d.is_empty()) {
        let chars = description.chars().count();
        let source_id = "event:description".to_string();
        let revision = format!("{}:{}", snapshot.start, snapshot.end);
        let item = MeetingPrepSourceItem {
            source_id,
            kind: "event".into(),
            id: ctx.reference.id.clone(),
            title: "Calendar invite description".into(),
            detail: None,
            revision,
            characters: chars,
            truncated: false,
            selected: include_desc,
            excluded_by_note_setting: false,
        };
        sources.push(item, |source_id| {
            serde_json::json!({
                "sourceId": source_id,
                "kind": "event",
                "title": snapshot.title,
                "text": description,
            })
        });
    }

    // 2. Candidate notes (this meeting, previous meetings, series notes, related notes).
    let mut selected_notes = 0usize;
    for (note_src, label, default_pick) in note_candidates(ctx) {
        let excluded = inputs.excluded_note_ids.contains(&note_src.note_id);
        let (text, truncated) = bound_chars(&note_src.text, policy::MAX_AI_PREP_NOTE_CHARS);
        let chars = text.chars().count();
        if excluded {
            excluded_note_titles.push(note_src.title.clone());
        }
        let want = if excluded {
            false
        } else if let Some(explicit) = &explicit_notes {
            explicit.contains(note_src.note_id.as_str())
        } else {
            default_pick
                && selected_notes < policy::MAX_AI_PREP_NOTES
                && sources.total_characters + chars <= policy::MAX_AI_PREP_TOTAL_CHARS
        };
        let source_id = format!("note:{}", note_src.note_id);
        selected_notes += usize::from(want);
        let item = MeetingPrepSourceItem {
            source_id,
            kind: "note".into(),
            id: note_src.note_id.clone(),
            title: note_src
                .daily_date
                .clone()
                .unwrap_or_else(|| note_src.title.clone()),
            detail: Some(label.into()),
            revision: note_src.revision.clone(),
            characters: chars,
            truncated: truncated || note_src.truncated,
            selected: want,
            excluded_by_note_setting: excluded,
        };
        sources.push(item, |source_id| {
            serde_json::json!({
                "sourceId": source_id,
                "kind": "note",
                "category": label,
                "title": note_src.title,
                "dailyDate": note_src.daily_date,
                "text": text,
            })
        });
    }

    // 3. Candidate conversations (related first, fallback to top 5 recent attendee threads).
    let any_related = ctx.conversations.items.iter().any(|item| item.related);
    let mut selected_threads = 0usize;
    for (idx, (conv, excerpt)) in ctx
        .conversations
        .items
        .iter()
        .zip(&inputs.thread_excerpts)
        .enumerate()
    {
        let text = if excerpt.text.is_empty() {
            conv.snippet.as_deref().unwrap_or_default()
        } else {
            &excerpt.text
        };
        let chars = text.chars().count();
        let default_pick = if any_related { conv.related } else { idx < 5 };
        let want = if let Some(explicit) = &explicit_threads {
            explicit.contains(conv.thread_id.as_str())
        } else {
            default_pick
                && selected_threads < policy::MAX_AI_PREP_THREADS
                && sources.total_characters + chars <= policy::MAX_AI_PREP_TOTAL_CHARS
        };
        let source_id = format!("thread:{}", conv.thread_id);
        selected_threads += usize::from(want);
        let item = MeetingPrepSourceItem {
            source_id,
            kind: "conversation".into(),
            id: conv.thread_id.clone(),
            title: if conv.subject.trim().is_empty() {
                "(No subject)".into()
            } else {
                conv.subject.clone()
            },
            detail: Some(conv.last_message_at.clone()),
            revision: if excerpt.revision.is_empty() {
                conv.last_message_at.clone()
            } else {
                excerpt.revision.clone()
            },
            characters: chars,
            truncated: excerpt.truncated,
            selected: want,
            excluded_by_note_setting: false,
        };
        sources.push(item, |source_id| {
            serde_json::json!({
                "sourceId": source_id,
                "kind": "conversation",
                "subject": conv.subject,
                "lastMessageAt": conv.last_message_at,
                "attendees": conv.attendees,
                "text": text,
            })
        });
    }

    // 4. Open email promises.
    for promise in ctx.promises.items.iter().take(policy::MAX_AI_PREP_PROMISES) {
        let chars = promise.excerpt.chars().count();
        let source_id = format!("promise:{}", promise.thread_id);
        let item = MeetingPrepSourceItem {
            source_id,
            kind: "promise".into(),
            id: promise.thread_id.clone(),
            title: promise.excerpt.clone(),
            detail: Some(promise.subject.clone()),
            revision: promise.sent_at.clone(),
            characters: chars,
            truncated: false,
            selected: include_promises,
            excluded_by_note_setting: false,
        };
        sources.push(item, |source_id| {
            serde_json::json!({
                "sourceId": source_id,
                "kind": "promise",
                "subject": promise.subject,
                "sentAt": promise.sent_at,
                "text": promise.excerpt,
            })
        });
    }

    // 5. Open commitments (excluding those sourced solely from an excluded note).
    for commitment in ctx
        .commitments
        .items
        .iter()
        .take(policy::MAX_AI_PREP_COMMITMENTS)
    {
        let excluded = commitment
            .note_id
            .as_deref()
            .is_some_and(|note_id| inputs.excluded_note_ids.contains(note_id));
        let want = include_commitments && !excluded;
        let chars = commitment.title.chars().count();
        let source_id = format!("task:{}", commitment.id);
        let item = MeetingPrepSourceItem {
            source_id,
            kind: "commitment".into(),
            id: commitment.id.clone(),
            title: commitment.title.clone(),
            detail: Some(commitment.kind.clone()),
            revision: commitment.status.clone(),
            characters: chars,
            truncated: false,
            selected: want,
            excluded_by_note_setting: excluded,
        };
        sources.push(item, |source_id| {
            serde_json::json!({
                "sourceId": source_id,
                "kind": "commitment",
                "taskKind": commitment.kind,
                "candidate": commitment.candidate,
                "text": commitment.title,
            })
        });
    }

    // 6. File names & metadata only (never attachment bytes).
    for file in ctx.files.items.iter().take(policy::MAX_AI_PREP_FILES) {
        let excluded = file
            .note_id
            .as_deref()
            .is_some_and(|note_id| inputs.excluded_note_ids.contains(note_id));
        let want = include_files && !excluded;
        let summary = format!("{} ({})", file.filename, file.context_label);
        let chars = summary.chars().count();
        let source_id = format!("file:{}:{}", file.source, file.attachment_id);
        let item = MeetingPrepSourceItem {
            source_id,
            kind: "file".into(),
            id: file.attachment_id.clone(),
            title: file.filename.clone(),
            detail: Some(file.context_label.clone()),
            revision: file.sent_at.clone(),
            characters: chars,
            truncated: false,
            selected: want,
            excluded_by_note_setting: excluded,
        };
        sources.push(item, |source_id| {
            serde_json::json!({
                "sourceId": source_id,
                "kind": "file",
                "filename": file.filename,
                "contextLabel": file.context_label,
                "sentAt": file.sent_at,
            })
        });
    }

    let payload = serde_json::to_string(&serde_json::json!({
        "meeting": {
            "title": snapshot.title,
            "start": snapshot.start,
            "end": snapshot.end,
            "attendees": snapshot.attendees,
        },
        "sources": sources.selected,
    }))
    .map_err(serialization_error)?;
    let prepared = PreparedContext::new(
        &payload,
        SourceScope {
            account_ids: ctx.mail_scope.clone(),
            record_id: Some(ctx.reference.id.clone()),
            revision: None,
        },
    )
    .map_err(DatabaseError::invalid)?;
    let preview = MeetingSourcePreview {
        payload_revision: prepared.manifest.payload_revision.clone(),
        sources: sources.items,
        excluded_note_titles,
        total_selected_characters: sources.total_characters,
        budget_characters: policy::MAX_AI_PREP_TOTAL_CHARS,
        over_budget: sources.total_characters > policy::MAX_AI_PREP_TOTAL_CHARS,
    };
    Ok((preview, prepared))
}
