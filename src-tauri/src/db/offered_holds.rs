//! Offered-time holds: the meeting times a sent reply offered, kept in
//! ThreeStrands only (never written to a calendar), so the meeting card can
//! mark them in other conversations' searches. A hold is created when the
//! message leaves (`record_offered_holds_on`, in the transaction that makes
//! the outbox row `sent`), released early by a booking or by the user, and
//! otherwise lapses `OFFERED_TIME_HOLD_DAYS` after it was offered or once its
//! time has passed. Inactive holds never appear anywhere and are pruned.
//!
//! Holds replicate between the user's devices as `EntityType::OfferedTimeHold`:
//! references and times only, never the message.
use super::{serialization_error, Database, DatabaseError, DbResult};
use crate::meeting_policy::{
    MAX_ACTIVE_HOLDS, MAX_HOLD_CONFLICT_TITLE_CHARS, MAX_HOLD_RECIPIENTS, OFFERED_TIME_HOLD_DAYS,
};
use chrono::{DateTime, Duration, SecondsFormat, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use threestrands_sync_protocol::EntityType;

/// One person a hold's times went to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HoldRecipient {
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The calendar event a booking in another conversation put over a held
/// time, recorded so the conflict shows before this device's calendar does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HoldConflict {
    pub title: String,
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OfferedTimeHold {
    pub id: String,
    pub account_id: String,
    /// The draft's conversation (its provider thread id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// For a new message with no conversation yet: the sent message's
    /// provider id, which ties the hold to the conversation it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_message_id: Option<String>,
    pub recipients: Vec<HoldRecipient>,
    pub start: String,
    pub end: String,
    pub offered_at: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at: Option<String>,
    /// `booked` or `manual`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<HoldConflict>,
}

/// A hold as the meeting card shows it in another conversation's search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldBy {
    /// The local conversation the hold belongs to, when it is known here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub recipients: Vec<HoldRecipientView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldRecipientView {
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// An active hold with the time it covers, for an availability search.
#[derive(Debug, Clone)]
pub struct HeldSlot {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub held_by: HeldBy,
}

/// The one format holds store instants in, so SQL can compare them as text.
pub(crate) fn hold_time(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse_time(value: &str) -> DbResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| DatabaseError::invalid("Invalid offered-time hold time"))
}

impl OfferedTimeHold {
    fn payload(&self) -> serde_json::Value {
        serde_json::json!({ "hold": self })
    }

    fn validate(&self) -> DbResult<()> {
        EntityType::OfferedTimeHold
            .validate_payload(&self.payload())
            .map_err(DatabaseError::invalid)?;
        let (start, end) = (parse_time(&self.start)?, parse_time(&self.end)?);
        parse_time(&self.offered_at)?;
        parse_time(&self.expires_at)?;
        if let Some(released) = &self.released_at {
            parse_time(released)?;
        }
        if let Some(conflict) = &self.conflict {
            parse_time(&conflict.start)?;
            parse_time(&conflict.end)?;
        }
        if end <= start {
            return Err(DatabaseError::invalid(
                "An offered time must end after it starts",
            ));
        }
        Ok(())
    }

    /// Unreleased, unexpired, and not yet over.
    pub(crate) fn is_active(&self, now: DateTime<Utc>) -> bool {
        self.released_at.is_none()
            && parse_time(&self.expires_at).is_ok_and(|expires| expires > now)
            && parse_time(&self.end).is_ok_and(|end| end > now)
    }

    fn overlaps(&self, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
        match (parse_time(&self.start), parse_time(&self.end)) {
            (Ok(own_start), Ok(own_end)) => own_start < end && own_end > start,
            _ => false,
        }
    }

    /// Stored instants in the one hold format, so equal records compare equal.
    fn normalized(mut self) -> DbResult<Self> {
        for value in [
            &mut self.start,
            &mut self.end,
            &mut self.offered_at,
            &mut self.expires_at,
        ] {
            *value = hold_time(parse_time(value)?);
        }
        if let Some(released) = &mut self.released_at {
            *released = hold_time(parse_time(released)?);
        }
        Ok(self)
    }
}

const COLUMNS: &str = "id, account_id, thread_id, sent_message_id, recipients_json, start_at, end_at, offered_at, expires_at, released_at, release_reason, conflict_json";

