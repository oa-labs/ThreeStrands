//! Thread persistence.

use super::messages::{current_unsubscribe, resolve_body};
use super::search::with_mail_filters;
use super::split_inboxes::{list_local_split_inboxes_on, split_inbox_matches_fields};
use super::DatabaseError;
use super::{decode_json, Database, DbResult};
use crate::mime::{readable_body_text, UnsubscribeMetadata};
use crate::models::{
    BriefEvidence, MailMessageFilter, MailboxUnreadCounts, Message, ReaderMessageBody, SplitInbox,
    Thread, ThreadDetail, ThreadPage, UnsubscribeInfo, UnsubscribeMethod,
};
use chrono::{DateTime, Utc};
use rusqlite::types::ToSql;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::HashMap;

/// Conversations holding a message one of the account's addresses sent.
/// Gmail labels those messages `SENT`, and IMAP gives its Sent-role copies
/// the same label, so one filter covers both providers.
const SENT_FILTER: &str =
    "trashed = 0 AND EXISTS (SELECT 1 FROM json_each(t.labels_json) WHERE value = 'SENT')";
/// Follow-ups remain visible after reading or archiving; Trash and Spam never qualify.
pub(super) const STARRED_FILTER: &str = "t.starred = 1 AND t.trashed = 0 AND NOT EXISTS (SELECT 1 FROM json_each(t.labels_json) WHERE value = 'SPAM')";
pub(super) const INBOX_FILTER: &str = "archived = 0 AND trashed = 0 AND NOT EXISTS(SELECT 1 FROM conversation_snoozes s WHERE s.id=t.id AND json_extract(s.record_json, '$.state')='active')";
/// The Inbox orders by what others sent; the other folders by latest activity.
const RECEIVED_ORDER: &str = "last_received_at DESC";
const LATEST_ORDER: &str = "last_message_at DESC";

/// Counts across the account's Inbox, including conversations in split inboxes.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct AccountInboxCount {
    pub total: i64,
    pub unread: i64,
}

/// Which visible mailboxes a set of provider threads currently occupy.
/// A background folder commit uses this so the Inbox list is left alone
/// when the committed threads are not in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MailViewFlags {
    pub inbox: bool,
    pub sent: bool,
    pub trash: bool,
    pub all_mail: bool,
    pub snoozed: bool,
}

impl MailViewFlags {
    pub(crate) fn all() -> Self {
        Self {
            inbox: true,
            sent: true,
            trash: true,
            all_mail: true,
            snoozed: true,
        }
    }

    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            inbox: self.inbox || other.inbox,
            sent: self.sent || other.sent,
            trash: self.trash || other.trash,
            all_mail: self.all_mail || other.all_mail,
            snoozed: self.snoozed || other.snoozed,
        }
    }
}

fn viewed(value: Option<i64>) -> bool {
    value.unwrap_or(0) != 0
}

pub(super) const THREAD_COLUMNS: &str = "t.id, t.provider_thread_id, t.subject, t.snippet,
    t.participants_json, t.last_message_at, t.unread, t.starred, t.archived,
    t.labels_json, t.trashed, t.account_id, t.summary, t.summary_generated_at,
    t.has_attachments, t.last_received_at, t.summary_revision, t.summary_focus_from,
    (SELECT json_extract(s.record_json, '$.until') FROM conversation_snoozes s
     WHERE s.id = t.id AND json_extract(s.record_json, '$.state') = 'active'), t.summary_evidence_json";

/// How far before the recorded send time a message may be dated, for clocks
/// that disagree. Matches `DRAFT_MATCH_CLOCK_SKEW_MS` in `src/queuedReplies.ts`.
const SENT_MATCH_CLOCK_SKEW_MS: i64 = 60_000;
/// How long after the recorded send time a message may be dated and still be
/// taken for it.
const SENT_MATCH_WINDOW_MS: i64 = 10 * 60_000;

