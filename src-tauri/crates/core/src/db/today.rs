//! Unread mail for the Today view, with the signals its grouping reads, and
//! the promises in the user's sent mail still waiting on them.

use super::messages::resolve_body;
use super::threads::{thread_from_row, STARRED_FILTER, THREAD_COLUMNS};
use super::{normalize_sender, sending_addresses_for_account, Database, DbResult};
use crate::mime::readable_body_text;
use crate::models::{
    ActionAnalysis, ActionProposal, CommitmentReply, MessageAttachment, OpenPromise, SentInRange,
    TodayMail, TodayMailPage,
};
use crate::quoted_history::ThreadHistory;
use rusqlite::{params, OptionalExtension};
use std::collections::{BTreeSet, HashMap, HashSet};
use threestrands_mail_text::promise_text::promise_sentence_with_mode;

/// Most unread conversations the Today view lists; the rest are only counted.
pub const MAX_TODAY_MAIL: usize = 200;

/// How far back Today looks for promises in the user's sent mail.
pub const PROMISE_LOOKBACK_DAYS: i64 = 14;

/// Most open promises Today lists, newest first.
pub const MAX_OPEN_PROMISES: usize = 20;
/// The most recently active starred conversations inspected for reply suggestions.
const COMMITMENT_STARRED_LIMIT: i64 = 32;
const COMMITMENT_EXCERPT_LIMIT: usize = 160;

const UNREAD_FILTER: &str = "archived = 0 AND trashed = 0 AND unread = 1 AND NOT EXISTS(SELECT 1 FROM conversation_snoozes s WHERE s.id=t.id AND json_extract(s.record_json, '$.state')='active')";

/// A widened Stage 1 sent-mail promise candidate waiting for Stage 2 AI verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnverifiedPromiseCandidate {
    pub message_id: String,
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub candidate_sentence: String,
    pub context: String,
}

