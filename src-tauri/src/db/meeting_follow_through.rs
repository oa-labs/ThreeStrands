//! Saving a meeting's reviewed follow-through into a note, and undoing it.
//! One guarded transaction checks the note's version, Trash and conflict
//! state, that the note is about this occurrence, the linked tasks, the
//! Markdown, and the note's size and sync budgets; then it appends the
//! section and writes a receipt. All accepted items save together or none
//! do, and no other text in the note changes.
use super::{receipts, Database, DatabaseError, DbResult};
use crate::{
    meeting_follow_through::{self as format, FollowThroughItem},
    models::Note,
    note_entities::{self, NoteReference},
};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

const RECEIPT_KIND: &str = "meetingFollowThrough";

/// The note the follow-through goes into.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FollowThroughDestination {
    pub note_id: String,
}

/// What the user accepted in the review.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptedFollowThrough {
    /// The day of the review, written on the section's line.
    pub date: String,
    /// The meeting's name, used where the section has to link the meeting.
    pub meeting: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub items: Vec<FollowThroughItem>,
    #[serde(default)]
    pub recording_id: Option<String>,
    #[serde(default)]
    pub attach_transcript: bool,
    /// How the linked meeting note's date is written in its title.
    #[serde(default)]
    pub date_format: crate::note_meetings::MeetingNoteDateFormat,
}

/// A saved follow-through, as first committed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowThroughSave {
    pub operation_id: String,
    /// The note as saved.
    pub note: Note,
    /// The inserted text, and its UTF-8 byte range in `note.body`.
    pub section: String,
    pub start: usize,
    pub end: usize,
    /// New round tasks, by their Tasks ids (`note:<note>:<marker>`).
    pub task_ids: Vec<String>,
    /// New checklist items, by the same kind of id.
    pub checklist_ids: Vec<String>,
    /// Standalone `waiting_for` tasks created for waiting items, by task id.
    #[serde(default)]
    pub waiting_task_ids: Vec<String>,
    /// Each waiting task's `updated_at` as this save committed it, parallel
    /// to `waiting_task_ids`, so undo can tell a task left exactly as saved
    /// from one changed since.
    #[serde(default)]
    pub waiting_task_updated_ats: Vec<String>,
    #[serde(default)]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub recording_id: Option<String>,
    /// True when this came from the receipt of an earlier attempt and
    /// nothing was written now.
    #[serde(default)]
    pub replayed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_previous_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub created_meeting_note: bool,
}

/// The note after its follow-through was taken out.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowThroughUndo {
    pub note: Note,
}

fn conflicted(tx: &Transaction<'_>, id: &str) -> DbResult<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_values WHERE entity_type='note' AND entity_id=?1 GROUP BY field HAVING count(DISTINCT value)>1)",
        [id],
        |r| r.get(0),
    )?)
}

/// A linked task with the title it has now, or an error when it is gone.
fn resolve_links(
    tx: &Transaction<'_>,
    items: &[FollowThroughItem],
) -> DbResult<Vec<FollowThroughItem>> {
    resolve_links_inner(tx, items, None)
}

fn resolve_links_for_ai(
    tx: &Transaction<'_>,
    items: &[FollowThroughItem],
    visible_task_owners: &[String],
) -> DbResult<Vec<FollowThroughItem>> {
    let owners: std::collections::HashSet<String> = visible_task_owners
        .iter()
        .map(|account| account.to_ascii_lowercase())
        .collect();
    resolve_links_inner(tx, items, Some(&owners))
}

fn resolve_links_inner(
    tx: &Transaction<'_>,
    items: &[FollowThroughItem],
    ai_visible_owners: Option<&std::collections::HashSet<String>>,
) -> DbResult<Vec<FollowThroughItem>> {
    items
        .iter()
        .map(|item| match item {
            FollowThroughItem::Link { task, .. } => {
                if task.kind != "task" || !task.validate() {
                    return Err(DatabaseError::invalid(
                        "Only a task can be linked as an action.",
                    ));
                }
                let title: Option<String> = match &task.note {
                    Some(note) => {
                        let sql = if ai_visible_owners.is_some() {
                            "SELECT t.title FROM note_tasks t JOIN notes n ON n.id=t.note_id
                             WHERE t.note_id=?1 AND t.marker_id=?2 AND n.trashed=0 AND n.exclude_from_ai=0"
                        } else {
                            "SELECT t.title FROM note_tasks t JOIN notes n ON n.id=t.note_id
                             WHERE t.note_id=?1 AND t.marker_id=?2 AND n.trashed=0"
                        };
                        tx.query_row(sql, params![note, task.id], |r| r.get(0))
                            .optional()?
                    }
                    None => match ai_visible_owners {
                        Some(owners) => tx
                            .query_row(
                                "SELECT title, account_id FROM tasks WHERE id=?1",
                                [&task.id],
                                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                            )
                            .optional()?
                            .filter(|(_, account_id)| {
                                owners.contains(&account_id.to_ascii_lowercase())
                            })
                            .map(|(title, _)| title),
                        None => tx
                            .query_row("SELECT title FROM tasks WHERE id=?1", [&task.id], |r| {
                                r.get(0)
                            })
                            .optional()?,
                    },
                };
                let title = title.ok_or_else(|| {
                    DatabaseError::invalid(
                        "A linked task no longer exists. Remove it and try again.",
                    )
                })?;
                Ok(FollowThroughItem::Link {
                    task: task.clone(),
                    title,
                })
            }
            other => Ok(other.clone()),
        })
        .collect()
}

