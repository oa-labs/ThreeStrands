//! Persistent conversation return schedules. Mail stays with the provider;
//! only account/thread/message references and the chosen time replicate.
//!
//! Gmail conversations have two local thread-ID schemes for the same native
//! thread: the canonical hexadecimal Gmail ID (Gmail API and converted
//! Gmail-over-IMAP) and the legacy `imap:gmail-thread:<sha256>` hash (plain
//! Gmail-over-IMAP). `snooze_aliases` binds both schemes to one logical ID, and
//! every snooze action is resolved across the whole alias group so a schedule
//! created on one connection mode cannot be woken after an archive on another.
use super::search::with_mail_filters;
use super::{serialization_error, Database, DatabaseError, DbResult};
use crate::{
    mime::NormalizedMessage,
    models::{MailMessageFilter, ThreadMutation, ThreadPage},
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use threestrands_sync_protocol::EntityType;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationSnooze {
    pub id: String,
    pub account_id: String,
    pub provider_thread_id: String,
    pub until: String,
    pub state: String,
    pub message_ids: Vec<String>,
    #[serde(default)]
    pub references: Vec<String>,
}

impl ConversationSnooze {
    fn validate(&self) -> DbResult<()> {
        EntityType::ConversationSnooze
            .validate_payload(&serde_json::json!({"schedule": self}))
            .map_err(DatabaseError::invalid)?;
        if self.id != super::threads::local_thread_id(&self.account_id, &self.provider_thread_id)
            || DateTime::parse_from_rfc3339(&self.until).is_err()
        {
            return Err(DatabaseError::invalid("Invalid conversation snooze"));
        }
        Ok(())
    }

    fn state_rank(&self) -> u8 {
        state_rank(&self.state)
    }
}

fn state_rank(state: &str) -> u8 {
    match state {
        "active" => 0,
        "returned" => 1,
        "cancelled" => 2,
        _ => 0,
    }
}

fn local_id(account: &str, provider_thread_id: &str) -> String {
    super::threads::local_thread_id(account, provider_thread_id)
}

fn provider_part<'a>(full_id: &'a str, account: &str) -> &'a str {
    full_id
        .strip_prefix(account)
        .and_then(|rest| rest.strip_prefix(':'))
        .unwrap_or(full_id)
}

fn is_native_gmail_id(provider_id: &str) -> bool {
    super::accounts::canonical_gmail_id(provider_id).is_some()
}

fn legacy_gmail_provider_id(account: &str, native: &str) -> String {
    crate::provider::imap::gmail_thread_id(account, native)
}

struct StoredSnooze {
    item: ConversationSnooze,
    local_alias: bool,
}

fn stored_from_row(json: String, local_alias: i64) -> DbResult<StoredSnooze> {
    Ok(StoredSnooze {
        item: serde_json::from_str(&json).map_err(serialization_error)?,
        local_alias: local_alias != 0,
    })
}

fn all_records(connection: &Connection, account: Option<&str>) -> DbResult<Vec<StoredSnooze>> {
    let mut statement = connection.prepare(
        "SELECT record_json, local_alias FROM conversation_snoozes
         WHERE (?1 IS NULL OR account_id=?1)",
    )?;
    let rows = statement.query_map([account], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut records = Vec::new();
    for row in rows {
        let (json, local_alias) = row?;
        records.push(stored_from_row(json, local_alias)?);
    }
    Ok(records)
}

fn get(tx: &Transaction<'_>, id: &str) -> DbResult<Option<StoredSnooze>> {
    let row: Option<(String, i64)> = tx
        .query_row(
            "SELECT record_json, local_alias FROM conversation_snoozes WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.map(|(json, local_alias)| stored_from_row(json, local_alias))
        .transpose()
}

fn recording_enabled(tx: &Transaction<'_>) -> DbResult<bool> {
    let enabled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_spaces WHERE enabled=1)",
        [],
        |row| row.get(0),
    )?;
    Ok(enabled || crate::replicated_sync::enabled())
}

fn store(tx: &Transaction<'_>, item: &ConversationSnooze, publish: bool) -> DbResult<()> {
    item.validate()?;
    tx.execute(
        "INSERT INTO conversation_snoozes(id, account_id, record_json, local_alias) VALUES (?1,?2,?3,0)
        ON CONFLICT(id) DO UPDATE SET record_json=excluded.record_json, local_alias=0",
        params![
            item.id,
            item.account_id,
            serde_json::to_string(item).map_err(serialization_error)?
        ],
    )?;
    let recording = publish && recording_enabled(tx)?;
    tx.execute(
        "UPDATE conversation_snoozes SET replica_dirty=?2 WHERE id=?1",
        params![item.id, publish && !recording],
    )?;
    if recording {
        super::sync_state::record_replicated_write_in_transaction(
            tx,
            EntityType::ConversationSnooze,
            &item.id,
            &["schedule".to_string()].into(),
            &serde_json::json!({"schedule": item}),
        )?;
    }
    Ok(())
}

/// A device-local mirror of a snooze stored under an alias ID. It lets every
/// exact-ID thread query (inbox, unread, search, retention, pending-work guard)
/// recognise the conversation as snoozed on this device's local thread ID.
/// Mirrors are derived state and are never published as sync entities.
fn store_mirror(tx: &Transaction<'_>, item: &ConversationSnooze) -> DbResult<()> {
    item.validate()?;
    tx.execute(
        "INSERT INTO conversation_snoozes(id, account_id, record_json, pending_apply, replica_dirty, local_alias)
         VALUES (?1,?2,?3,?4,0,1)
         ON CONFLICT(id) DO UPDATE SET record_json=excluded.record_json,
            pending_apply=excluded.pending_apply, replica_dirty=0, local_alias=1",
        params![
            item.id,
            item.account_id,
            serde_json::to_string(item).map_err(serialization_error)?,
            i64::from(item.state == "active")
        ],
    )?;
    Ok(())
}