impl Database {
    /// Conversations the user sent mail in between `start` (inclusive) and
    /// `end` (exclusive), newest own message first. A message is the user's
    /// when its From is one of the account's sending identities, the same
    /// test `list_open_promises` uses. Times compare as instants, so bounds
    /// with and without fractional seconds agree.
    pub fn list_sent_between(
        &self,
        account_id: Option<&str>,
        start: &str,
        end: &str,
    ) -> DbResult<Vec<SentInRange>> {
        self.with_connection(|connection| {
            let mut sent = connection.prepare(
                "SELECT m.thread_id, m.sender, m.recipients_json, m.sent_at, t.account_id
                 FROM messages AS m JOIN threads AS t ON t.id = m.thread_id
                 WHERE t.trashed = 0 AND (?3 IS NULL OR t.account_id = ?3)
                   AND julianday(m.sent_at) >= julianday(?1) AND julianday(m.sent_at) < julianday(?2)
                 ORDER BY julianday(m.sent_at) DESC",
            )?;
            let mut thread = connection.prepare(&format!("SELECT {THREAD_COLUMNS} FROM threads AS t WHERE t.id = ?1"))?;
            let mut identity_sets: HashMap<String, BTreeSet<String>> = HashMap::new();
            let mut found: Vec<SentInRange> = Vec::new();
            let mut index: HashMap<String, usize> = HashMap::new();
            let mut rows = sent.query(params![start, end, account_id])?;
            while let Some(row) = rows.next()? {
                let (thread_id, sender, recipients_json, sent_at, owner): (String, String, String, String, String) =
                    (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?);
                let mine = identity_sets
                    .entry(owner.clone())
                    .or_insert_with(|| sending_addresses_for_account(connection, &owner));
                if !mine.contains(&normalize_sender(&sender).0) {
                    continue;
                }
                // Rows run newest first, so a conversation's first row is its newest.
                if let Some(&at) = index.get(&thread_id) {
                    found[at].sent_count += 1;
                    continue;
                }
                let Some(row_thread) = thread.query_row([&thread_id], thread_from_row).optional()? else {
                    continue;
                };
                let recipients = serde_json::from_str::<Vec<String>>(&recipients_json)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|recipient| {
                        let address = normalize_sender(recipient).0;
                        !address.is_empty() && !mine.contains(&address)
                    })
                    .collect();
                index.insert(thread_id, found.len());
                found.push(SentInRange { thread: row_thread, last_sent_at: sent_at, sent_count: 1, recipients });
            }
            Ok(found)
        })
    }

    /// Every unread conversation not archived or trashed, newest arrival
    /// first, split inbox matches included. `account_id` scopes to one
    /// account, or merges every account when absent.
    pub fn list_today_mail(&self, account_id: Option<&str>) -> DbResult<TodayMailPage> {
        self.with_read_snapshot(|connection| {
            let scope = if account_id.is_some() { "AND account_id = ?1" } else { "" };
            let total: i64 = match account_id {
                Some(id) => connection.query_row(&format!("SELECT COUNT(*) FROM threads AS t WHERE {UNREAD_FILTER} {scope}"), [id], |row| row.get(0))?,
                None => connection.query_row(&format!("SELECT COUNT(*) FROM threads AS t WHERE {UNREAD_FILTER}"), [], |row| row.get(0))?,
            };
            let sql = format!(
                "SELECT {THREAD_COLUMNS} FROM threads AS t WHERE {UNREAD_FILTER} {scope}
                 ORDER BY last_received_at DESC LIMIT ?{}",
                if account_id.is_some() { 2 } else { 1 },
            );
            let mut statement = connection.prepare(&sql)?;
            let threads = match account_id {
                Some(id) => statement.query_map(params![id, MAX_TODAY_MAIL as i64], thread_from_row)?.collect::<Result<Vec<_>, _>>()?,
                None => statement.query_map([MAX_TODAY_MAIL as i64], thread_from_row)?.collect::<Result<Vec<_>, _>>()?,
            };
            if threads.is_empty() {
                return Ok(TodayMailPage { threads: Vec::new(), total });
            }

            // Each account's addresses are read once, not once per conversation.
            let mut identity_sets: HashMap<String, BTreeSet<String>> = HashMap::new();
            let mut thread_account: HashMap<&str, &str> = HashMap::with_capacity(threads.len());
            let mut thread_ids: Vec<&str> = Vec::with_capacity(threads.len());
            for thread in &threads {
                identity_sets
                    .entry(thread.account_id.clone())
                    .or_insert_with(|| sending_addresses_for_account(connection, &thread.account_id));
                thread_account.insert(thread.id.as_str(), thread.account_id.as_str());
                thread_ids.push(thread.id.as_str());
            }

            // Fetch messages for the page in one query, scanning messages_by_thread
            // backwards so each thread's newest non-self message is picked first.
            let thread_ids_json = serde_json::to_string(&thread_ids).map_err(super::serialization_error)?;
            let mut inbound_by_thread: HashMap<String, (String, String, bool, String)> =
                HashMap::with_capacity(threads.len());
            {
                let mut messages_stmt = connection.prepare(
                    "SELECT m.thread_id, m.sender, m.recipients_json, m.unsubscribe_json IS NOT NULL, m.attachments_json
                     FROM messages m
                     WHERE m.thread_id IN (SELECT value FROM json_each(?1))
                     ORDER BY m.thread_id DESC, m.sent_at DESC",
                )?;
                let mut rows = messages_stmt.query([&thread_ids_json])?;
                while let Some(row) = rows.next()? {
                    let thread_id = row.get_ref(0)?.as_str().map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?;
                    if inbound_by_thread.contains_key(thread_id) {
                        continue;
                    }
                    let Some(owner) = thread_account.get(thread_id) else {
                        continue;
                    };
                    let mine = &identity_sets[*owner];
                    let sender: String = row.get(1)?;
                    if !mine.contains(&normalize_sender(&sender).0) {
                        inbound_by_thread.insert(
                            thread_id.to_owned(),
                            (sender, row.get(2)?, row.get(3)?, row.get(4)?),
                        );
                    }
                }
            }

            // Check correspondence history in at most one query across unique senders.
            let mut senders_to_check: BTreeSet<String> = BTreeSet::new();
            for thread in &threads {
                if thread.labels.iter().any(|label| label == "SENT") {
                    continue;
                }
                if let Some((sender, _, _, _)) = inbound_by_thread.get(&thread.id) {
                    senders_to_check.insert(normalize_sender(sender).0);
                }
            }
            let corresponded_senders: HashSet<String> = if senders_to_check.is_empty() {
                HashSet::new()
            } else {
                let senders_json =
                    serde_json::to_string(&senders_to_check).map_err(super::serialization_error)?;
                let mut wrote_to_stmt = connection.prepare(
                    "SELECT ids.value
                     FROM json_each(?1) ids
                     WHERE EXISTS (
                         SELECT 1 FROM contact_interactions ci
                         WHERE ci.direction = 'sent' AND ci.email = ids.value
                     )",
                )?;
                let found = wrote_to_stmt
                    .query_map([&senders_json], |row| row.get::<_, String>(0))?
                    .collect::<Result<HashSet<_>, _>>()?;
                found
            };

            let mut listed = Vec::with_capacity(threads.len());
            for thread in threads {
                let mine = &identity_sets[&thread.account_id];
                let replied_here = thread.labels.iter().any(|label| label == "SENT");
                let inbound = inbound_by_thread.remove(&thread.id);
                let item = match inbound {
                    Some((sender, recipients_json, list_unsubscribe, attachments_json)) => {
                        let recipients: Vec<String> = serde_json::from_str(&recipients_json).unwrap_or_default();
                        let attachments: Vec<MessageAttachment> = serde_json::from_str(&attachments_json).unwrap_or_default();
                        let has_invitation = attachments.iter().any(is_calendar_attachment);
                        let addressed_to_me = recipients.iter().any(|recipient| mine.contains(&normalize_sender(recipient).0));
                        let corresponded = replied_here || corresponded_senders.contains(&normalize_sender(&sender).0);
                        TodayMail { thread, sender: Some(sender), list_unsubscribe, addressed_to_me, to_count: recipients.len(), has_invitation, corresponded }
                    }
                    None => TodayMail { thread, sender: None, list_unsubscribe: false, addressed_to_me: false, to_count: 0, has_invitation: false, corresponded: replied_here },
                };
                listed.push(item);
            }
            Ok(TodayMailPage { threads: listed, total })
        })
    }
}