fn hold_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<(OfferedTimeHold, String, Option<String>)> {
    Ok((
        OfferedTimeHold {
            id: row.get(0)?,
            account_id: row.get(1)?,
            thread_id: row.get(2)?,
            sent_message_id: row.get(3)?,
            recipients: Vec::new(),
            start: row.get(5)?,
            end: row.get(6)?,
            offered_at: row.get(7)?,
            expires_at: row.get(8)?,
            released_at: row.get(9)?,
            release_reason: row.get(10)?,
            conflict: None,
        },
        row.get(4)?,
        row.get(11)?,
    ))
}

fn decode(
    (mut hold, recipients, conflict): (OfferedTimeHold, String, Option<String>),
) -> DbResult<OfferedTimeHold> {
    hold.recipients = serde_json::from_str(&recipients).map_err(serialization_error)?;
    hold.conflict = conflict
        .map(|value| serde_json::from_str(&value).map_err(serialization_error))
        .transpose()?;
    Ok(hold)
}

fn query_holds(
    connection: &Connection,
    filter: &str,
    values: impl rusqlite::Params,
) -> DbResult<Vec<OfferedTimeHold>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM offered_time_holds {filter}"
    ))?;
    let rows = statement
        .query_map(values, hold_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(decode).collect()
}

fn get(connection: &Connection, id: &str) -> DbResult<Option<OfferedTimeHold>> {
    Ok(query_holds(connection, "WHERE id=?1", [id])?
        .into_iter()
        .next())
}

fn store(tx: &Transaction<'_>, hold: &OfferedTimeHold, publish: bool) -> DbResult<()> {
    hold.validate()?;
    tx.execute(
        &format!("INSERT INTO offered_time_holds({COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
        ON CONFLICT(id) DO UPDATE SET account_id=excluded.account_id, thread_id=excluded.thread_id,
            sent_message_id=excluded.sent_message_id, recipients_json=excluded.recipients_json,
            start_at=excluded.start_at, end_at=excluded.end_at, offered_at=excluded.offered_at,
            expires_at=excluded.expires_at, released_at=excluded.released_at,
            release_reason=excluded.release_reason, conflict_json=excluded.conflict_json"),
        params![
            hold.id,
            hold.account_id,
            hold.thread_id,
            hold.sent_message_id,
            serde_json::to_string(&hold.recipients).map_err(serialization_error)?,
            hold.start,
            hold.end,
            hold.offered_at,
            hold.expires_at,
            hold.released_at,
            hold.release_reason,
            hold.conflict
                .as_ref()
                .map(|conflict| serde_json::to_string(conflict).map_err(serialization_error))
                .transpose()?,
        ],
    )?;
    // The write is recorded in this transaction while sync is on; otherwise
    // it waits, marked dirty, until sync resumes (`publish_dirty_offered_holds`).
    let enabled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_spaces WHERE enabled=1)",
        [],
        |row| row.get(0),
    )?;
    let recording = publish && (enabled || crate::replicated_sync::enabled());
    tx.execute(
        "UPDATE offered_time_holds SET replica_dirty=?2 WHERE id=?1",
        params![hold.id, publish && !recording],
    )?;
    if recording {
        super::sync_state::record_replicated_write_in_transaction(
            tx,
            EntityType::OfferedTimeHold,
            &hold.id,
            &BTreeSet::from(["hold".to_string()]),
            &hold.payload(),
        )?;
    }
    Ok(())
}

fn record_deletion(tx: &Transaction<'_>, id: &str) -> DbResult<()> {
    let enabled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_spaces WHERE enabled=1)",
        [],
        |row| row.get(0),
    )?;
    if enabled || crate::replicated_sync::enabled() {
        super::sync_state::record_replicated_deletion_in_transaction(
            tx,
            EntityType::OfferedTimeHold,
            id,
        )?;
    }
    Ok(())
}