/// A subject as a person compares it: without reply or forward prefixes,
/// case, or extra spacing.
fn comparable_subject(value: &str) -> String {
    let mut rest = value.trim();
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(prefix) = ["re:", "fwd:", "fw:"]
            .into_iter()
            .find(|p| lower.starts_with(p))
        else {
            break;
        };
        rest = rest[prefix.len()..].trim_start();
    }
    rest.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Database {
    /// `account_id` merges every account when absent, or scopes to one account.
    pub fn list_starred_page(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_starred_page_filtered(account_id, offset, limit, &[])
    }

    /// The starred page narrowed by thread-level mail filters, applied
    /// before paging.
    pub fn list_starred_page_filtered(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
        filters: &[MailMessageFilter],
    ) -> DbResult<ThreadPage> {
        let filter = with_mail_filters(STARRED_FILTER, filters);
        self.list_threads_page_where(account_id, &filter, offset, limit)
    }

    pub fn list_threads(&self, account_id: Option<&str>) -> DbResult<Vec<Thread>> {
        self.list_threads_where(account_id, INBOX_FILTER)
    }

    pub fn list_all_mail(&self, account_id: Option<&str>) -> DbResult<Vec<Thread>> {
        self.list_threads_where(account_id, "trashed = 0")
    }

    pub fn list_trash(&self, account_id: Option<&str>) -> DbResult<Vec<Thread>> {
        self.list_threads_where(account_id, "trashed = 1")
    }

    pub fn count_unread_inbox(&self) -> DbResult<i64> {
        self.with_read_connection(|connection| {
            Ok(connection.query_row(
                "SELECT COUNT(*) FROM threads WHERE archived = 0 AND trashed = 0 AND unread = 1 AND NOT EXISTS(SELECT 1 FROM conversation_snoozes s WHERE s.id=threads.id AND json_extract(s.record_json, '$.state')='active')",
                [],
                |row| row.get(0),
            )?)
        })
    }

    pub(crate) fn list_account_inbox_counts(&self) -> DbResult<HashMap<String, AccountInboxCount>> {
        self.with_read_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT t.account_id, COUNT(*), COUNT(CASE WHEN t.unread = 1 THEN 1 END)
                 FROM threads t WHERE {INBOX_FILTER} GROUP BY t.account_id"
            ))?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get(0)?,
                    AccountInboxCount {
                        total: row.get(1)?,
                        unread: row.get(2)?,
                    },
                ))
            })?;
            Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
        })
    }

    /// The Inbox is unarchived/untrashed threads *minus* anything claimed by
    /// a split inbox rule — a split inbox is meant to pull its matches out
    /// of the Inbox, not just mirror them into a second view. With rules in
    /// place, rows stream in Inbox order and the scan stops once the page is
    /// full, decoding a row in full only when it lands on the page.
    pub fn list_threads_page(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_threads_page_filtered(account_id, offset, limit, &[])
    }

    /// The Inbox page narrowed by thread-level mail filters, applied before
    /// paging on both the direct and split-rules streaming paths.
    pub fn list_threads_page_filtered(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
        filters: &[MailMessageFilter],
    ) -> DbResult<ThreadPage> {
        let started = std::time::Instant::now();
        let mut split_rules = 0;
        let mut split_excluded = 0;
        let result = self.with_read_snapshot(|connection| {
            let rules = list_local_split_inboxes_on(connection)?;
            if rules.is_empty() {
                let filter = with_mail_filters(INBOX_FILTER, filters);
                return list_threads_page_on(
                    connection,
                    account_id,
                    &filter,
                    RECEIVED_ORDER,
                    offset,
                    limit,
                );
            }
            let rules = rules_by_account(&rules);
            split_rules = match account_id {
                Some(account) => rules.get(account).map_or(0, Vec::len),
                None => rules.values().map(Vec::len).sum(),
            };
            page_inbox_threads_where(connection, account_id, offset, limit, filters, |fields| {
                let Some(rules) = rules.get(fields.account_id()?.as_str()) else {
                    return Ok(true);
                };
                let (participants, labels) = (fields.participants()?, fields.labels()?);
                let claimed = rules
                    .iter()
                    .any(|rule| split_inbox_matches_fields(rule, &participants, &labels));
                split_excluded += usize::from(claimed);
                Ok(!claimed)
            })
        });
        let scope = account_id.unwrap_or("<all accounts>");
        let elapsed_ms = started.elapsed().as_millis();
        match &result {
            Ok(page) if offset == 0 => log::info!(target: crate::imap_diagnostics::LOG_TARGET,
                "page account={scope} rows={} has_more={} split_rules={split_rules} split_excluded_in_scan={split_excluded} elapsed_ms={elapsed_ms}",
                page.threads.len(), page.has_more),
            Err(_) => log::warn!(target: crate::imap_diagnostics::LOG_TARGET,
                "page account={scope} offset={offset} outcome=error elapsed_ms={elapsed_ms}"),
            _ => {}
        }
        result
    }

    /// The cached Inbox before split-inbox rules are applied, for sync logs.
    pub(crate) fn cached_inbox_ids_for_diagnostics(
        &self,
        account_id: &str,
    ) -> DbResult<std::collections::HashSet<String>> {
        self.with_read_connection(|connection| {
            let mut statement = connection.prepare_cached(&format!(
                "SELECT provider_thread_id FROM threads AS t WHERE account_id = ?1 AND {INBOX_FILTER}"
            ))?;
            let ids = statement
                .query_map([account_id], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(ids)
        })
    }

    pub fn list_all_mail_page(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_all_mail_page_filtered(account_id, offset, limit, &[])
    }

    /// The All Mail page narrowed by thread-level mail filters, applied
    /// before paging.
    pub fn list_all_mail_page_filtered(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
        filters: &[MailMessageFilter],
    ) -> DbResult<ThreadPage> {
        let filter = with_mail_filters("trashed = 0", filters);
        self.list_threads_page_where(account_id, &filter, offset, limit)
    }

    pub fn list_trash_page(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_trash_page_filtered(account_id, offset, limit, &[])
    }

    /// The Trash page narrowed by thread-level mail filters, applied before
    /// paging.
    pub fn list_trash_page_filtered(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
        filters: &[MailMessageFilter],
    ) -> DbResult<ThreadPage> {
        let filter = with_mail_filters("trashed = 1", filters);
        self.list_threads_page_where(account_id, &filter, offset, limit)
    }

    /// The Sent folder: conversations you sent in, newest activity first, so
    /// a reply to something you sent brings it back to the top.
    pub fn list_sent_page(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_sent_page_filtered(account_id, offset, limit, &[])
    }

    /// The Sent page narrowed by thread-level mail filters, applied before
    /// paging.
    pub fn list_sent_page_filtered(
        &self,
        account_id: Option<&str>,
        offset: usize,
        limit: usize,
        filters: &[MailMessageFilter],
    ) -> DbResult<ThreadPage> {
        let filter = with_mail_filters(SENT_FILTER, filters);
        self.list_threads_page_ordered(account_id, &filter, LATEST_ORDER, offset, limit)
    }

    /// Mailboxes that currently show any of `provider_thread_ids`.
    /// An empty id list matches nothing. Missing rows contribute no flags,
    /// so a caller that needs "where this thread was before it disappeared"
    /// has to ask before deleting it.
    pub(crate) fn mail_view_flags(
        &self,
        account_id: &str,
        provider_thread_ids: &[String],
    ) -> DbResult<MailViewFlags> {
        if provider_thread_ids.is_empty() {
            return Ok(MailViewFlags::default());
        }
        self.with_read_connection(|connection| {
            let mut flags = MailViewFlags::default();
            for chunk in provider_thread_ids.chunks(400) {
                let placeholders = (0..chunk.len())
                    .map(|index| format!("?{}", index + 2))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "SELECT
                        MAX(CASE WHEN archived = 0 AND trashed = 0 AND NOT EXISTS(
                          SELECT 1 FROM conversation_snoozes s
                          WHERE s.id = t.id AND json_extract(s.record_json, '$.state') = 'active'
                        ) THEN 1 ELSE 0 END),
                        MAX(CASE WHEN trashed = 0 AND EXISTS (
                          SELECT 1 FROM json_each(t.labels_json) WHERE value = 'SENT'
                        ) THEN 1 ELSE 0 END),
                        MAX(CASE WHEN trashed = 1 THEN 1 ELSE 0 END),
                        MAX(CASE WHEN trashed = 0 THEN 1 ELSE 0 END),
                        MAX(CASE WHEN EXISTS (
                          SELECT 1 FROM conversation_snoozes s
                          WHERE s.id = t.id AND json_extract(s.record_json, '$.state') = 'active'
                        ) THEN 1 ELSE 0 END)
                     FROM threads AS t
                     WHERE account_id = ?1 AND provider_thread_id IN ({placeholders})"
                );
                let mut values: Vec<&dyn ToSql> = Vec::with_capacity(chunk.len() + 1);
                values.push(&account_id);
                for id in chunk {
                    values.push(id);
                }
                let row = connection.query_row(&sql, values.as_slice(), |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                })?;
                flags.inbox |= viewed(row.0);
                flags.sent |= viewed(row.1);
                flags.trash |= viewed(row.2);
                flags.all_mail |= viewed(row.3);
                flags.snoozed |= viewed(row.4);
            }
            Ok(flags)
        })
    }

    fn list_threads_where(&self, account_id: Option<&str>, filter: &str) -> DbResult<Vec<Thread>> {
        self.with_read_connection(|connection| list_threads_on(connection, account_id, filter))
    }

    pub(super) fn list_threads_page_where(
        &self,
        account_id: Option<&str>,
        filter: &str,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.list_threads_page_ordered(account_id, filter, RECEIVED_ORDER, offset, limit)
    }

    pub(super) fn list_threads_page_ordered(
        &self,
        account_id: Option<&str>,
        filter: &str,
        order: &str,
        offset: usize,
        limit: usize,
    ) -> DbResult<ThreadPage> {
        self.with_read_connection(|connection| {
            list_threads_page_on(connection, account_id, filter, order, offset, limit)
        })
    }

    pub fn get_thread(&self, id: &str) -> DbResult<ThreadDetail> {
        self.read_thread(id, false)
    }

    pub(crate) fn get_reader_thread(&self, id: &str) -> DbResult<ThreadDetail> {
        self.read_thread(id, true)
    }

    fn read_thread(&self, id: &str, headers_only: bool) -> DbResult<ThreadDetail> {
        self.with_read_snapshot(|connection| {
            let lookup = |id: &str| {
                connection
                    .query_row(
                        &format!("SELECT {THREAD_COLUMNS} FROM threads AS t WHERE t.id = ?1"),
                        [id],
                        thread_from_row,
                    )
                    .optional()
            };
            let thread = match lookup(id)? {
                Some(thread) => thread,
                None => {
                    let Some((account, provider_id)) = id.split_once(':') else {
                        return Err(DatabaseError::NotFound("Thread"));
                    };
                    let target =
                        super::note_entities::conversation_id(connection, account, provider_id)?
                            .filter(|target| target != provider_id)
                            .ok_or(DatabaseError::NotFound("Thread"))?;
                    lookup(&local_thread_id(account, &target))?
                        .ok_or(DatabaseError::NotFound("Thread"))?
                }
            };

            // Keep message headers available without reading the compressed body blobs.
            let body_columns = if headers_only {
                "'', '', NULL, NULL"
            } else {
                "body_html, body_text, body_html_z, body_text_z"
            };
            let mut statement = connection.prepare(&format!(
                "SELECT id, thread_id, sender, recipients_json, sent_at, {body_columns},
                        unsubscribe_json, unread, attachments_json, cc_json, reader_preview
                 FROM messages WHERE thread_id = ?1 ORDER BY sent_at",
            ))?;
            let rows = statement.query_map([&thread.id], |row| {
                let body_html = if headers_only {
                    String::new()
                } else {
                    resolve_body(7, row.get(5)?, row.get(7)?)?
                };
                let body_text = if headers_only {
                    String::new()
                } else {
                    readable_body_text(resolve_body(8, row.get(6)?, row.get(8)?)?)
                };
                let cached = row
                    .get::<_, Option<String>>(9)?
                    .and_then(|value| serde_json::from_str::<UnsubscribeMetadata>(&value).ok());
                let mut unsubscribe =
                    current_unsubscribe(connection, &row.get::<_, String>(0)?, cached)?
                        .map(|value| value.info());
                // A stored verdict with a verified one-click endpoint
                // offers one-click ahead of every header option, even
                // when the cached headers alone gave none.
                let verified_one_click: Option<String> = connection
                    .query_row(
                        "SELECT one_click_url FROM message_verification WHERE message_id = ?1",
                        [&row.get::<_, String>(0)?],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .flatten()
                    .filter(|url| !url.is_empty());
                if verified_one_click.is_some() {
                    match &mut unsubscribe {
                        Some(info) => {
                            info.methods
                                .retain(|method| *method != UnsubscribeMethod::OneClick);
                            info.methods.insert(0, UnsubscribeMethod::OneClick);
                            info.body_link_host = None;
                        }
                        None => {
                            unsubscribe = Some(UnsubscribeInfo {
                                methods: vec![UnsubscribeMethod::OneClick],
                                list_id: None,
                                body_link_host: None,
                            });
                        }
                    }
                }
                // Mail cached before body links were stored has no
                // unsubscribe_json; scan the loaded body at open time
                // without writing the result back.
                if !headers_only
                    && unsubscribe
                        .as_ref()
                        .is_none_or(|info| info.methods.is_empty())
                {
                    if let Some(url) = crate::body_unsubscribe::body_unsubscribe_url(&body_html) {
                        unsubscribe = Some(
                            UnsubscribeMetadata {
                                mailto_url: None,
                                web_url: None,
                                body_url: Some(url),
                                list_id: None,
                            }
                            .info(),
                        );
                    }
                }
                Ok(Message {
                    sent_by_account: None,
                    id: row.get(0)?,
                    thread_id: row.get(1)?,
                    sender: row.get(2)?,
                    recipients: decode_json(row.get::<_, String>(3)?)?,
                    cc: decode_json(row.get::<_, String>(12)?)?,
                    sent_at: row.get(4)?,
                    body_html,
                    body_text,
                    body_pending: headers_only,
                    reader_preview: if headers_only { row.get(13)? } else { None },
                    unsubscribe,
                    unread: row.get::<_, i64>(10)? != 0,
                    attachments: serde_json::from_str(&row.get::<_, String>(11)?).map_err(
                        |error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                11,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        },
                    )?,
                })
            })?;
            let mut messages = rows.collect::<Result<Vec<_>, _>>()?;
            // Cached dates can carry different offsets. Keep the database order
            // for ties and undated messages, and compare valid dates as instants.
            messages
                .sort_by_cached_key(|message| DateTime::parse_from_rfc3339(&message.sent_at).ok());
            let own = super::sending_addresses_for_account(connection, &thread.account_id);
            for message in &mut messages {
                message.sent_by_account = own
                    .contains(&super::normalize_sender(&message.sender).0)
                    .then(|| thread.account_id.clone());
                for attachment in &mut message.attachments {
                    attachment.filename =
                        crate::attachment_security::normalize_filename(&attachment.filename);
                }
            }
            Ok(ThreadDetail { thread, messages })
        })
    }

    pub(crate) fn get_reader_message_body(
        &self,
        thread_id: &str,
        message_id: &str,
    ) -> DbResult<ReaderMessageBody> {
        let (html, text, html_z, text_z) = self.with_read_connection(|connection| {
            connection
                .query_row(
                    "SELECT body_html, body_text, body_html_z, body_text_z
                 FROM messages WHERE thread_id = ?1 AND id = ?2",
                    params![thread_id, message_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?
                .ok_or(DatabaseError::NotFound("Message"))
        })?;
        // Return the connection to the pool before decompressing the body.
        Ok(ReaderMessageBody {
            body_html: resolve_body(2, html, html_z)?,
            body_text: readable_body_text(resolve_body(3, text, text_z)?),
        })
    }

    /// The conversation this device holds `message_id` in for `account_id`, or
    /// `None` when the message hasn't synced here. `message_id` is the key an
    /// outbox row's `provider_id` shares with the synced copy of its message.
    pub fn thread_for_account_message(
        &self,
        account_id: &str,
        message_id: &str,
    ) -> DbResult<Option<String>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT m.thread_id FROM messages m JOIN threads t ON t.id = m.thread_id
                     WHERE m.id = ?1 AND t.account_id = ?2",
                    [message_id, account_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
    }

    /// Finds the message a completed task's record names. A message whose id
    /// is the record's key wins. When the synced copy has another id (a server
    /// that assigns its own), it falls back to the one message in the account
    /// that its own addresses sent with the same subject, to the recorded
    /// recipients, inside the send's time window and, for a reply, its
    /// conversation. None or several candidates is no match.
    pub fn find_completed_message(
        &self,
        record: &crate::models::CompletedByEmail,
    ) -> DbResult<Option<crate::models::MessageLocation>> {
        use crate::models::MessageLocation;
        if let Some(message_id) = record.message_id.as_deref() {
            if let Some(thread_id) =
                self.thread_for_account_message(&record.account_id, message_id)?
            {
                return Ok(Some(MessageLocation {
                    thread_id,
                    message_id: message_id.to_string(),
                }));
            }
        }
        let millis = |value: i64| {
            chrono::DateTime::from_timestamp_millis(value).map(|time| time.to_rfc3339())
        };
        let (Some(from), Some(to)) = (
            millis(record.sent_at.saturating_sub(SENT_MATCH_CLOCK_SKEW_MS)),
            millis(record.sent_at.saturating_add(SENT_MATCH_WINDOW_MS)),
        ) else {
            return Ok(None);
        };
        let subject = comparable_subject(&record.subject);
        self.with_connection(|connection| {
            let mine = super::sending_addresses_for_account(connection, &record.account_id);
            let mut statement = connection.prepare(
                "SELECT m.id, m.thread_id, m.sender, m.recipients_json, t.subject, t.provider_thread_id
                 FROM messages m JOIN threads t ON t.id = m.thread_id
                 WHERE t.account_id = ?1 AND julianday(m.sent_at) BETWEEN julianday(?2) AND julianday(?3)",
            )?;
            let rows = statement.query_map(params![record.account_id, from, to], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })?;
            let mut matches = Vec::new();
            for row in rows {
                let (id, thread_id, sender, recipients_json, thread_subject, provider_thread) = row?;
                let recipients: Vec<String> =
                    serde_json::from_str(&recipients_json).unwrap_or_default();
                let recipients: std::collections::BTreeSet<String> = recipients
                    .iter()
                    .map(|address| super::normalize_sender(address).0)
                    .collect();
                if mine.contains(&super::normalize_sender(&sender).0)
                    && comparable_subject(&thread_subject) == subject
                    && record.thread_id.as_ref().is_none_or(|wanted| *wanted == provider_thread)
                    && record.recipients.iter().all(|address| recipients.contains(address))
                {
                    matches.push(MessageLocation { thread_id, message_id: id });
                }
            }
            Ok(match matches.len() {
                1 => matches.pop(),
                _ => None,
            })
        })
    }

    pub fn get_thread_for_message(&self, message_id: &str) -> DbResult<ThreadDetail> {
        let thread_id = self
            .with_read_connection(|connection| {
                Ok(connection
                    .query_row(
                        "SELECT thread_id FROM messages WHERE id = ?1",
                        [message_id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?)
            })?
            .ok_or(DatabaseError::NotFound("Reply source message"))?;
        self.get_thread(&thread_id)
    }

    /// Saves a summary written from the thread as of `revision` (its
    /// `last_message_at` when the summary request read it). A slower request
    /// for an older revision never replaces one saved for a newer revision.
    /// Returns whether the summary was saved.
    #[cfg(test)]
    pub fn set_thread_summary(
        &self,
        thread_id: &str,
        summary: &str,
        generated_at: &str,
        revision: &str,
        focus_from: Option<&str>,
    ) -> DbResult<bool> {
        self.set_thread_summary_with_provenance(
            thread_id,
            summary,
            generated_at,
            revision,
            focus_from,
            None,
            &[],
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn set_thread_summary_with_provenance(
        &self,
        thread_id: &str,
        summary: &str,
        generated_at: &str,
        revision: &str,
        focus_from: Option<&str>,
        provenance: Option<&crate::ai::requests::RequestRecord>,
        evidence: &[BriefEvidence],
    ) -> DbResult<bool> {
        let evidence_json = (!evidence.is_empty())
            .then(|| serde_json::to_string(evidence))
            .transpose()
            .map_err(super::serialization_error)?;
        let json = provenance
            .map(serde_json::to_string)
            .transpose()
            .map_err(super::serialization_error)?;
        self.with_transaction(|connection| {
            let changed = connection.execute(
                "UPDATE threads SET summary = ?1, summary_generated_at = ?2, summary_revision = ?3,
                    summary_focus_from = ?5, summary_evidence_json = ?6
                 WHERE id = ?4 AND (summary_revision IS NULL OR summary_revision <= ?3)",
                params![summary, generated_at, revision, thread_id, focus_from, evidence_json],
            )? > 0;
            if changed {
                connection.execute("INSERT INTO ai_result_provenance(thread_id,summary_json) VALUES(?1,?2) ON CONFLICT(thread_id) DO UPDATE SET summary_json=excluded.summary_json", rusqlite::params![thread_id, json])?;
            }
            Ok(changed)
        })
    }

    pub fn delete_thread(&self, account_id: &str, provider_thread_id: &str) -> DbResult<()> {
        self.with_transaction(|transaction| {
            let thread_id: Option<String> = transaction
                .query_row(
                    "SELECT id FROM threads WHERE account_id = ?1 AND provider_thread_id = ?2",
                    params![account_id, provider_thread_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(thread_id) = thread_id {
                super::ingestion::delete_thread_search(transaction, &thread_id)?;
                transaction.execute("DELETE FROM threads WHERE id = ?1", [&thread_id])?;
            }
            Self::cancel_deleted_snooze(
                transaction,
                &local_thread_id(account_id, provider_thread_id),
            )?;
            transaction.execute(
                "DELETE FROM quarantined_messages
                     WHERE account_id = ?1 AND provider_thread_id = ?2",
                params![account_id, provider_thread_id],
            )?;
            Ok(())
        })
    }

    /// Deletes threads (and their messages, via `ON DELETE CASCADE`) whose
    /// newest message is older than the configured retention window.
    /// Starred threads are kept unless trashed. Trash follows the same age
    /// limit as other mail. A no-op when retention is unlimited. Returns the
    /// number of threads removed.
    pub fn prune_expired_threads(&self) -> DbResult<usize> {
        let Some(days) = self.retention_days()? else {
            return Ok(0);
        };
        let cutoff = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        self.with_transaction(|transaction| {
            transaction
                .execute(
                    "DELETE FROM thread_search WHERE thread_id IN
                        (SELECT id FROM threads WHERE last_message_at < ?1 AND (starred = 0 OR trashed = 1) AND NOT EXISTS (SELECT 1 FROM conversation_snoozes s WHERE s.id = threads.id AND json_extract(s.record_json, '$.state') = 'active'))",
                    [&cutoff],
                )?;
            let removed = transaction
                .execute(
                    "DELETE FROM threads WHERE last_message_at < ?1 AND (starred = 0 OR trashed = 1) AND NOT EXISTS (SELECT 1 FROM conversation_snoozes s WHERE s.id = threads.id AND json_extract(s.record_json, '$.state') = 'active')",
                    [&cutoff],
                )?;
            Ok(removed)
        })
    }

    /// Unread totals for the Inbox and each split inbox tab, scoped to one
    /// account (or merged across all when `account_id` is `None`). A thread
    /// counts toward the Inbox only when no split inbox rule *belonging to
    /// that thread's own account* claims it, mirroring the exclusion
    /// `list_threads_page` applies — a split inbox never pulls mail out of a
    /// different account's inbox.
    pub fn mailbox_unread_counts(&self, account_id: Option<&str>) -> DbResult<MailboxUnreadCounts> {
        self.with_read_snapshot(|connection| {
            let rules = list_local_split_inboxes_on(connection)?;
            let inbox_scope =
                format!("FROM threads AS t WHERE {INBOX_FILTER} AND (?1 IS NULL OR t.account_id = ?1)");
            let rules = rules_by_account(&rules);
            let mut splits: HashMap<String, i64> = HashMap::new();
            let mut split_totals: HashMap<String, i64> = HashMap::new();
            let (inbox, inbox_total) = if rules.is_empty()
                || account_id.is_some_and(|id| !rules.contains_key(id))
            {
                connection.query_row(
                    &format!("SELECT COUNT(*) FILTER (WHERE t.unread = 1), COUNT(*) {inbox_scope}"),
                    [account_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?
            } else {
                let mut statement = connection.prepare(&format!(
                    "SELECT t.account_id, t.participants_json, t.labels_json, t.unread {inbox_scope}"
                ))?;
                let mut rows = statement.query([account_id])?;
                let mut inbox = 0;
                let mut inbox_total = 0;
                while let Some(row) = rows.next()? {
                    let unread = row.get::<_, bool>(3)?;
                    let fields = ThreadRuleFields::new(row, 0, 1, 2);
                    let mut matched_any = false;
                    if let Some(rules) = rules.get(fields.account_id()?.as_str()) {
                        let (participants, labels) = (fields.participants()?, fields.labels()?);
                        for rule in rules {
                            if split_inbox_matches_fields(rule, &participants, &labels) {
                                *split_totals.entry(rule.id.clone()).or_insert(0) += 1;
                                if unread {
                                    *splits.entry(rule.id.clone()).or_insert(0) += 1;
                                }
                                matched_any = true;
                            }
                        }
                    }
                    if !matched_any {
                        inbox_total += 1;
                        inbox += i64::from(unread);
                    }
                }
                (inbox, inbox_total)
            };
            let starred = connection.query_row(
                &format!("SELECT COUNT(*) FROM threads t WHERE {STARRED_FILTER} AND (?1 IS NULL OR t.account_id = ?1)"),
                [account_id], |row| row.get(0),
            )?;
            Ok(MailboxUnreadCounts {
                inbox,
                splits,
                inbox_total,
                split_totals,
                starred,
            })
        })
    }
}

fn list_threads_on(
    connection: &Connection,
    account_id: Option<&str>,
    filter: &str,
) -> DbResult<Vec<Thread>> {
    let sql = format!(
        "SELECT {THREAD_COLUMNS}
         FROM threads AS t
         WHERE {filter} {}
         ORDER BY last_received_at DESC",
        if account_id.is_some() {
            "AND account_id = ?1"
        } else {
            ""
        }
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = match account_id {
        Some(id) => statement.query_map([id], thread_from_row)?,
        None => statement.query_map([], thread_from_row)?,
    };
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn list_threads_page_on(
    connection: &Connection,
    account_id: Option<&str>,
    filter: &str,
    order: &str,
    offset: usize,
    limit: usize,
) -> DbResult<ThreadPage> {
    let page_limit = limit.min(200);
    let fetch_limit = page_limit.saturating_add(1) as i64;
    let sql = format!(
        "SELECT {THREAD_COLUMNS}
         FROM threads AS t
         WHERE {filter} {}
         ORDER BY {order}
         LIMIT ?{} OFFSET ?{}",
        if account_id.is_some() {
            "AND account_id = ?1"
        } else {
            ""
        },
        if account_id.is_some() { 2 } else { 1 },
        if account_id.is_some() { 3 } else { 2 },
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = match account_id {
        Some(id) => {
            statement.query_map(params![id, fetch_limit, offset as i64], thread_from_row)?
        }
        None => statement.query_map(params![fetch_limit, offset as i64], thread_from_row)?,
    };
    let mut threads = rows.collect::<Result<Vec<_>, _>>()?;
    let has_more = threads.len() > page_limit;
    threads.truncate(page_limit);
    Ok(ThreadPage { threads, has_more })
}

/// Split inbox rules grouped by the account they belong to; a rule never
/// claims another account's mail.
fn rules_by_account(rules: &[SplitInbox]) -> HashMap<&str, Vec<&SplitInbox>> {
    let mut grouped: HashMap<&str, Vec<&SplitInbox>> = HashMap::new();
    for rule in rules {
        grouped
            .entry(rule.account_id.as_str())
            .or_default()
            .push(rule);
    }
    grouped
}

/// The columns of a thread row that split inbox rules read, decoded only
/// when asked for.
pub(super) struct ThreadRuleFields<'row, 'stmt> {
    row: &'row Row<'stmt>,
    account_id: usize,
    participants: usize,
    labels: usize,
}

impl<'row, 'stmt> ThreadRuleFields<'row, 'stmt> {
    fn new(row: &'row Row<'stmt>, account_id: usize, participants: usize, labels: usize) -> Self {
        Self {
            row,
            account_id,
            participants,
            labels,
        }
    }

    pub(super) fn account_id(&self) -> rusqlite::Result<String> {
        self.row.get(self.account_id)
    }

    pub(super) fn participants(&self) -> rusqlite::Result<Vec<String>> {
        decode_json(self.row.get(self.participants)?)
    }

    pub(super) fn labels(&self) -> rusqlite::Result<Vec<String>> {
        decode_json(self.row.get(self.labels)?)
    }
}

/// Pages the Inbox base set narrowed by `filters`, keeping the rows `keep`
/// accepts. Filters ride in the SQL, so they apply before paging; rows still
/// stream in Inbox order, skipped and rejected rows are never decoded into
/// a `Thread`, and the scan stops at the first kept row past the page.
pub(super) fn page_inbox_threads_where(
    connection: &Connection,
    account_id: Option<&str>,
    offset: usize,
    limit: usize,
    filters: &[MailMessageFilter],
    mut keep: impl FnMut(&ThreadRuleFields<'_, '_>) -> rusqlite::Result<bool>,
) -> DbResult<ThreadPage> {
    let page_limit = limit.min(200);
    let filter = with_mail_filters(INBOX_FILTER, filters);
    let mut statement = connection.prepare(&format!(
        "SELECT {THREAD_COLUMNS}
         FROM threads AS t
         WHERE {filter} AND (?1 IS NULL OR t.account_id = ?1)
         ORDER BY {RECEIVED_ORDER}"
    ))?;
    let mut rows = statement.query([account_id])?;
    let mut skipped = 0usize;
    let mut threads = Vec::new();
    while let Some(row) = rows.next()? {
        // Column positions in `THREAD_COLUMNS`.
        if !keep(&ThreadRuleFields::new(row, 11, 4, 9))? {
            continue;
        }
        if skipped < offset {
            skipped += 1;
            continue;
        }
        if threads.len() == page_limit {
            return Ok(ThreadPage {
                threads,
                has_more: true,
            });
        }
        threads.push(thread_from_row(row)?);
    }
    Ok(ThreadPage {
        threads,
        has_more: false,
    })
}

/// `threads.id`, derived from the pair that's actually unique: Gmail thread
/// IDs are unique only within one account, not across two different
/// accounts, so the bare provider ID can't be used as the local primary key
/// once more than one account is connected.
pub(super) fn local_thread_id(account_id: &str, provider_thread_id: &str) -> String {
    format!("{account_id}:{provider_thread_id}")
}

pub(super) fn thread_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
    Ok(Thread {
        id: row.get(0)?,
        provider_thread_id: row.get(1)?,
        subject: row.get(2)?,
        snippet: row.get(3)?,
        participants: decode_json(row.get::<_, String>(4)?)?,
        last_message_at: row.get(5)?,
        unread: row.get(6)?,
        starred: row.get(7)?,
        archived: row.get(8)?,
        labels: decode_json(row.get::<_, String>(9)?)?,
        trashed: row.get(10)?,
        account_id: row.get(11)?,
        summary: row.get(12)?,
        summary_generated_at: row.get(13)?,
        has_attachments: row.get(14)?,
        last_received_at: row.get(15)?,
        summary_revision: row.get(16)?,
        summary_focus_from: row.get(17)?,
        match_snippet: None,
        snoozed_until: row.get(18)?,
        summary_evidence: decode_summary_evidence(row.get(19)?),
    })
}

pub(super) fn decode_summary_evidence(value: Option<String>) -> Vec<BriefEvidence> {
    value
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "tests/threads.rs"]
mod tests;