impl Database {
    pub fn list_commitment_replies(
        &self,
        account_id: Option<&str>,
        cached_ai: bool,
    ) -> DbResult<Vec<CommitmentReply>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT t.id, t.account_id, t.subject, m.id, m.sender, m.sent_at, m.recipients_json,
                        m.body_text, m.body_text_z, m.attachments_json, a.analysis_json
                 FROM (SELECT t.* FROM threads t
                       WHERE {STARRED_FILTER} AND (?1 IS NULL OR t.account_id = ?1)
                         AND NOT EXISTS(SELECT 1 FROM conversation_snoozes s WHERE s.id=t.id AND json_extract(s.record_json, '$.state')='active')
                       ORDER BY last_message_at DESC, id LIMIT ?3) t
                 JOIN messages m ON m.id = (SELECT id FROM messages WHERE thread_id = t.id ORDER BY sent_at DESC, rowid DESC LIMIT 1)
                 LEFT JOIN ai_thread_analyses a ON ?2 AND a.thread_id = t.id AND a.last_message_at = t.last_message_at
                 WHERE m.unsubscribe_json IS NULL
                   AND NOT EXISTS(SELECT 1 FROM tasks k WHERE k.thread_id=t.id AND
                       (k.status IN ('open', 'in_progress') OR k.source_message_id=m.id))
                 ORDER BY t.last_message_at DESC, t.id"
            ))?;
            let mut rows = statement.query(params![account_id, cached_ai, COMMITMENT_STARRED_LIMIT])?;
            let mut identities = HashMap::new();
            let mut replies = Vec::new();
            while let Some(row) = rows.next()? {
                let owner: String = row.get(1)?;
                let mine = identities.entry(owner.clone()).or_insert_with(|| sending_addresses_for_account(connection, &owner));
                let sender: String = row.get(4)?;
                let sender_address = normalize_sender(&sender).0;
                let recipients: Vec<String> = super::decode_json(row.get::<_, String>(6)?)?;
                if !sender_address.contains('@') || mine.contains(&sender_address)
                    || recipients.len() != 1 || !mine.contains(&normalize_sender(&recipients[0]).0) {
                    continue;
                }
                let attachments: Vec<MessageAttachment> = serde_json::from_str(&row.get::<_, String>(9)?).map_err(super::serialization_error)?;
                if attachments.iter().any(is_calendar_attachment) {
                    continue;
                }
                let message_id: String = row.get(3)?;
                let text = readable_body_text(resolve_body(8, row.get(7)?, row.get(8)?)?);
                let authored = &text[..ThreadHistory::default().preview_text_len(&text)];
                let analysis = row.get::<_, Option<String>>(10)?.and_then(|json| serde_json::from_str::<ActionAnalysis>(&json).ok());
                let saved = analysis.as_ref().and_then(|analysis| analysis.proposals.iter().find_map(|proposal| {
                    let ActionProposal::Task(task) = proposal else { return None };
                    let excerpt = task.evidence.excerpt.trim();
                    let verb = task.title.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
                    (matches!(task.kind.as_str(), "action" | "follow_up") && task.confidence >= 0.75
                        && matches!(verb.as_str(), "reply" | "respond" | "answer")
                        && task.evidence.source_message_id == message_id && !excerpt.is_empty() && authored.contains(excerpt))
                        .then_some((excerpt, task.title.as_str()))
                }));
                let (excerpt, suggested_title) = match saved {
                    Some((excerpt, title)) => (excerpt, Some(title.to_owned())),
                    None => match explicit_reply_request(authored) { Some(excerpt) => (excerpt, None), None => continue },
                };
                replies.push(CommitmentReply {
                    thread_id: row.get(0)?, account_id: owner, message_id, sender, sent_at: row.get(5)?,
                    subject: row.get(2)?, excerpt: excerpt.chars().take(COMMITMENT_EXCERPT_LIMIT).collect(), suggested_title,
                });
            }
            Ok(replies)
        })
    }

    /// Promises the user made in mail they sent since `since` (RFC 3339) that
    /// still look open, newest first. Only each conversation's newest sent
    /// message is read, and only its own text, never the quoted history under
    /// it. A promise counts as kept, and is left out, once the user has sent
    /// anything later to someone on its To line, in any conversation. Trashed
    /// conversations and ones with an open task are left out too: the task
    /// already tracks it. A task linked to the exact sent message also leaves
    /// that promise out after completion or cancellation. `account_id` scopes
    /// to one account.
    pub fn list_open_promises(
        &self,
        account_id: Option<&str>,
        since: &str,
    ) -> DbResult<Vec<OpenPromise>> {
        self.with_connection(|connection| list_open_promises_on(connection, account_id, since))
    }

    /// Widened Stage 1 promise candidates in recent sent mail that have not yet
    /// been classified under `prompt_version`, newest first, up to `limit`.
    pub fn list_unverified_promise_candidates(
        &self,
        account_id: Option<&str>,
        since: &str,
        prompt_version: u32,
        limit: usize,
    ) -> DbResult<Vec<UnverifiedPromiseCandidate>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.with_connection(|connection| {
            let mut already_verified = connection.prepare(
                "SELECT EXISTS(SELECT 1 FROM promise_verifications WHERE message_id = ?1 AND prompt_version = ?2)",
            )?;
            let mut subject_query =
                connection.prepare("SELECT subject FROM threads WHERE id = ?1")?;
            let mut candidates = Vec::new();
            scan_open_promise_candidates(connection, account_id, since, true, limit, |candidate| {
                let verified: bool = already_verified
                    .query_row(params![candidate.message_id, prompt_version], |row| {
                        row.get(0)
                    })?;
                if verified {
                    return Ok(false);
                }
                let Some(subject) = subject_query
                    .query_row([&candidate.thread_id], |row| row.get::<_, String>(0))
                    .optional()?
                else {
                    return Ok(false);
                };
                let context = candidate.own_text.trim().to_string();
                candidates.push(UnverifiedPromiseCandidate {
                    message_id: candidate.message_id,
                    thread_id: candidate.thread_id,
                    account_id: candidate.owner,
                    subject,
                    candidate_sentence: candidate.excerpt,
                    context,
                });
                Ok(true)
            })?;
            Ok(candidates)
        })
    }

    /// Stores Stage 2 AI commitment-verification verdicts for candidate messages.
    pub fn save_promise_verifications(
        &self,
        verdicts: &[(String, bool)],
        prompt_version: u32,
        model: &str,
        verified_at: &str,
    ) -> DbResult<()> {
        if verdicts.is_empty() {
            return Ok(());
        }
        self.with_transaction(|transaction| {
            let mut upsert = transaction.prepare(
                "INSERT OR REPLACE INTO promise_verifications
                 (message_id, is_commitment, prompt_version, model, verified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (message_id, is_commitment) in verdicts {
                upsert.execute(params![
                    message_id,
                    i64::from(*is_commitment),
                    prompt_version,
                    model,
                    verified_at,
                ])?;
            }
            Ok(())
        })
    }

    /// Open promises from widened Stage 1 detection that were confirmed by
    /// Stage 2 AI verification under `prompt_version`.
    pub fn list_verified_open_promises(
        &self,
        account_id: Option<&str>,
        since: &str,
        prompt_version: u32,
    ) -> DbResult<Vec<OpenPromise>> {
        self.with_connection(|connection| {
            let mut verified = connection.prepare(
                "SELECT EXISTS(
                    SELECT 1 FROM promise_verifications
                    WHERE message_id = ?1 AND prompt_version = ?2 AND is_commitment = 1
                )",
            )?;
            let mut thread = connection.prepare(&format!(
                "SELECT {THREAD_COLUMNS} FROM threads AS t WHERE t.id = ?1"
            ))?;
            let mut promises = Vec::new();
            scan_open_promise_candidates(
                connection,
                account_id,
                since,
                true,
                MAX_OPEN_PROMISES,
                |candidate| {
                    let is_commitment: bool = verified
                        .query_row(params![candidate.message_id, prompt_version], |row| {
                            row.get(0)
                        })?;
                    if !is_commitment {
                        return Ok(false);
                    }
                    let Some(thread) = thread
                        .query_row([&candidate.thread_id], thread_from_row)
                        .optional()?
                    else {
                        return Ok(false);
                    };
                    promises.push(OpenPromise {
                        thread,
                        message_id: candidate.message_id,
                        sent_at: candidate.sent_at,
                        recipients: candidate.recipients,
                        excerpt: candidate.excerpt,
                    });
                    Ok(true)
                },
            )?;
            Ok(promises)
        })
    }
}