fn set_alias(connection: &Connection, account: &str, alias: &str, logical: &str) -> DbResult<()> {
    if alias == logical {
        return Ok(());
    }
    connection.execute(
        "INSERT INTO snooze_aliases(account_id, alias_id, logical_id) VALUES (?1,?2,?3)
         ON CONFLICT(account_id, alias_id) DO UPDATE SET logical_id=excluded.logical_id",
        params![account, alias, logical],
    )?;
    Ok(())
}

fn logical_of(connection: &Connection, account: &str, full_id: &str) -> DbResult<String> {
    let alias: Option<String> = connection
        .query_row(
            "SELECT logical_id FROM snooze_aliases WHERE account_id=?1 AND alias_id=?2",
            params![account, full_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(alias.unwrap_or_else(|| full_id.to_string()))
}

/// The native Gmail hexadecimal thread ID behind `full_id`, from stored Gmail
/// evidence or from a canonical provider ID.
fn native_gmail_for(
    connection: &Connection,
    account: &str,
    full_id: &str,
) -> DbResult<Option<String>> {
    let provider = provider_part(full_id, account);
    let bound: Option<String> = connection
        .query_row(
            "SELECT gmail_thread_id FROM imap_gmail_threads
             WHERE account_id=?1 AND (thread_id=?2 OR gmail_thread_id=?2)
             ORDER BY gmail_thread_id LIMIT 1",
            params![account, provider],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(native) = bound.filter(|id| is_native_gmail_id(id)) {
        return Ok(Some(native));
    }
    let observed: Option<String> = connection
        .query_row(
            "SELECT e.gmail_thread_id FROM imap_gmail_message_threads e
             JOIN messages m ON m.id=e.message_id JOIN threads t ON t.id=m.thread_id
             WHERE e.account_id=?1 AND t.id=?2 AND e.gmail_thread_id IS NOT NULL
               AND e.conflicted=0 LIMIT 1",
            params![account, full_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(native) = observed.filter(|id| is_native_gmail_id(id)) {
        return Ok(Some(native));
    }
    if is_native_gmail_id(provider) {
        return Ok(Some(provider.to_string()));
    }
    Ok(None)
}

/// Registers the canonical and legacy hashed snooze identities for a native
/// Gmail conversation bound to `bound_local` on this device.
pub(super) fn register_gmail_thread_alias(
    connection: &Connection,
    account: &str,
    native: &str,
    bound_local: &str,
) -> DbResult<()> {
    if !is_native_gmail_id(native) {
        return Ok(());
    }
    let logical = local_id(account, native);
    set_alias(connection, account, &logical, &logical)?;
    set_alias(
        connection,
        account,
        &local_id(account, &legacy_gmail_provider_id(account, native)),
        &logical,
    )?;
    set_alias(
        connection,
        account,
        &local_id(account, bound_local),
        &logical,
    )?;
    Ok(())
}

/// Resolves a local thread or snooze ID to its logical identity, registering
/// any equivalent Gmail identities discovered in the process.
fn ensure_alias(tx: &Transaction<'_>, account: &str, full_id: &str) -> DbResult<String> {
    if let Some(native) = native_gmail_for(tx, account, full_id)? {
        let bound: Option<String> = tx
            .query_row(
                "SELECT thread_id FROM imap_gmail_threads WHERE account_id=?1 AND gmail_thread_id=?2",
                params![account, native],
                |row| row.get(0),
            )
            .optional()?;
        register_gmail_thread_alias(tx, account, &native, bound.as_deref().unwrap_or(&native))?;
        return Ok(local_id(account, &native));
    }
    logical_of(tx, account, full_id)
}

/// Every local thread/snooze ID equivalent to `logical`, including IDs known
/// only through `imap_gmail_threads` and the computed legacy hash.
fn alias_ids_for(
    connection: &Connection,
    account: &str,
    logical: &str,
) -> DbResult<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    ids.insert(logical.to_string());
    let mut statement = connection
        .prepare("SELECT alias_id FROM snooze_aliases WHERE account_id=?1 AND logical_id=?2")?;
    for row in statement.query_map(params![account, logical], |row| row.get::<_, String>(0))? {
        ids.insert(row?);
    }
    let native = provider_part(logical, account);
    if is_native_gmail_id(native) {
        ids.insert(local_id(
            account,
            &legacy_gmail_provider_id(account, native),
        ));
        let mut bound = connection.prepare(
            "SELECT thread_id FROM imap_gmail_threads WHERE account_id=?1 AND gmail_thread_id=?2",
        )?;
        for row in bound.query_map(params![account, native], |row| row.get::<_, String>(0))? {
            ids.insert(local_id(account, &row?));
        }
    }
    Ok(ids)
}

/// This device's local thread ID for `logical`, preferring a thread already
/// cached here so mutations and provider actions target the right ID.
fn local_thread_for(tx: &Transaction<'_>, account: &str, logical: &str) -> DbResult<String> {
    let aliased: Option<String> = tx
        .query_row(
            "SELECT t.id FROM threads t
             JOIN snooze_aliases a ON a.account_id=t.account_id AND a.alias_id=t.id
             WHERE t.account_id=?1 AND a.logical_id=?2 ORDER BY t.id LIMIT 1",
            params![account, logical],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(thread) = aliased {
        return Ok(thread);
    }
    let mut statement = tx.prepare("SELECT id FROM threads WHERE account_id=?1 ORDER BY id")?;
    let local_threads = statement
        .query_map([account], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for candidate in &local_threads {
        if logical_of(tx, account, candidate)? == logical {
            return Ok(candidate.clone());
        }
    }
    let native = provider_part(logical, account);
    if is_native_gmail_id(native) {
        let bound: Option<String> = tx
            .query_row(
                "SELECT thread_id FROM imap_gmail_threads WHERE account_id=?1 AND gmail_thread_id=?2",
                params![account, native],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(bound) = bound {
            return Ok(local_id(account, &bound));
        }
    }
    Ok(logical.to_string())
}

fn local_message_ids_and_references(
    tx: &Transaction<'_>,
    account: &str,
    thread_id: &str,
) -> DbResult<(Vec<String>, Vec<String>)> {
    let mut statement = tx.prepare("SELECT id FROM messages WHERE thread_id=?1 ORDER BY id")?;
    let message_ids = statement
        .query_map([thread_id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    let mut statement = tx.prepare(
        "SELECT DISTINCT token FROM imap_message_tokens
         WHERE account_id=?1 AND message_id IN (SELECT id FROM messages WHERE thread_id=?2)
         ORDER BY token",
    )?;
    let references = statement
        .query_map(params![account, thread_id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|token| {
            token.contains('@') && token.is_ascii() && !token.chars().any(char::is_control)
        })
        .collect();
    Ok((message_ids, references))
}

/// The winning replicated schedule for `item.id` when the replica holds one,
/// otherwise the local row. Replicated state is authoritative for group
/// convergence (a stale local row must not keep an alias active).
fn resolved_schedule(
    connection: &Connection,
    item: &ConversationSnooze,
) -> DbResult<ConversationSnooze> {
    let recorded: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_values WHERE entity_type=?1 AND entity_id=?2)",
        params![EntityType::ConversationSnooze.as_str(), item.id],
        |row| row.get(0),
    )?;
    if !recorded {
        return Ok(item.clone());
    }
    let Some(value) = super::sync_state::conversation_snooze_winner(connection, &item.id)? else {
        return Ok(item.clone());
    };
    let winner: ConversationSnooze = serde_json::from_value(value).map_err(serialization_error)?;
    winner.validate()?;
    Ok(winner)
}

fn pending_apply_for(connection: &Connection, id: &str) -> i64 {
    connection
        .query_row(
            "SELECT pending_apply FROM conversation_snoozes WHERE id=?1",
            [id],
            |row| row.get(0),
        )
        .unwrap_or(0)
}

fn group_records(
    connection: &Connection,
    account: &str,
    logical: &str,
) -> DbResult<Vec<ConversationSnooze>> {
    let ids = alias_ids_for(connection, account, logical)?;
    let mut records = Vec::new();
    for stored in all_records(connection, Some(account))? {
        if stored.item.account_id == account && ids.contains(&stored.item.id) && !stored.local_alias
        {
            records.push(resolved_schedule(connection, &stored.item)?);
        }
    }
    // Also consider alias IDs whose replica state exists without a local row.
    let mut statement = connection.prepare(
        "SELECT DISTINCT entity_id FROM sync_values
         WHERE entity_type=?1 AND field='schedule' AND entity_id LIKE ?2",
    )?;
    let prefix = format!("{account}:%");
    let synced = statement
        .query_map(
            params![EntityType::ConversationSnooze.as_str(), prefix],
            |row| row.get::<_, String>(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    for entity_id in synced {
        if !ids.contains(&entity_id) || records.iter().any(|existing| existing.id == entity_id) {
            continue;
        }
        let Some(value) = super::sync_state::conversation_snooze_winner(connection, &entity_id)?
        else {
            continue;
        };
        let item: ConversationSnooze =
            serde_json::from_value(value).map_err(serialization_error)?;
        item.validate()?;
        if item.account_id == account {
            records.push(item);
        }
    }
    Ok(records)
}

/// The one effective schedule for a logical Gmail conversation: the most
/// terminal state wins, with `until` and ID breaking ties deterministically.
fn effective_record(
    connection: &Connection,
    account: &str,
    logical: &str,
) -> DbResult<Option<ConversationSnooze>> {
    let mut best: Option<ConversationSnooze> = None;
    for item in group_records(connection, account, logical)? {
        let better = best.as_ref().is_none_or(|current| {
            (
                item.state_rank(),
                DateTime::parse_from_rfc3339(&item.until).ok(),
                item.id.as_str(),
            ) > (
                current.state_rank(),
                DateTime::parse_from_rfc3339(&current.until).ok(),
                current.id.as_str(),
            )
        });
        if better {
            best = Some(item);
        }
    }
    Ok(best)
}

/// Publishes a schedule for an alias ID without creating a local snooze row.
/// Peers using either Gmail thread-ID scheme then see the same entity state,
/// while this device keeps one local row for its own thread identity.
fn publish_alias_schedule(
    tx: &Transaction<'_>,
    alias_id: &str,
    state: &str,
    until: &str,
) -> DbResult<()> {
    if !recording_enabled(tx)? {
        return Ok(());
    }
    if state == "cancelled" {
        let already_cancelled = super::sync_state::conversation_snooze_winner(tx, alias_id)?
            .and_then(|value| {
                serde_json::from_value::<ConversationSnooze>(value)
                    .ok()
                    .map(|item| item.state == "cancelled")
            })
            .unwrap_or(false);
        if already_cancelled {
            return Ok(());
        }
    }
    let Some((account, provider_thread_id)) = alias_id.split_once(':') else {
        return Ok(());
    };
    let alias_record = ConversationSnooze {
        id: alias_id.to_string(),
        account_id: account.to_string(),
        provider_thread_id: provider_thread_id.to_string(),
        until: until.to_string(),
        state: state.to_string(),
        message_ids: vec![],
        references: vec![],
    };
    alias_record.validate()?;
    super::sync_state::record_replicated_write_in_transaction(
        tx,
        EntityType::ConversationSnooze,
        alias_id,
        &["schedule".to_string()].into(),
        &serde_json::json!({"schedule": alias_record}),
    )
}

/// Sets `state` on all replicated alias rows of a group and refreshes the
/// local mirror. Only one caller executes `return_to_inbox`, so aliases can
/// never independently unarchive the same conversation.
fn set_group_state(
    tx: &Transaction<'_>,
    account: &str,
    logical: &str,
    state: &str,
    publish: bool,
) -> DbResult<()> {
    let ids = alias_ids_for(tx, account, logical)?;
    for stored in all_records(tx, Some(account))? {
        let item = &stored.item;
        if item.account_id != account || !ids.contains(&item.id) || stored.local_alias {
            continue;
        }
        if item.state == state {
            if state != "active" {
                tx.execute(
                    "UPDATE conversation_snoozes SET pending_apply=0 WHERE id=?1",
                    [&item.id],
                )?;
            }
            continue;
        }
        let mut updated = item.clone();
        updated.state = state.to_string();
        store(tx, &updated, publish)?;
        if state != "active" {
            tx.execute(
                "UPDATE conversation_snoozes SET pending_apply=0 WHERE id=?1",
                [&updated.id],
            )?;
        }
    }
    reconcile_group(tx, account, logical, false)
}

/// Ensures the group has a single effective state and a mirror on this device's
/// local thread ID. When `publish` is true, lower-ranked local alias rows are
/// converged to the winning state in the replica too.
fn reconcile_group(
    tx: &Transaction<'_>,
    account: &str,
    logical: &str,
    publish: bool,
) -> DbResult<()> {
    let Some(effective) = effective_record(tx, account, logical)? else {
        // A tombstone-only group has no local snooze state; drop any stale mirror.
        let ids = alias_ids_for(tx, account, logical)?;
        for stored in all_records(tx, Some(account))? {
            if stored.item.account_id == account
                && stored.local_alias
                && ids.contains(&stored.item.id)
            {
                tx.execute(
                    "DELETE FROM conversation_snoozes WHERE id=?1",
                    [&stored.item.id],
                )?;
            }
        }
        return Ok(());
    };
    let mut transitioned_to_cancelled = false;
    if publish {
        let ids = alias_ids_for(tx, account, logical)?;
        for stored in all_records(tx, Some(account))? {
            let item = &stored.item;
            if item.account_id == account
                && !stored.local_alias
                && ids.contains(&item.id)
                && item.state_rank() < effective.state_rank()
                && item.state != effective.state
            {
                let mut updated = item.clone();
                updated.state = effective.state.clone();
                store(tx, &updated, true)?;
                if effective.state != "active" {
                    tx.execute(
                        "UPDATE conversation_snoozes SET pending_apply=0 WHERE id=?1",
                        [&updated.id],
                    )?;
                }
                if effective.state == "cancelled" {
                    transitioned_to_cancelled = true;
                }
            }
        }
    }
    let local_thread = local_thread_for(tx, account, logical)?;
    if transitioned_to_cancelled {
        cancel_pending_unarchive_for_group(tx, account, logical, &local_thread)?;
    }
    // If this device's local thread already owns a replicated snooze row, no
    // derived mirror is needed.
    let has_real_row = get(tx, &local_thread)?.is_some_and(|stored| !stored.local_alias);
    if has_real_row {
        return Ok(());
    }
    let (message_ids, references) = local_message_ids_and_references(tx, account, &local_thread)?;
    let pending = i64::from(pending_apply_for(tx, &effective.id) != 0);
    let local_provider = provider_part(&local_thread, account).to_string();
    let mut mirror = ConversationSnooze {
        id: local_thread,
        account_id: account.to_string(),
        provider_thread_id: local_provider,
        until: effective.until.clone(),
        state: effective.state.clone(),
        message_ids,
        references,
    };
    if mirror.state != "active" {
        mirror.message_ids.clear();
    }
    store_mirror(tx, &mirror)?;
    tx.execute(
        "UPDATE conversation_snoozes SET pending_apply=?2 WHERE id=?1",
        params![
            mirror.id,
            if mirror.state == "active" { pending } else { 0 }
        ],
    )?;
    Ok(())
}

/// Startup and connection-switch reconciliation: register every known Gmail
/// canonical/legacy alias pair, then converge and mirror existing snooze rows.
pub(super) fn reconcile_all_snooze_aliases(tx: &Transaction<'_>) -> DbResult<()> {
    let mut statement = tx.prepare("SELECT email FROM accounts")?;
    let accounts = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for account in accounts {
        reconcile_account_aliases(tx, &account)?;
    }
    Ok(())
}

impl Database {
    pub(super) fn reconcile_all_snooze_aliases(&self) -> DbResult<()> {
        self.with_transaction(reconcile_all_snooze_aliases)
    }
}

pub(super) fn reconcile_account_aliases(tx: &Transaction<'_>, account: &str) -> DbResult<()> {
    let mut local_snooze_ids = BTreeSet::new();
    for stored in all_records(tx, Some(account))? {
        if stored.item.account_id == account && !stored.local_alias {
            local_snooze_ids.insert(stored.item.id.clone());
        }
    }
    let prefix = format!("{account}:%");
    let mut synced = tx.prepare(
        "SELECT DISTINCT entity_id FROM sync_values
         WHERE entity_type=?1 AND entity_id LIKE ?2",
    )?;
    for row in synced.query_map(
        params![EntityType::ConversationSnooze.as_str(), prefix],
        |row| row.get::<_, String>(0),
    )? {
        local_snooze_ids.insert(row?);
    }
    if local_snooze_ids.is_empty() {
        return Ok(());
    }
    let bindings: Vec<(String, String)> = {
        let mut statement = tx.prepare(
            "SELECT gmail_thread_id, thread_id FROM imap_gmail_threads WHERE account_id=?1",
        )?;
        let rows = statement
            .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let mut logicals = BTreeSet::new();
    for stored in all_records(tx, Some(account))? {
        if stored.item.account_id == account && !stored.local_alias {
            logicals.insert(ensure_alias(tx, account, &stored.item.id)?);
        }
    }
    for (native, bound) in &bindings {
        let canonical = local_id(account, native);
        let legacy = local_id(account, &legacy_gmail_provider_id(account, native));
        let local = local_id(account, bound);
        if local_snooze_ids.contains(&canonical)
            || local_snooze_ids.contains(&legacy)
            || local_snooze_ids.contains(&local)
        {
            register_gmail_thread_alias(tx, account, native, bound)?;
            logicals.insert(canonical);
        }
    }
    for logical in logicals {
        reconcile_group(tx, account, &logical, true)?;
    }
    Ok(())
}

/// This device's Reading & Triage choice, mirrored from the webview so returns
/// that happen while no window is open follow it too. Absent means off.
const RETURNS_UNREAD_KEY: &str = "snooze_returns_unread";

fn returns_unread(connection: &rusqlite::Connection) -> DbResult<bool> {
    Ok(connection
        .query_row(
            "SELECT value FROM compose_settings WHERE key=?1",
            [RETURNS_UNREAD_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .is_some_and(|value| value == "true"))
}

fn cancel_pending_unarchive_mutations(
    tx: &Transaction<'_>,
    account: &str,
    thread_id: &str,
) -> DbResult<usize> {
    let deleted = tx.execute(
        "DELETE FROM mutations
         WHERE account_id = ?1 AND thread_id = ?2 AND kind = 'archive' AND state = 'pending'
           AND json_extract(payload_json, '$.value') = 0",
        params![account, thread_id],
    )?;
    if deleted > 0 {
        log::info!(
            target: crate::imap_diagnostics::LOG_TARGET,
            "snooze_cancel_pending_unarchive account={account} thread_id={thread_id} deleted={deleted}"
        );
    }
    Ok(deleted)
}

fn cancel_pending_unarchive_for_group(
    tx: &Transaction<'_>,
    account: &str,
    logical: &str,
    local_thread: &str,
) -> DbResult<()> {
    let mut targets = alias_ids_for(tx, account, logical)?;
    targets.insert(local_thread.to_string());
    for target in targets {
        cancel_pending_unarchive_mutations(tx, account, &target)?;
    }
    Ok(())
}

fn return_to_inbox(tx: &Transaction<'_>, thread_id: &str, reason: &'static str) -> DbResult<()> {
    let eligible: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1 AND trashed=0
        AND NOT EXISTS(SELECT 1 FROM json_each(labels_json) WHERE value='SPAM'))",
        [thread_id],
        |row| row.get(0),
    )?;
    if eligible {
        log::info!(
            target: crate::imap_diagnostics::LOG_TARGET,
            "snooze_return_to_inbox thread_id={thread_id} reason={reason}"
        );
        Database::apply_mutation(
            tx,
            &ThreadMutation::Archive {
                thread_id: thread_id.to_string(),
                value: false,
            },
        )?;
        if returns_unread(tx)? {
            Database::apply_mutation(
                tx,
                &ThreadMutation::Read {
                    thread_id: thread_id.to_string(),
                    value: false,
                },
            )?;
        }
    }
    Ok(())
}

impl Database {
    #[cfg(test)]
    pub fn snooze_returns_unread(&self) -> DbResult<bool> {
        self.with_connection(returns_unread)
    }

    pub fn set_snooze_returns_unread(&self, value: bool) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO compose_settings VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![RETURNS_UNREAD_KEY, value.to_string()],
            )?;
            Ok(())
        })
    }

    /// One transaction covers the entire batch, the archive queue, and replica.
    pub fn snooze_threads(&self, ids: &[String], until: &str) -> DbResult<Vec<ConversationSnooze>> {
        let due = DateTime::parse_from_rfc3339(until)
            .map_err(|_| DatabaseError::invalid("Choose a valid return time"))?;
        if due <= Utc::now() {
            return Err(DatabaseError::invalid("Choose a future return time"));
        }
        let until = due.with_timezone(&Utc).to_rfc3339();
        self.with_transaction(|tx| {
            let mut result = Vec::new();
            for id in ids.iter().collect::<std::collections::BTreeSet<_>>() {
                let (account_id, provider_thread_id, eligible): (String, String, bool) = tx.query_row(
                    "SELECT account_id, provider_thread_id, trashed=0 AND NOT EXISTS(SELECT 1 FROM json_each(labels_json) WHERE value='SPAM') FROM threads WHERE id=?1",
                    [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).optional()?.ok_or(DatabaseError::NotFound("Thread"))?;
                if !eligible {
                    return Err(DatabaseError::invalid("Trash and spam cannot be snoozed"));
                }
                let (message_ids, references) =
                    local_message_ids_and_references(tx, &account_id, id)?;
                let item = ConversationSnooze {
                    id: id.clone(),
                    account_id,
                    provider_thread_id,
                    until: until.clone(),
                    state: "active".into(),
                    message_ids,
                    references,
                };
                store(tx, &item, true)?;
                let logical = ensure_alias(tx, &item.account_id, id)?;
                // A fresh local schedule supersedes any cancellation tombstone
                // under the equivalent alias IDs on every peer.
                for alias in alias_ids_for(tx, &item.account_id, &logical)? {
                    if alias == item.id {
                        continue;
                    }
                    publish_alias_schedule(tx, &alias, "active", &item.until)?;
                }
                reconcile_group(tx, &item.account_id, &logical, true)?;
                Self::apply_mutation(
                    tx,
                    &ThreadMutation::Archive {
                        thread_id: id.clone(),
                        value: true,
                    },
                )?;
                result.push(item);
            }
            Ok(result)
        })
    }

    pub fn return_snoozed_threads(&self, ids: &[String]) -> DbResult<()> {
        self.with_transaction(|tx| {
            for id in ids {
                let Some(stored) = get(tx, id)? else {
                    continue;
                };
                let item = &stored.item;
                let logical = ensure_alias(tx, &item.account_id, id)?;
                let local_thread = local_thread_for(tx, &item.account_id, &logical)?;
                set_group_state(tx, &item.account_id, &logical, "returned", true)?;
                return_to_inbox(tx, &local_thread, "manual_return")?;
            }
            Ok(())
        })
    }

    /// Undo restores each prior schedule or original archive state atomically.
    pub fn restore_snoozes(
        &self,
        records: &[ConversationSnooze],
        archived_ids: &[String],
    ) -> DbResult<()> {
        self.with_transaction(|tx| {
            for item in records {
                item.validate()?;
                if get(tx, &item.id)?.is_none() {
                    return Err(DatabaseError::NotFound("Snooze"));
                }
                store(tx, item, true)?;
                let logical = ensure_alias(tx, &item.account_id, &item.id)?;
                reconcile_group(tx, &item.account_id, &logical, true)?;
                Self::apply_mutation(
                    tx,
                    &ThreadMutation::Archive {
                        thread_id: item.id.clone(),
                        value: item.state == "active" || archived_ids.contains(&item.id),
                    },
                )?;
            }
            Ok(())
        })
    }

    pub fn publish_dirty_snoozes(&self) -> DbResult<()> {
        self.with_transaction(|tx| {
            let mut statement = tx.prepare(
                "SELECT record_json FROM conversation_snoozes WHERE replica_dirty=1 AND local_alias=0",
            )?;
            let records = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for json in records {
                let item: ConversationSnooze =
                    serde_json::from_str(&json).map_err(serialization_error)?;
                store(tx, &item, true)?;
            }
            Ok(())
        })
    }

    pub(super) fn migrate_snooze_alias(
        tx: &Transaction<'_>,
        old: &str,
        survivor: &str,
        provider_id: &str,
    ) -> DbResult<()> {
        if let Some(stored) = get(tx, old)? {
            let mut item = stored.item;
            if item.state == "active" {
                let mut replacement = item.clone();
                replacement.id = survivor.to_string();
                replacement.provider_thread_id = provider_id.to_string();
                if get(tx, survivor)?.is_none() {
                    store(tx, &replacement, true)?;
                    tx.execute(
                        "UPDATE conversation_snoozes SET pending_apply=1 WHERE id=?1",
                        [survivor],
                    )?;
                }
                item.state = "cancelled".into();
                store(tx, &item, true)?;
            }
        }
        if let Some((account, _)) = survivor.split_once(':') {
            let logical = ensure_alias(tx, account, survivor)?;
            reconcile_group(tx, account, &logical, true)?;
        }
        Ok(())
    }

    pub fn list_snooze_records(&self, account: Option<&str>) -> DbResult<Vec<ConversationSnooze>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare("SELECT record_json FROM conversation_snoozes WHERE local_alias=0 AND (?1 IS NULL OR account_id=?1) ORDER BY id")?;
            let rows = statement.query_map([account], |row| row.get::<_, String>(0))?;
            rows.map(|row| serde_json::from_str(&row?).map_err(serialization_error)).collect()
        })
    }

    /// Replicated snooze records plus derived device-local alias mirrors, for
    /// providers that look up schedules by the local provider thread ID.
    pub fn list_all_snooze_records(
        &self,
        account: Option<&str>,
    ) -> DbResult<Vec<ConversationSnooze>> {
        self.with_connection(|connection| {
            Ok(all_records(connection, account)?
                .into_iter()
                .map(|stored| stored.item)
                .collect())
        })
    }

    pub fn list_snoozed_page(
        &self,
        account: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_snoozed_page_filtered(account, offset, limit, &[])
    }

    /// The snoozed page narrowed by thread-level mail filters, applied
    /// before paging.
    pub fn list_snoozed_page_filtered(
        &self,
        account: Option<&str>,
        offset: usize,
        limit: usize,
        filters: &[MailMessageFilter],
    ) -> DbResult<ThreadPage> {
        let filter = with_mail_filters("trashed=0 AND NOT EXISTS(SELECT 1 FROM json_each(t.labels_json) WHERE value='SPAM') AND EXISTS(SELECT 1 FROM conversation_snoozes s WHERE s.id=t.id AND json_extract(s.record_json,'$.state')='active')", filters);
        self.list_threads_page_ordered(account, &filter,
            "(SELECT json_extract(s.record_json,'$.until') FROM conversation_snoozes s WHERE s.id=t.id) ASC, t.id ASC", offset, limit)
    }

    pub(super) fn cancel_snooze_for_mutation(
        tx: &Transaction<'_>,
        mutation: &ThreadMutation,
    ) -> DbResult<bool> {
        let cancels = matches!(
            mutation,
            ThreadMutation::Archive { .. }
                | ThreadMutation::Trash { value: true, .. }
                | ThreadMutation::Spam { value: true, .. }
        ) || matches!(mutation, ThreadMutation::Label { label_id, .. } if ["INBOX", "TRASH", "SPAM"].contains(&label_id.as_str()));
        if !cancels {
            return Ok(false);
        }
        let Some((account, _)) = mutation.thread_id().split_once(':') else {
            return Ok(false);
        };
        let logical = ensure_alias(tx, account, mutation.thread_id())?;
        let aliases = alias_ids_for(tx, account, &logical)?;
        let now = Utc::now().to_rfc3339();
        let mut transitioned = false;
        for alias in &aliases {
            let until = match get(tx, alias)? {
                Some(stored) if stored.item.state != "cancelled" && !stored.local_alias => {
                    let mut item = stored.item;
                    item.state = "cancelled".into();
                    store(tx, &item, true)?;
                    transitioned = true;
                    item.until
                }
                Some(stored) => {
                    tx.execute(
                        "UPDATE conversation_snoozes SET pending_apply=0 WHERE id=?1",
                        [alias],
                    )?;
                    stored.item.until
                }
                None => now.clone(),
            };
            publish_alias_schedule(tx, alias, "cancelled", &until)?;
        }
        let is_unarchive = matches!(mutation, ThreadMutation::Archive { value: false, .. })
            || matches!(mutation, ThreadMutation::Label { label_id, value: true, .. } if label_id == "INBOX");
        if !is_unarchive {
            let local_thread = local_thread_for(tx, account, &logical)?;
            cancel_pending_unarchive_for_group(tx, account, &logical, &local_thread)?;
        }
        reconcile_group(tx, account, &logical, false)?;
        if transitioned {
            log::info!(
                target: crate::imap_diagnostics::LOG_TARGET,
                "snooze_cancelled account={account} thread_id={} logical_id={logical}",
                mutation.thread_id()
            );
        }
        Ok(transitioned)
    }

    /// Called on provider evidence, before replaying local optimistic changes.
    pub(super) fn reconcile_ingested_snooze(
        tx: &Transaction<'_>,
        account: &str,
        id: &str,
        messages: &[NormalizedMessage],
    ) -> DbResult<()> {
        let logical = ensure_alias(tx, account, id)?;
        let Some(effective) = effective_record(tx, account, &logical)? else {
            return Ok(());
        };
        let pending = pending_apply_for(tx, &effective.id) != 0 || pending_apply_for(tx, id) != 0;
        let ids = alias_ids_for(tx, account, &logical)?;
        for alias in &ids {
            tx.execute(
                "UPDATE conversation_snoozes SET pending_apply=0 WHERE id=?1",
                [alias],
            )?;
        }
        if effective.state != "active" {
            reconcile_group(tx, account, &logical, false)?;
            return Ok(());
        }
        if messages.iter().any(|message| {
            message
                .labels
                .iter()
                .any(|label| label == "TRASH" || label == "SPAM")
        }) {
            set_group_state(tx, account, &logical, "cancelled", true)?;
            return Ok(());
        }
        // When the schedule arrived under an alias ID, its `messageIds` come
        // from the originating device and cannot be compared with this device's
        // message IDs. The local mirror keeps the IDs previously seen here.
        let known_ids = get(tx, id)?
            .filter(|stored| stored.local_alias)
            .map(|stored| stored.item.message_ids)
            .unwrap_or_else(|| {
                if effective.id == id {
                    effective.message_ids.clone()
                } else {
                    Vec::new()
                }
            });
        let mine = super::sending_addresses_for_account(tx, account);
        let new_reply = messages.iter().any(|message| {
            !known_ids.contains(&message.id)
                && !message.labels.iter().any(|label| label == "SENT")
                && !mine.contains(&super::normalize_sender(&message.from).0)
        });
        if new_reply {
            set_group_state(tx, account, &logical, "returned", true)?;
            return_to_inbox(tx, id, "new_reply")?;
            return Ok(());
        }
        if pending
            && DateTime::parse_from_rfc3339(&effective.until).is_ok_and(|until| until > Utc::now())
        {
            Self::apply_mutation(
                tx,
                &ThreadMutation::Archive {
                    thread_id: id.to_string(),
                    value: true,
                },
            )?;
        }
        reconcile_group(tx, account, &logical, false)?;
        Ok(())
    }

    /// Due returns are run only after current provider evidence was fetched.
    #[cfg(test)]
    fn wake_due_snoozes(&self, account: &str, at: DateTime<Utc>) -> DbResult<bool> {
        let ids = self
            .list_snooze_records(Some(account))?
            .into_iter()
            .map(|record| record.provider_thread_id)
            .collect::<Vec<_>>();
        self.wake_verified_snoozes(account, at, &ids)
    }

    pub fn wake_verified_snoozes(
        &self,
        account: &str,
        at: DateTime<Utc>,
        verified: &[String],
    ) -> DbResult<bool> {
        self.with_transaction(|tx| {
            let mut changed = false;
            let mut logicals = BTreeSet::new();
            for stored in all_records(tx, Some(account))? {
                if stored.item.account_id == account
                    && stored.item.state == "active"
                    && !stored.local_alias
                {
                    logicals.insert(ensure_alias(tx, account, &stored.item.id)?);
                }
            }
            for logical in logicals {
                let Some(effective) = effective_record(tx, account, &logical)? else {
                    continue;
                };
                if effective.state != "active" {
                    continue;
                }
                let local_thread = local_thread_for(tx, account, &logical)?;
                let aliases = alias_ids_for(tx, account, &logical)?;
                let is_verified = verified
                    .iter()
                    .any(|id| id == provider_part(&local_thread, account))
                    || aliases.iter().any(|alias| {
                        verified
                            .iter()
                            .any(|id| id == provider_part(alias, account))
                    });
                if !is_verified {
                    continue;
                }
                let due = DateTime::parse_from_rfc3339(&effective.until)
                    .map_err(|_| DatabaseError::invalid("Invalid snooze time"))?;
                if due > at {
                    continue;
                }
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1)",
                    [&local_thread],
                    |row| row.get(0),
                )?;
                let state = if exists { "returned" } else { "cancelled" };
                set_group_state(tx, account, &logical, state, true)?;
                if exists {
                    return_to_inbox(tx, &local_thread, "wake_due")?;
                }
                changed = true;
            }
            Ok(changed)
        })
    }

    pub fn snooze_refresh_ids(&self, account: &str, at: DateTime<Utc>) -> DbResult<Vec<String>> {
        self.with_transaction(|tx| {
            let context = SnoozeAccountContext::load(tx, account)?;
            let mut logicals = BTreeSet::new();
            for stored in all_records(tx, Some(account))? {
                if stored.item.account_id == account
                    && stored.item.state == "active"
                    && !stored.local_alias
                {
                    logicals.insert(ensure_alias(tx, account, &stored.item.id)?);
                }
            }
            let mut ids = Vec::new();
            for logical in logicals {
                let Some(item) = effective_record(tx, account, &logical)? else {
                    continue;
                };
                if item.state != "active" {
                    continue;
                }
                let local_thread = local_thread_for(tx, account, &logical)?;
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1)",
                    [&local_thread],
                    |row| row.get(0),
                )?;
                if !context.tracks_snooze(&item, exists, logical != item.id) {
                    continue;
                }
                let pending = pending_apply_for(tx, &local_thread) != 0
                    || pending_apply_for(tx, &item.id) != 0;
                if pending
                    || !exists
                    || DateTime::parse_from_rfc3339(&item.until).is_ok_and(|due| due <= at)
                {
                    ids.push(provider_part(&local_thread, account).to_string());
                }
            }
            Ok(ids)
        })
    }

    pub fn has_due_snoozes(&self, account: &str, at: DateTime<Utc>) -> DbResult<bool> {
        self.with_transaction(|tx| {
            let context = SnoozeAccountContext::load(tx, account)?;
            let mut logicals = BTreeSet::new();
            for stored in all_records(tx, Some(account))? {
                if stored.item.account_id == account
                    && stored.item.state == "active"
                    && !stored.local_alias
                {
                    logicals.insert(ensure_alias(tx, account, &stored.item.id)?);
                }
            }
            for logical in logicals {
                let Some(item) = effective_record(tx, account, &logical)? else {
                    continue;
                };
                if item.state != "active" {
                    continue;
                }
                let local_thread = local_thread_for(tx, account, &logical)?;
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1)",
                    [&local_thread],
                    |row| row.get(0),
                )?;
                if !context.tracks_snooze(&item, exists, logical != item.id) {
                    continue;
                }
                if DateTime::parse_from_rfc3339(&item.until).is_ok_and(|due| due <= at) {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn upsert_synced_snooze(&self, item: &ConversationSnooze) -> DbResult<()> {
        item.validate()?;
        self.with_transaction(|tx| {
            let unchanged = get(tx, &item.id)?
                .is_some_and(|stored| !stored.local_alias && &stored.item == item);
            let logical_before = ensure_alias(tx, &item.account_id, &item.id)?;
            let ids_before = alias_ids_for(tx, &item.account_id, &logical_before)?;
            let prior_local_non_cancelled = all_records(tx, Some(&item.account_id))?
                .into_iter()
                .any(|stored| {
                    stored.item.account_id == item.account_id
                        && ids_before.contains(&stored.item.id)
                        && stored.item.state != "cancelled"
                });
            let prior_effective_cancelled = effective_record(tx, &item.account_id, &logical_before)?
                .is_some_and(|record| record.state == "cancelled");
            let transitioning_to_cancelled = item.state == "cancelled"
                && (prior_local_non_cancelled || !prior_effective_cancelled);
            if !unchanged {
                log::info!(
                    target: crate::imap_diagnostics::LOG_TARGET,
                    "snooze_synced_upsert account={} id={} logical_id={logical_before} state={} transitioning_to_cancelled={transitioning_to_cancelled}",
                    item.account_id,
                    item.id,
                    item.state
                );
                store(tx, item, false)?;
            }
            let logical = ensure_alias(tx, &item.account_id, &item.id)?;
            if !unchanged {
                tx.execute(
                    "UPDATE conversation_snoozes SET pending_apply=?2 WHERE id=?1",
                    params![item.id, i64::from(item.state == "active")],
                )?;
            }
            reconcile_group(tx, &item.account_id, &logical, true)?;
            if transitioning_to_cancelled {
                let local_thread = local_thread_for(tx, &item.account_id, &logical)?;
                cancel_pending_unarchive_for_group(tx, &item.account_id, &logical, &local_thread)?;
            }
            Ok(())
        })
    }

    pub(super) fn cancel_deleted_snooze(tx: &Transaction<'_>, id: &str) -> DbResult<()> {
        let Some(stored) = get(tx, id)? else {
            return Ok(());
        };
        let logical = ensure_alias(tx, &stored.item.account_id, id)?;
        set_group_state(tx, &stored.item.account_id, &logical, "cancelled", true)
    }

    pub fn delete_synced_snooze(&self, id: &str) -> DbResult<()> {
        self.with_transaction(|tx| {
            let logical = match get(tx, id)? {
                Some(stored) => ensure_alias(tx, &stored.item.account_id, id)?,
                None => return Ok(()),
            };
            tx.execute("DELETE FROM conversation_snoozes WHERE id=?1", [id])?;
            reconcile_group(
                tx,
                logical
                    .split_once(':')
                    .map(|(account, _)| account)
                    .unwrap_or(""),
                &logical,
                false,
            )
        })
    }
}

struct SnoozeAccountContext {
    provider: Option<String>,
    converted: bool,
}

impl SnoozeAccountContext {
    fn load(connection: &rusqlite::Connection, account: &str) -> DbResult<Self> {
        let provider = connection
            .query_row(
                "SELECT provider FROM accounts WHERE email=?1",
                [account],
                |row| row.get(0),
            )
            .optional()?;
        let converted = super::accounts::gmail_imap_converted_on(connection, account)?;
        Ok(Self {
            provider,
            converted,
        })
    }

    fn tracks_snooze(&self, item: &ConversationSnooze, exists: bool, mapped_alias: bool) -> bool {
        // An older provider-local reference can still be acted on where it was
        // created. Leave it alone on a different connection so it cannot block
        // that device's mail sync.
        if self.provider.as_deref() == Some("gmail")
            && item.provider_thread_id.starts_with("imap:")
            && !mapped_alias
        {
            return false;
        }
        if self.converted
            && !exists
            && super::accounts::canonical_gmail_id(&item.provider_thread_id).is_none()
            && !mapped_alias
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
#[path = "tests/snoozes.rs"]
mod tests;