/// The local conversation a hold belongs to: its draft's thread, or for a new
/// message, the conversation that now holds the sent message.
fn conversation_of(connection: &Connection, hold: &OfferedTimeHold) -> DbResult<Option<String>> {
    if let Some(thread) = &hold.thread_id {
        return Ok(Some(super::threads::local_thread_id(
            &hold.account_id,
            thread,
        )));
    }
    let Some(message) = &hold.sent_message_id else {
        return Ok(None);
    };
    Ok(connection
        .query_row(
            "SELECT m.thread_id FROM messages m JOIN threads t ON t.id=m.thread_id
             WHERE m.id=?1 AND t.account_id=?2",
            params![message, hold.account_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// What an assistant needs to know about a conversation's offered-time holds:
/// unreleased, unexpired holds (including slots whose time has already passed
/// so a follow-up draft can acknowledge them), and whether any hold on the
/// thread was already released as `booked` after a given instant.
#[derive(Debug, Clone, Default)]
pub(crate) struct ThreadHoldsSummary {
    pub unreleased: Vec<OfferedTimeHold>,
    pub booked_after: bool,
}

pub(crate) fn thread_holds_for_agent(
    connection: &Connection,
    account_id: &str,
    thread_id: &str,
    provider_thread_id: &str,
    since_rfc3339: &str,
    now: DateTime<Utc>,
) -> DbResult<ThreadHoldsSummary> {
    let holds = query_holds(
        connection,
        "WHERE account_id = ?1
           AND (thread_id = ?2
                OR (thread_id IS NULL AND sent_message_id IN (SELECT id FROM messages WHERE thread_id = ?3)))
         ORDER BY start_at, id",
        params![account_id, provider_thread_id, thread_id],
    )?;
    let since = parse_time(since_rfc3339).ok();
    let mut summary = ThreadHoldsSummary::default();
    for hold in holds {
        if hold.release_reason.as_deref() == Some("booked") {
            let after = match (
                hold.released_at.as_deref().and_then(|v| parse_time(v).ok()),
                since,
            ) {
                (Some(released), Some(cutoff)) => released >= cutoff,
                _ => false,
            };
            if after {
                summary.booked_after = true;
            }
            continue;
        }
        if hold.released_at.is_none()
            && parse_time(&hold.expires_at).is_ok_and(|expires| expires > now)
        {
            summary.unreleased.push(hold);
        }
    }
    Ok(summary)
}

/// Active holds, soonest-ending first, each with its local conversation.
fn active_holds(
    connection: &Connection,
    now: DateTime<Utc>,
) -> DbResult<Vec<(OfferedTimeHold, Option<String>)>> {
    query_holds(
        connection,
        "WHERE released_at IS NULL AND expires_at > ?1 AND end_at > ?1 ORDER BY end_at, id LIMIT ?2",
        params![hold_time(now), MAX_ACTIVE_HOLDS as i64],
    )?
    .into_iter()
    .filter(|hold| hold.is_active(now))
    .map(|hold| {
        let conversation = conversation_of(connection, &hold)?;
        Ok((hold, conversation))
    })
    .collect()
}

/// Who a draft's times went to: its `To` people, or its `Cc` people when it
/// has no `To`, de-duplicated by address.
fn hold_recipients(draft: &crate::correspondence::Draft) -> Vec<HoldRecipient> {
    let mut seen = BTreeSet::new();
    let to = crate::correspondence::stored_addresses(&draft.to);
    let people = if to.is_empty() {
        crate::correspondence::stored_addresses(&draft.cc)
    } else {
        to
    };
    people
        .into_iter()
        .map(|(name, email)| (name, email.trim().to_ascii_lowercase()))
        .filter(|(_, email)| !email.is_empty() && email.len() <= 320 && seen.insert(email.clone()))
        .take(MAX_HOLD_RECIPIENTS)
        .map(|(name, email)| HoldRecipient {
            email,
            name: Some(name.trim().chars().take(200).collect::<String>())
                .filter(|name| !name.is_empty()),
        })
        .collect()
}

fn release(
    tx: &Transaction<'_>,
    mut hold: OfferedTimeHold,
    reason: &str,
    now: DateTime<Utc>,
) -> DbResult<OfferedTimeHold> {
    hold.released_at = Some(hold_time(now));
    hold.release_reason = Some(reason.to_string());
    store(tx, &hold, true)?;
    Ok(hold)
}

impl Database {
    /// Creates a hold for each time the outbox row's draft offered. Called in
    /// the transaction that moves the row to `sent`, once per row, for an
    /// immediate send and a scheduled one alike, beside
    /// [`Database::finish_linked_tasks_on`]. The message is already gone, so
    /// a hold problem must never fail the send: the savepoint keeps a failed
    /// half-write out of the transaction.
    pub(crate) fn record_offered_holds_on(
        tx: &Transaction<'_>,
        outbox_id: &str,
        at: i64,
    ) -> DbResult<()> {
        let row: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT payload, provider_id FROM outbox_messages WHERE id=?1",
                [outbox_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((payload, provider_id)) = row else {
            return Ok(());
        };
        let Ok(draft) = serde_json::from_str::<crate::correspondence::Draft>(&payload) else {
            return Ok(());
        };
        if draft.offered_times.is_empty() {
            return Ok(());
        }
        tx.execute_batch("SAVEPOINT record_offered_holds")?;
        match Self::record_offered_holds_inner(tx, outbox_id, &draft, provider_id, at) {
            Ok(()) => tx.execute_batch("RELEASE record_offered_holds")?,
            Err(error) => {
                log::warn!(target: "offered_holds", "a sent message's offered times were not held: {error}");
                tx.execute_batch("ROLLBACK TO record_offered_holds; RELEASE record_offered_holds")?
            }
        }
        Ok(())
    }

    fn record_offered_holds_inner(
        tx: &Transaction<'_>,
        outbox_id: &str,
        draft: &crate::correspondence::Draft,
        provider_id: Option<String>,
        at: i64,
    ) -> DbResult<()> {
        let thread_id = draft.thread_id.clone().filter(|id| !id.is_empty());
        let sent_message_id = if thread_id.is_none() {
            provider_id.filter(|id| !id.is_empty())
        } else {
            None
        };
        if thread_id.is_none() && sent_message_id.is_none() {
            return Ok(());
        }
        let recipients = hold_recipients(draft);
        if recipients.is_empty() {
            return Ok(());
        }
        let offered = Utc
            .timestamp_millis_opt(at)
            .single()
            .ok_or_else(|| DatabaseError::invalid("Invalid send time"))?;
        let times: Vec<crate::correspondence::OfferedTime> =
            crate::correspondence::normalized_offered_times(&draft.offered_times)
                .map_err(DatabaseError::invalid)?;
        for time in times {
            let end = parse_time(&time.end)?;
            if end <= offered {
                continue;
            }
            let id = format!("{outbox_id}|{}|{}", time.start, time.end);
            if get(tx, &id)?.is_some() {
                continue;
            }
            let hold = OfferedTimeHold {
                id,
                account_id: draft.account.clone(),
                thread_id: thread_id.clone(),
                sent_message_id: sent_message_id.clone(),
                recipients: recipients.clone(),
                start: time.start,
                end: time.end,
                offered_at: hold_time(offered),
                expires_at: hold_time(offered + Duration::days(OFFERED_TIME_HOLD_DAYS)),
                released_at: None,
                release_reason: None,
                conflict: None,
            };
            store(tx, &hold, true)?;
        }
        Ok(())
    }

    /// Active holds for availability searches, leaving out the conversation
    /// the search is for: its own offered times show plainly.
    pub(crate) fn held_slots(&self, except_thread: Option<&str>) -> DbResult<Vec<HeldSlot>> {
        let now = Utc::now();
        self.with_connection(|connection| {
            let mut slots = Vec::new();
            for (hold, conversation) in active_holds(connection, now)? {
                if except_thread.is_some() && conversation.as_deref() == except_thread {
                    continue;
                }
                slots.push(HeldSlot {
                    start: parse_time(&hold.start)?,
                    end: parse_time(&hold.end)?,
                    held_by: HeldBy {
                        thread_id: conversation,
                        recipients: hold
                            .recipients
                            .into_iter()
                            .map(|recipient| HoldRecipientView {
                                email: recipient.email,
                                name: recipient.name,
                            })
                            .collect(),
                    },
                });
            }
            Ok(slots)
        })
    }

    /// This conversation's active holds, earliest first.
    pub(crate) fn conversation_offered_holds(
        &self,
        thread_id: &str,
    ) -> DbResult<Vec<OfferedTimeHold>> {
        let now = Utc::now();
        self.with_connection(|connection| {
            let mut holds: Vec<_> = active_holds(connection, now)?
                .into_iter()
                .filter(|(_, conversation)| conversation.as_deref() == Some(thread_id))
                .map(|(hold, _)| hold)
                .collect();
            holds.sort_by(|left, right| left.start.cmp(&right.start).then(left.id.cmp(&right.id)));
            Ok(holds)
        })
    }

    /// Releases this conversation's active holds (only `ids` when given) and
    /// returns them. A `booked` release names the event that booked the
    /// conversation; any other conversation's active hold it overlaps is
    /// marked conflicted with it, so that card warns before its calendar
    /// catches up.
    pub(crate) fn release_offered_holds(
        &self,
        thread_id: &str,
        ids: Option<&[String]>,
        reason: &str,
        booked: Option<&HoldConflict>,
    ) -> DbResult<Vec<OfferedTimeHold>> {
        if !["booked", "manual"].contains(&reason) {
            return Err(DatabaseError::invalid("Unknown hold release reason"));
        }
        let booked = booked
            .map(
                |event| -> DbResult<(HoldConflict, DateTime<Utc>, DateTime<Utc>)> {
                    let (start, end) = (parse_time(&event.start)?, parse_time(&event.end)?);
                    Ok((
                        HoldConflict {
                            title: event
                                .title
                                .trim()
                                .chars()
                                .take(MAX_HOLD_CONFLICT_TITLE_CHARS)
                                .collect(),
                            start: hold_time(start),
                            end: hold_time(end),
                        },
                        start,
                        end,
                    ))
                },
            )
            .transpose()?;
        let now = Utc::now();
        self.with_transaction(|tx| {
            let mut released = Vec::new();
            let active = active_holds(tx, now)?;
            for (hold, conversation) in &active {
                if conversation.as_deref() != Some(thread_id)
                    || ids.is_some_and(|ids| !ids.contains(&hold.id))
                {
                    continue;
                }
                released.push(release(tx, hold.clone(), reason, now)?);
            }
            if reason == "booked" {
                if let Some((event, start, end)) = &booked {
                    for (hold, conversation) in active {
                        if conversation.as_deref() == Some(thread_id)
                            || !hold.overlaps(*start, *end)
                            || hold.conflict.as_ref() == Some(event)
                        {
                            continue;
                        }
                        let mut marked = hold;
                        marked.conflict = Some(event.clone());
                        store(tx, &marked, true)?;
                    }
                }
            }
            Ok(released)
        })
    }

    /// A calendar event was created from `message_id`: its conversation is
    /// booked, so that conversation's holds are released.
    pub(crate) fn release_offered_holds_for_message(
        &self,
        message_id: &str,
        event: Option<&HoldConflict>,
    ) -> DbResult<Vec<OfferedTimeHold>> {
        let thread: Option<String> = self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT thread_id FROM messages WHERE id=?1",
                    [message_id],
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        match thread {
            Some(thread) => self.release_offered_holds(&thread, None, "booked", event),
            None => Ok(Vec::new()),
        }
    }

    /// Removes holds that have lapsed (expired or over). A released hold stays
    /// until then, so its release reaches the user's other devices.
    pub(crate) fn prune_offered_holds(&self, now: DateTime<Utc>) -> DbResult<usize> {
        let now = hold_time(now);
        self.with_transaction(|tx| {
            let ids = tx
                .prepare(
                    "SELECT id FROM offered_time_holds WHERE expires_at <= ?1 OR end_at <= ?1",
                )?
                .query_map([&now], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for id in &ids {
                tx.execute("DELETE FROM offered_time_holds WHERE id=?1", [id])?;
                record_deletion(tx, id)?;
            }
            Ok(ids.len())
        })
    }

    /// Every stored hold, for replica reconciliation.
    pub(crate) fn list_offered_hold_records(&self) -> DbResult<Vec<OfferedTimeHold>> {
        self.with_connection(|connection| query_holds(connection, "ORDER BY id", []))
    }

    pub(crate) fn publish_dirty_offered_holds(&self) -> DbResult<()> {
        self.with_transaction(|tx| {
            for hold in query_holds(tx, "WHERE replica_dirty=1", [])? {
                store(tx, &hold, true)?;
            }
            Ok(())
        })
    }

    /// Applies a hold another device recorded. A release or conflict either
    /// side knows is kept, so concurrent changes never bring a hold back.
    pub(crate) fn upsert_synced_offered_hold(&self, incoming: &OfferedTimeHold) -> DbResult<()> {
        incoming.validate()?;
        let incoming = incoming.clone().normalized()?;
        self.with_transaction(|tx| {
            let local = get(tx, &incoming.id)?;
            let mut merged = incoming.clone();
            if let Some(local) = &local {
                if merged.released_at.is_none() && local.released_at.is_some() {
                    merged.released_at = local.released_at.clone();
                    merged.release_reason = local.release_reason.clone();
                }
                if merged.conflict.is_none() {
                    merged.conflict = local.conflict.clone();
                }
            }
            if local.as_ref() == Some(&merged) {
                return Ok(());
            }
            // Publish only what this device adds to the incoming record.
            store(tx, &merged, merged != incoming)
        })
    }

    pub(crate) fn delete_synced_offered_hold(&self, id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute("DELETE FROM offered_time_holds WHERE id=?1", [id])?;
            Ok(())
        })
    }

    /// The account's holds, for removing the account everywhere.
    pub(crate) fn offered_hold_ids_for_account(&self, account: &str) -> DbResult<Vec<String>> {
        self.with_connection(|connection| {
            Ok(connection
                .prepare("SELECT id FROM offered_time_holds WHERE account_id=?1 COLLATE NOCASE")?
                .query_map([account], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
    }
}

#[cfg(test)]
#[path = "tests/offered_holds.rs"]
mod tests;