struct EligiblePromiseCandidate {
    message_id: String,
    thread_id: String,
    owner: String,
    sent_at: String,
    recipients: Vec<String>,
    own_text: String,
    excerpt: String,
}

/// Connection-level open promises query shared by Today and Meeting Preparation.
pub(super) fn list_open_promises_on(
    connection: &rusqlite::Connection,
    account_id: Option<&str>,
    since: &str,
) -> DbResult<Vec<OpenPromise>> {
    let mut thread = connection.prepare(&format!(
        "SELECT {THREAD_COLUMNS} FROM threads AS t WHERE t.id = ?1"
    ))?;
    let mut promises = Vec::new();
    scan_open_promise_candidates(
        connection,
        account_id,
        since,
        false,
        MAX_OPEN_PROMISES,
        |candidate| {
            let Some(thread) = thread
                .query_row([&candidate.thread_id], thread_from_row)
                .optional()?
            else {
                return Ok(false);
            };
            promises.push(OpenPromise {
                thread,
                message_id: candidate.message_id,
                sent_at: candidate.sent_at,
                recipients: candidate.recipients,
                excerpt: candidate.excerpt,
            });
            Ok(true)
        },
    )?;
    Ok(promises)
}

fn scan_open_promise_candidates(
    connection: &rusqlite::Connection,
    account_id: Option<&str>,
    since: &str,
    widened: bool,
    limit: usize,
    mut visit: impl FnMut(EligiblePromiseCandidate) -> DbResult<bool>,
) -> DbResult<()> {
    let mut sent = connection.prepare(
        "SELECT m.id, m.thread_id, m.sender, m.recipients_json, m.sent_at, t.account_id
         FROM messages AS m JOIN threads AS t ON t.id = m.thread_id
         WHERE t.trashed = 0 AND m.sent_at >= ?1 AND (?2 IS NULL OR t.account_id = ?2)
           AND NOT EXISTS (SELECT 1 FROM tasks WHERE tasks.thread_id = t.id AND tasks.status IN ('open', 'in_progress'))
         ORDER BY m.sent_at DESC",
    )?;
    let mut tracked_message = connection.prepare(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE account_id = ?1 AND source_message_id = ?2)",
    )?;
    let mut body =
        connection.prepare("SELECT body_text, body_text_z FROM messages WHERE id = ?1")?;
    let mut sent_later = connection.prepare(
        "SELECT EXISTS(SELECT 1 FROM contact_interactions WHERE direction = 'sent' AND email = ?1 AND sent_at > ?2)",
    )?;

    let mut identity_sets: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut seen_threads: HashSet<String> = HashSet::new();
    let mut accepted = 0usize;
    let mut rows = sent.query(params![since, account_id])?;
    while let Some(row) = rows.next()? {
        if accepted >= limit {
            break;
        }
        let (message_id, thread_id, sender, recipients_json, sent_at, owner): (
            String,
            String,
            String,
            String,
            String,
            String,
        ) = (
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
        );
        let mine = identity_sets
            .entry(owner.clone())
            .or_insert_with(|| sending_addresses_for_account(connection, &owner));
        // Rows run newest first, so the first one the user sent is the
        // conversation's newest sent message; older ones are not read.
        if !mine.contains(&normalize_sender(&sender).0) || !seen_threads.insert(thread_id.clone()) {
            continue;
        }
        // Check after marking the newest sent message seen: skipping it
        // must never resurrect an older promise in this conversation.
        if tracked_message.query_row(params![owner, message_id], |row| row.get::<_, bool>(0))? {
            continue;
        }
        let recipients: Vec<String> = serde_json::from_str::<Vec<String>>(&recipients_json)
            .unwrap_or_default()
            .into_iter()
            .filter(|recipient| {
                let address = normalize_sender(recipient).0;
                !address.is_empty() && !mine.contains(&address)
            })
            .collect();
        if recipients.is_empty() {
            continue;
        }
        let mut kept = false;
        for recipient in &recipients {
            if sent_later.query_row(params![normalize_sender(recipient).0, sent_at], |row| {
                row.get::<_, bool>(0)
            })? {
                kept = true;
                break;
            }
        }
        if kept {
            continue;
        }
        let text = body
            .query_row([&message_id], |row| {
                resolve_body(1, row.get(0)?, row.get(1)?)
            })
            .optional()?
            .map(readable_body_text)
            .unwrap_or_default();
        let own_text = &text[..ThreadHistory::default().preview_text_len(&text)];
        let Some(excerpt) = promise_sentence_with_mode(own_text, widened) else {
            continue;
        };
        if visit(EligiblePromiseCandidate {
            message_id,
            thread_id,
            owner,
            sent_at,
            recipients,
            own_text: own_text.to_string(),
            excerpt,
        })? {
            accepted += 1;
        }
    }
    Ok(())
}

fn explicit_reply_request(text: &str) -> Option<&str> {
    text.split_inclusive(['.', '!', '?', '\n'])
        .map(str::trim)
        .find(|sentence| {
            let lower = sentence.to_ascii_lowercase();
            [
                "please reply",
                "please respond",
                "please confirm",
                "please let me know",
                "can you confirm",
                "could you confirm",
                "would you confirm",
                "can you tell me",
                "could you tell me",
                "would you tell me",
                "can you let me know",
                "could you let me know",
                "would you let me know",
                "can you reply",
                "could you reply",
                "please get back to me",
            ]
            .iter()
            .any(|prefix| {
                lower
                    .strip_prefix(prefix)
                    .is_some_and(|tail| !tail.starts_with(char::is_alphanumeric))
            })
        })
}

/// The same test as Files and the reader's invitation card: a text/calendar part or an .ics file.
fn is_calendar_attachment(attachment: &MessageAttachment) -> bool {
    attachment
        .mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("text/calendar")
        || attachment.filename.to_ascii_lowercase().ends_with(".ics")
}

#[cfg(test)]
#[path = "tests/today.rs"]
mod tests;