/// Creates the standalone `waiting_for` task each waiting item asks for and
/// rewrites the item as a link to it, so the section shows the task through
/// the ordinary link rendering. Returns the rewritten items with the new
/// tasks' ids and the `updated_at` each was committed at. Runs inside the
/// save transaction: a save refused later leaves no tasks behind.
fn resolve_waiting_items(
    tx: &Transaction<'_>,
    items: &[FollowThroughItem],
) -> DbResult<(Vec<FollowThroughItem>, Vec<String>, Vec<String>)> {
    let mut out = Vec::with_capacity(items.len());
    let mut ids = Vec::new();
    let mut revisions = Vec::new();
    for item in items {
        let FollowThroughItem::Waiting {
            text,
            follow_up,
            account_id,
        } = item
        else {
            out.push(item.clone());
            continue;
        };
        if follow_up.len() != 10
            || chrono::NaiveDate::parse_from_str(follow_up, "%Y-%m-%d").is_err()
        {
            return Err(DatabaseError::invalid(
                "That waiting follow-up date isn't a valid date.",
            ));
        }
        // Tasks belong to a mail account or, without one, a connected
        // calendar account; store the owner's own spelling.
        let account_id: String = tx
            .query_row(
                "SELECT email FROM accounts WHERE lower(email) = lower(?1)
                 UNION ALL
                 SELECT email FROM calendar_accounts WHERE lower(email) = lower(?1) AND status = 'connected'
                 LIMIT 1",
                [account_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| DatabaseError::invalid("That account isn't on this device."))?;
        let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let task = super::tasks::create_task_in_tx(
            tx,
            &crate::models::CreateTaskRequest {
                account_id,
                thread_id: None,
                source_message_id: None,
                subject_snapshot: None,
                title,
                notes: None,
                kind: "waiting_for".into(),
                due_kind: "date".into(),
                due_value: Some(follow_up.clone()),
                time_zone: None,
                repeat_interval_days: None,
                evidence_text: None,
                goal_id: None,
            },
            false,
        )?;
        ids.push(task.id.clone());
        revisions.push(task.updated_at.clone());
        out.push(FollowThroughItem::Link {
            task: NoteReference {
                version: 1,
                kind: "task".into(),
                id: task.id,
                account: None,
                calendar: None,
                note: None,
                contact: None,
                series: None,
            },
            title: task.title,
        });
    }
    Ok((out, ids, revisions))
}

fn attach_transcript_in_tx(
    tx: &Transaction<'_>,
    note_id: &str,
    date: &str,
    meeting_title: &str,
    recording_id: &str,
) -> DbResult<(String, String, String)> {
    use crate::db::recordings::{
        format_transcript_markdown, transcript_attachment_filename, TranscriptRow,
    };
    use crate::recording::capture::Track;

    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM meeting_recordings WHERE id=?1)",
        [recording_id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(DatabaseError::NotFound("Recording"));
    }
    let speaker_labels: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM meeting_recording_tracks WHERE recording_id=?1 AND track='system' AND first_frame_offset_ms IS NOT NULL)",
        [recording_id],
        |r| r.get(0),
    )?;
    let rows: Vec<TranscriptRow> = {
        let mut statement = tx.prepare(
            "SELECT track,start_ms,end_ms,text,rms,dropped_as_echo,speaker_label
             FROM meeting_recording_segments WHERE recording_id=?1 ORDER BY seq",
        )?;
        let mapped = statement.query_map([recording_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, bool>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in mapped {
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
        out
    };
    let filename = transcript_attachment_filename(meeting_title, date);
    let markdown = format_transcript_markdown(meeting_title, date, speaker_labels, &rows);
    let att_id = crate::replicated_sync::encode_id(&crate::replicated_sync::random_id());
    super::note_attachments::insert_attachment(
        tx,
        &att_id,
        note_id,
        &filename,
        "text/markdown",
        markdown.as_bytes(),
    )?;
    let href = format!("{}{att_id}", super::note_attachments::ATTACHMENT_SCHEME);
    Ok((att_id, filename, href))
}

fn mark_recording_reviewed(
    tx: &Transaction<'_>,
    recording_id: Option<&str>,
    operation_id: &str,
) -> DbResult<()> {
    if let Some(recording_id) = recording_id {
        let changed = tx.execute(
            "UPDATE meeting_recordings SET reviewed_operation_id=?2 WHERE id=?1",
            params![recording_id, operation_id],
        )?;
        if changed == 0 {
            return Err(DatabaseError::NotFound("Recording"));
        }
    }
    Ok(())
}

fn collect_new_items(
    saved: &Note,
    start: usize,
    end: usize,
) -> DbResult<(Vec<String>, Vec<String>)> {
    let parsed = note_entities::parse(&saved.id, &saved.body).map_err(DatabaseError::invalid)?;
    let (mut task_ids, mut checklist_ids) = (Vec::new(), Vec::new());
    for item in parsed
        .items
        .iter()
        .filter(|item| start <= item.start && item.start < end)
    {
        let id = format!("note:{}:{}", saved.id, item.id);
        if item.task {
            task_ids.push(id);
        } else {
            checklist_ids.push(id);
        }
    }
    Ok((task_ids, checklist_ids))
}

impl Database {
    /// Appends the accepted decisions and actions to `destination` as one
    /// follow-through section for `reference`, if the note is still at
    /// `expected_revision`. Retrying with the same `operation_id` returns
    /// the first result without writing again.
    pub fn save_meeting_follow_through(
        &self,
        reference: &NoteReference,
        destination: &FollowThroughDestination,
        expected_revision: &str,
        operation_id: &str,
        accepted: &AcceptedFollowThrough,
    ) -> DbResult<FollowThroughSave> {
        self.save_meeting_follow_through_inner(
            reference,
            destination,
            expected_revision,
            operation_id,
            accepted,
            None,
        )
    }

    /// Like [`Self::save_meeting_follow_through`], for MCP/AI callers: a
    /// destination note that is missing, trashed, or marked Exclude from
    /// AI refuses as `NotFound("Note")`, checked atomically inside the
    /// write transaction before both the revision check and receipt
    /// replay, so a note excluded after the original save never returns
    /// its cached section on replay. Linked tasks are likewise restricted
    /// to non-excluded notes and `visible_task_owners`.
    pub fn save_meeting_follow_through_for_ai(
        &self,
        reference: &NoteReference,
        destination: &FollowThroughDestination,
        expected_revision: &str,
        operation_id: &str,
        accepted: &AcceptedFollowThrough,
        visible_task_owners: &[String],
    ) -> DbResult<FollowThroughSave> {
        self.save_meeting_follow_through_inner(
            reference,
            destination,
            expected_revision,
            operation_id,
            accepted,
            Some(visible_task_owners),
        )
    }

    fn save_meeting_follow_through_inner(
        &self,
        reference: &NoteReference,
        destination: &FollowThroughDestination,
        expected_revision: &str,
        operation_id: &str,
        accepted: &AcceptedFollowThrough,
        ai_visible_task_owners: Option<&[String]>,
    ) -> DbResult<FollowThroughSave> {
        let for_ai = ai_visible_task_owners.is_some();
        if reference.kind != "event" || !reference.validate() {
            return Err(DatabaseError::invalid("Invalid event reference"));
        }
        receipts::checked_operation_id(operation_id)?;
        let scope = reference.target().map_err(DatabaseError::invalid)?;
        self.with_transaction(|tx| {
            // The AI path loads the destination first and refuses a
            // missing, trashed, or excluded note before receipt replay:
            // replay must never hand back a now-excluded note's body.
            let for_ai_note = if for_ai {
                match super::notes::get(tx, &destination.note_id)? {
                    Some(note) if !note.trashed && !note.exclude_from_ai => Some(note),
                    _ => return Err(DatabaseError::NotFound("Note")),
                }
            } else {
                None
            };
            if let Some(receipt) = receipts::matching(tx, operation_id, RECEIPT_KIND, &scope)? {
                let mut saved: FollowThroughSave =
                    serde_json::from_str(&receipt.result).map_err(super::serialization_error)?;
                saved.replayed = true;
                return Ok(saved);
            }
            let note = match for_ai_note {
                Some(note) => note,
                None => {
                    let note = super::notes::get(tx, &destination.note_id)?
                        .ok_or(DatabaseError::NotFound("Note"))?;
                    if note.trashed {
                        return Err(DatabaseError::invalid(
                            "That note is in Trash. Restore it or choose another note.",
                        ));
                    }
                    note
                }
            };
            if note.updated_at != expected_revision {
                return Err(DatabaseError::invalid(
                    "That note changed since you started this review. Check the destination and save again.",
                ));
            }
            if conflicted(tx, &note.id)? {
                return Err(DatabaseError::invalid(
                    "Resolve that note's conflict before saving follow-through to it.",
                ));
            }
            if !super::meetings::occurrence_note_ids(tx, reference)?.contains(&note.id) {
                return Err(DatabaseError::invalid(
                    "That note isn't about this meeting. Choose one of its notes, or add a note first.",
                ));
            }
            let (waiting_items, waiting_task_ids, waiting_task_updated_ats) =
                resolve_waiting_items(tx, &accepted.items)?;
            let items = match ai_visible_task_owners {
                Some(owners) => resolve_links_for_ai(tx, &waiting_items, owners)?,
                None => resolve_links(tx, &waiting_items)?,
            };
            let attached = if accepted.attach_transcript {
                let rec_id = accepted.recording_id.as_deref().ok_or_else(|| {
                    DatabaseError::invalid("Choose a recording to attach its transcript.")
                })?;
                Some(attach_transcript_in_tx(
                    tx,
                    &note.id,
                    &accepted.date,
                    &accepted.meeting,
                    rec_id,
                )?)
            } else {
                None
            };
            let transcript_arg = attached
                .as_ref()
                .map(|(_, filename, href)| (filename.as_str(), href.as_str()));
            // Pin existing tasks' ids first, so only the new ones change below.
            let previous =
                note_entities::normalize(&note.id, &note.body).map_err(DatabaseError::invalid)?;
            let inserted = format::insert_with_extras(
                &note.id,
                &previous,
                reference,
                &accepted.meeting,
                &accepted.date,
                accepted.summary.as_deref(),
                &items,
                transcript_arg,
            )
            .map_err(DatabaseError::invalid)?;
            let next = note_entities::normalize(&note.id, &inserted.body)
                .map_err(DatabaseError::invalid)?;
            let start = inserted.start;
            // Normalizing adds task anchors only inside the new text.
            let end = next.len() - (previous.len() - start);
            if end < start
                || next.get(..start) != previous.get(..start)
                || next.get(end..) != previous.get(start..)
            {
                return Err(DatabaseError::invalid(
                    "This note's layout changed. Open it before saving follow-through.",
                ));
            }
            let title = note.title.clone();
            let saved = super::notes::edit(tx, note, title, &next)?;
            if saved.body != next {
                return Err(DatabaseError::invalid(
                    "This note's layout changed. Open it before saving follow-through.",
                ));
            }
            mark_recording_reviewed(tx, accepted.recording_id.as_deref(), operation_id)?;
            let (task_ids, checklist_ids) = collect_new_items(&saved, start, end)?;
            let result = FollowThroughSave {
                operation_id: operation_id.to_string(),
                section: saved.body[start..end].to_string(),
                note: saved,
                start,
                end,
                task_ids,
                checklist_ids,
                waiting_task_ids,
                waiting_task_updated_ats,
                attachment_id: attached.map(|(id, _, _)| id),
                recording_id: accepted.recording_id.clone(),
                replayed: false,
                daily_note_id: None,
                daily_date: None,
                daily_previous_body: None,
                daily_updated_at: None,
                created_meeting_note: false,
            };
            receipts::record(
                tx,
                operation_id,
                RECEIPT_KIND,
                &scope,
                Some(&result.note.id),
                &serde_json::to_string(&result).map_err(super::serialization_error)?,
            )?;
            Ok(result)
        })
    }

    /// Saves an ad-hoc recording's follow-through section under `## Meetings` in `date`'s daily note.
    #[cfg(test)]
    pub fn save_adhoc_follow_through(
        &self,
        date: &str,
        time_label: &str,
        expected_revision: Option<&str>,
        operation_id: &str,
        accepted: &AcceptedFollowThrough,
    ) -> DbResult<FollowThroughSave> {
        self.save_adhoc_follow_through_with_link(
            date,
            time_label,
            expected_revision,
            operation_id,
            accepted,
            false,
        )
    }

    /// Saves an ad-hoc recording's follow-through section either directly under
    /// `## Meetings` in `date`'s daily note (`link_note = false`) or inside a
    /// dedicated backlinked meeting note linked from `## Meetings` (`link_note = true`).
    pub fn save_adhoc_follow_through_with_link(
        &self,
        date: &str,
        time_label: &str,
        expected_revision: Option<&str>,
        operation_id: &str,
        accepted: &AcceptedFollowThrough,
        link_note: bool,
    ) -> DbResult<FollowThroughSave> {
        if !crate::notes::is_daily_date(date) {
            return Err(DatabaseError::invalid("That isn't a valid date"));
        }
        receipts::checked_operation_id(operation_id)?;
        let target_id = crate::notes::daily_note_id(date);
        let scope = format!("adhoc:{date}");
        self.with_transaction(|tx| {
            if let Some(receipt) = receipts::matching(tx, operation_id, RECEIPT_KIND, &scope)? {
                let mut saved: FollowThroughSave =
                    serde_json::from_str(&receipt.result).map_err(super::serialization_error)?;
                saved.replayed = true;
                return Ok(saved);
            }
            let existing = super::notes::get(tx, &target_id)?;
            if let Some(note) = &existing {
                if note.trashed {
                    return Err(DatabaseError::invalid(
                        "That note is in Trash. Restore it or choose another note.",
                    ));
                }
            }
            if existing.as_ref().map(|n| n.updated_at.as_str()) != expected_revision {
                return Err(DatabaseError::invalid(
                    "That note changed since you started this review. Check the destination and save again.",
                ));
            }
            if conflicted(tx, &target_id)? {
                return Err(DatabaseError::invalid(
                    "Resolve that note's conflict before saving follow-through to it.",
                ));
            }
            let (waiting_items, waiting_task_ids, waiting_task_updated_ats) =
                resolve_waiting_items(tx, &accepted.items)?;
            let items = resolve_links(tx, &waiting_items)?;
            if !link_note {
                let attached = if accepted.attach_transcript {
                    let rec_id = accepted.recording_id.as_deref().ok_or_else(|| {
                        DatabaseError::invalid("Choose a recording to attach its transcript.")
                    })?;
                    Some(attach_transcript_in_tx(
                        tx,
                        &target_id,
                        &accepted.date,
                        &accepted.meeting,
                        rec_id,
                    )?)
                } else {
                    None
                };
                let transcript_arg = attached
                    .as_ref()
                    .map(|(_, filename, href)| (filename.as_str(), href.as_str()));
                let raw_body = existing.as_ref().map(|n| n.body.as_str()).unwrap_or("");
                let previous = note_entities::normalize(&target_id, raw_body)
                    .map_err(DatabaseError::invalid)?;
                let inserted = format::insert_adhoc(
                    &target_id,
                    &previous,
                    time_label,
                    &accepted.meeting,
                    &accepted.date,
                    accepted.summary.as_deref(),
                    &items,
                    transcript_arg,
                )
                .map_err(DatabaseError::invalid)?;
                let next = note_entities::normalize(&target_id, &inserted.body)
                    .map_err(DatabaseError::invalid)?;
                let start = inserted.start;
                let end = next.len() - (previous.len() - start);
                if end < start
                    || next.get(..start) != previous.get(..start)
                    || next.get(end..) != previous.get(start..)
                {
                    return Err(DatabaseError::invalid(
                        "This note's layout changed. Open it before saving follow-through.",
                    ));
                }
                let saved = super::notes::save_daily_in(tx, date, &next)?
                    .ok_or(DatabaseError::NotFound("Note"))?;
                if saved.body != next {
                    return Err(DatabaseError::invalid(
                        "This note's layout changed. Open it before saving follow-through.",
                    ));
                }
                mark_recording_reviewed(tx, accepted.recording_id.as_deref(), operation_id)?;
                let (task_ids, checklist_ids) = collect_new_items(&saved, start, end)?;
                let result = FollowThroughSave {
                    operation_id: operation_id.to_string(),
                    section: saved.body[start..end].to_string(),
                    note: saved,
                    start,
                    end,
                    task_ids,
                    checklist_ids,
                    waiting_task_ids,
                    waiting_task_updated_ats,
                    attachment_id: attached.map(|(id, _, _)| id),
                    recording_id: accepted.recording_id.clone(),
                    replayed: false,
                    daily_note_id: None,
                    daily_date: None,
                    daily_previous_body: None,
                    daily_updated_at: None,
                    created_meeting_note: false,
                };
                receipts::record(
                    tx,
                    operation_id,
                    RECEIPT_KIND,
                    &scope,
                    Some(&result.note.id),
                    &serde_json::to_string(&result).map_err(super::serialization_error)?,
                )?;
                return Ok(result);
            }

            // Dedicated backlinked meeting note + entry under ## Meetings in the daily note.
            let title = crate::note_meetings::meeting_note_title(
                &accepted.meeting,
                date,
                accepted.date_format,
            )
            .map_err(DatabaseError::invalid)?;
            let existing_meeting_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM notes WHERE title_key=?1 AND trashed=0 AND daily_date IS NULL ORDER BY id LIMIT 1",
                    [crate::notes::title_key(&title)],
                    |r| r.get(0),
                )
                .optional()?;
            let (meeting_note, created_meeting_note) = match existing_meeting_id {
                Some(id) => {
                    let note =
                        super::notes::get(tx, &id)?.ok_or(DatabaseError::NotFound("Note"))?;
                    (note, false)
                }
                None => {
                    let now = chrono::Utc::now().to_rfc3339();
                    let note = Note {
                        id: uuid::Uuid::new_v4().to_string(),
                        title: crate::notes::clean_note_title(&title)
                            .map_err(DatabaseError::invalid)?,
                        body: String::new(),
                        daily_date: None,
                        created_at: now.clone(),
                        updated_at: now,
                        trashed: false,
                        starred: false,
                        exclude_from_ai: false,
                        trashed_at: None,
                        authored_title: None,
                    };
                    super::notes::check_title_free(tx, &note.id, &note.title)?;
                    (super::notes::create(tx, note)?, true)
                }
            };
            if conflicted(tx, &meeting_note.id)? {
                return Err(DatabaseError::invalid(
                    "Resolve that note's conflict before saving follow-through to it.",
                ));
            }
            let attached = if accepted.attach_transcript {
                let rec_id = accepted.recording_id.as_deref().ok_or_else(|| {
                    DatabaseError::invalid("Choose a recording to attach its transcript.")
                })?;
                Some(attach_transcript_in_tx(
                    tx,
                    &meeting_note.id,
                    &accepted.date,
                    &accepted.meeting,
                    rec_id,
                )?)
            } else {
                None
            };
            let transcript_arg = attached
                .as_ref()
                .map(|(_, filename, href)| (filename.as_str(), href.as_str()));
            let previous = note_entities::normalize(&meeting_note.id, &meeting_note.body)
                .map_err(DatabaseError::invalid)?;
            let inserted = format::insert_adhoc_in_note(
                &meeting_note.id,
                &previous,
                time_label,
                &accepted.meeting,
                &accepted.date,
                accepted.summary.as_deref(),
                &items,
                transcript_arg,
            )
            .map_err(DatabaseError::invalid)?;
            let next = note_entities::normalize(&meeting_note.id, &inserted.body)
                .map_err(DatabaseError::invalid)?;
            let start = inserted.start;
            let end = next.len() - (previous.len() - start);
            if end < start
                || next.get(..start) != previous.get(..start)
                || next.get(end..) != previous.get(start..)
            {
                return Err(DatabaseError::invalid(
                    "This note's layout changed. Open it before saving follow-through.",
                ));
            }
            let note_title = meeting_note.title.clone();
            let saved_meeting = super::notes::edit(tx, meeting_note, note_title, &next)?;
            if saved_meeting.body != next {
                return Err(DatabaseError::invalid(
                    "This note's layout changed. Open it before saving follow-through.",
                ));
            }

            let daily_previous = existing
                .as_ref()
                .map(|n| n.body.clone())
                .unwrap_or_default();
            let link_token = format!("[[{}]]", saved_meeting.title);
            let (daily_note_id, daily_date, daily_previous_body, daily_updated_at) =
                if daily_previous.contains(&link_token) {
                    (None, None, None, None)
                } else {
                    let daily_line =
                        format::adhoc_daily_meeting_line(time_label, &saved_meeting.title);
                    let daily_next = crate::note_meetings::insert_meeting_line(
                        &daily_previous,
                        &daily_line,
                    )
                    .map_err(|_| {
                        DatabaseError::invalid(
                            "This note has a code block that never closes. Open it before saving follow-through.",
                        )
                    })?;
                    let saved_daily = super::notes::save_daily_in(tx, date, &daily_next)?
                        .ok_or(DatabaseError::NotFound("Note"))?;
                    (
                        Some(saved_daily.id),
                        Some(date.to_string()),
                        Some(daily_previous),
                        Some(saved_daily.updated_at),
                    )
                };

            mark_recording_reviewed(tx, accepted.recording_id.as_deref(), operation_id)?;
            let (task_ids, checklist_ids) = collect_new_items(&saved_meeting, start, end)?;
            let result = FollowThroughSave {
                operation_id: operation_id.to_string(),
                section: saved_meeting.body[start..end].to_string(),
                note: saved_meeting,
                start,
                end,
                task_ids,
                checklist_ids,
                waiting_task_ids,
                waiting_task_updated_ats,
                attachment_id: attached.map(|(id, _, _)| id),
                recording_id: accepted.recording_id.clone(),
                replayed: false,
                daily_note_id,
                daily_date,
                daily_previous_body,
                daily_updated_at,
                created_meeting_note,
            };
            receipts::record(
                tx,
                operation_id,
                RECEIPT_KIND,
                &scope,
                Some(&result.note.id),
                &serde_json::to_string(&result).map_err(super::serialization_error)?,
            )?;
            Ok(result)
        })
    }

    /// Takes out exactly the section `operation_id` saved. Refuses once the
    /// note changed after that save, including a task in the section being
    /// completed, so it never removes newer writing or a changed action.
    pub fn undo_meeting_follow_through(&self, operation_id: &str) -> DbResult<FollowThroughUndo> {
        receipts::checked_operation_id(operation_id)?;
        self.with_transaction(|tx| {
            let receipt = receipts::find(tx, operation_id)?
                .filter(|receipt| receipt.kind == RECEIPT_KIND)
                .ok_or_else(|| {
                    DatabaseError::invalid("This follow-through can no longer be undone here.")
                })?;
            let saved: FollowThroughSave =
                serde_json::from_str(&receipt.result).map_err(super::serialization_error)?;
            let note = super::notes::get(tx, &saved.note.id)?
                .ok_or(DatabaseError::NotFound("Note"))?;
            if receipt.undone_at.is_some() {
                return Ok(FollowThroughUndo { note });
            }
            const CHANGED: &str = "That note changed after the follow-through was saved. Open it to change the follow-through.";
            if note.trashed
                || note.updated_at != saved.note.updated_at
                || note.body.get(saved.start..saved.end) != Some(saved.section.as_str())
            {
                return Err(DatabaseError::invalid(CHANGED));
            }
            if conflicted(tx, &note.id)? {
                return Err(DatabaseError::invalid(CHANGED));
            }
            // A waiting task changed since the save — edited, finished, or
            // gone — keeps the whole section: undoing would cancel work
            // that is no longer exactly what this save created.
            for (index, id) in saved.waiting_task_ids.iter().enumerate() {
                let expected = saved.waiting_task_updated_ats.get(index).map(String::as_str);
                let task = super::tasks::task_by_id(tx, id)?
                    .filter(|task| task.kind == "waiting_for")
                    .ok_or_else(|| DatabaseError::invalid(CHANGED))?;
                if !super::tasks::is_active_status(&task.status)
                    || expected.is_some_and(|revision| revision != task.updated_at)
                {
                    return Err(DatabaseError::invalid(CHANGED));
                }
            }
            let mut body = note.body.clone();
            body.replace_range(saved.start..saved.end, "");
            let title = note.title.clone();
            let mut note = super::notes::edit(tx, note, title, &body)?;
            if let Some(attachment_id) = saved.attachment_id.as_ref() {
                super::note_attachments::delete_attachments(
                    tx,
                    &note.id,
                    std::slice::from_ref(attachment_id),
                )?;
            }
            if let Some(recording_id) = saved.recording_id.as_deref() {
                tx.execute(
                    "UPDATE meeting_recordings SET reviewed_operation_id=NULL WHERE id=?1 AND reviewed_operation_id=?2",
                    params![recording_id, operation_id],
                )?;
            }
            for (index, id) in saved.waiting_task_ids.iter().enumerate() {
                let expected = saved.waiting_task_updated_ats.get(index).map(String::as_str);
                Database::cancel_task_in_tx(tx, id, expected)
                    .map_err(|_| DatabaseError::invalid(CHANGED))?;
            }
            if saved.created_meeting_note && note.body.is_empty() {
                note = super::notes::set_trashed(tx, &note.id, true)?;
            }
            if let (Some(daily_id), Some(daily_date), Some(prev_body), Some(expected_daily_rev)) = (
                saved.daily_note_id.as_deref(),
                saved.daily_date.as_deref(),
                saved.daily_previous_body.as_deref(),
                saved.daily_updated_at.as_deref(),
            ) {
                let daily = super::notes::get(tx, daily_id)?
                    .ok_or_else(|| DatabaseError::invalid(CHANGED))?;
                if daily.trashed
                    || daily.updated_at != expected_daily_rev
                    || conflicted(tx, daily_id)?
                {
                    return Err(DatabaseError::invalid(CHANGED));
                }
                super::notes::save_daily_in(tx, daily_date, prev_body)?;
            }
            receipts::mark_undone(tx, operation_id)?;
            Ok(FollowThroughUndo { note })
        })
    }
}

#[cfg(test)]
#[path = "tests/meeting_follow_through.rs"]
mod tests;

#[cfg(test)]
mod for_ai_tests {
    use super::*;
    use crate::db::test_support::database;
    use crate::meeting_follow_through::FollowThroughItem;

    const ME: &str = "me@example.com";
    const DAY: &str = "2026-11-16";
    const OP: &str = "11111111-1111-4111-8111-111111111111";
    const OP2: &str = "22222222-2222-4222-8222-222222222222";
    const OP3: &str = "33333333-3333-4333-8333-333333333333";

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

    fn daily(db: &Database) -> Note {
        db.save_daily_note(
            DAY,
            &format!(
                "## Meetings\n\n- [9:30am]({}) for Sync\n  - Agenda\n",
                occurrence("evt-1").href().unwrap()
            ),
        )
        .unwrap()
        .unwrap()
    }

    fn accepted() -> AcceptedFollowThrough {
        AcceptedFollowThrough {
            date: DAY.into(),
            meeting: "Sync".into(),
            summary: None,
            items: vec![FollowThroughItem::Decision {
                text: "Ship on Friday".into(),
            }],
            recording_id: None,
            attach_transcript: false,
            date_format: crate::note_meetings::MeetingNoteDateFormat::Long,
        }
    }

    fn save_ai(
        db: &Database,
        note_id: &str,
        revision: &str,
        operation: &str,
    ) -> DbResult<FollowThroughSave> {
        db.save_meeting_follow_through_for_ai(
            &occurrence("evt-1"),
            &FollowThroughDestination {
                note_id: note_id.into(),
            },
            revision,
            operation,
            &accepted(),
            &[ME.to_string()],
        )
    }

    fn assert_note_not_found(result: &DbResult<FollowThroughSave>) {
        assert!(
            matches!(result, Err(DatabaseError::NotFound("Note"))),
            "{result:?}"
        );
    }

    #[test]
    fn for_ai_saves_and_replays_like_the_desktop_path() {
        let db = database();
        let note = daily(&db);
        let saved = save_ai(&db, &note.id, &note.updated_at, OP).unwrap();
        assert!(!saved.replayed);
        assert!(saved.section.contains("Ship on Friday"));
        // Replay with the same operation id returns the first save even
        // though the revision has since moved.
        let replayed = save_ai(&db, &note.id, &note.updated_at, OP).unwrap();
        assert!(replayed.replayed);
        assert_eq!(replayed.note.updated_at, saved.note.updated_at);
    }

    #[test]
    fn for_ai_refuses_excluded_trashed_and_missing_destinations_as_not_found() {
        let db = database();
        let note = daily(&db);
        let excluded = db.create_note("Secret", "secret body").unwrap();
        db.set_note_exclude_from_ai(&excluded.id, true).unwrap();
        let trashed = db.create_note("Gone", "gone body").unwrap();
        db.trash_note(&trashed.id).unwrap();

        // Excluded, trashed, and missing are indistinguishable.
        assert_note_not_found(&save_ai(&db, &excluded.id, "anything", OP));
        assert_note_not_found(&save_ai(&db, &trashed.id, "anything", OP2));
        assert_note_not_found(&save_ai(&db, "no-such-note", "anything", OP3));
        // Nothing was written anywhere.
        assert!(!db
            .get_note(&excluded.id)
            .unwrap()
            .unwrap()
            .body
            .contains("Ship on Friday"));
        assert!(!db
            .get_note(&note.id)
            .unwrap()
            .unwrap()
            .body
            .contains("Ship on Friday"));
    }

    #[test]
    fn for_ai_checks_exclusion_before_revision_and_before_replay() {
        let db = database();
        let note = daily(&db);
        let saved = save_ai(&db, &note.id, &note.updated_at, OP).unwrap();
        assert!(!saved.replayed);
        db.set_note_exclude_from_ai(&note.id, true).unwrap();
        // Exclusion wins over a stale revision...
        assert_note_not_found(&save_ai(&db, &note.id, "stale-revision", OP2));
        // ...and over receipt replay: the cached section (with the note
        // body) must never come back for a now-excluded note.
        assert_note_not_found(&save_ai(&db, &note.id, &saved.note.updated_at, OP));
    }

    #[test]
    fn for_ai_refuses_links_to_excluded_note_tasks_and_hidden_account_tasks() {
        let db = database();
        db.adopt_account("hidden@example.com").unwrap();
        let dest = daily(&db);

        // Standalone task on a hidden account.
        let hidden_task = db
            .create_task(&crate::models::CreateTaskRequest {
                account_id: "hidden@example.com".into(),
                thread_id: None,
                source_message_id: None,
                subject_snapshot: None,
                title: "Top secret standalone task".into(),
                notes: None,
                kind: "action".into(),
                due_kind: "none".into(),
                due_value: None,
                time_zone: None,
                repeat_interval_days: None,
                evidence_text: None,
                goal_id: None,
            })
            .unwrap();
        let mut req_hidden = accepted();
        req_hidden.items = vec![FollowThroughItem::Link {
            task: NoteReference {
                version: 1,
                kind: "task".into(),
                id: hidden_task.id.clone(),
                account: None,
                calendar: None,
                note: None,
                contact: None,
                series: None,
            },
            title: "probe".into(),
        }];
        let err = db
            .save_meeting_follow_through_for_ai(
                &occurrence("evt-1"),
                &FollowThroughDestination {
                    note_id: dest.id.clone(),
                },
                &dest.updated_at,
                OP,
                &req_hidden,
                &[ME.to_string()],
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("A linked task no longer exists"),
            "{err}"
        );

        // Note task inside an exclude_from_ai note.
        let secret_note = db
            .create_note("Secret note", "- ( ) Private note task")
            .unwrap();
        let marker = crate::note_entities::parse(&secret_note.id, &secret_note.body)
            .unwrap()
            .items
            .into_iter()
            .find(|item| item.task)
            .unwrap()
            .id;
        db.set_note_exclude_from_ai(&secret_note.id, true).unwrap();
        let mut req_excluded = accepted();
        req_excluded.items = vec![FollowThroughItem::Link {
            task: NoteReference {
                version: 1,
                kind: "task".into(),
                id: marker,
                account: None,
                calendar: None,
                note: Some(secret_note.id.clone()),
                contact: None,
                series: None,
            },
            title: "probe".into(),
        }];
        let err2 = db
            .save_meeting_follow_through_for_ai(
                &occurrence("evt-1"),
                &FollowThroughDestination {
                    note_id: dest.id.clone(),
                },
                &dest.updated_at,
                OP2,
                &req_excluded,
                &[ME.to_string()],
            )
            .unwrap_err();
        assert_eq!(err.to_string(), err2.to_string());
    }
}
