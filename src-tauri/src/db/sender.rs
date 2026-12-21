//! A sender's history in one account, and a message's trust signals, for the
//! context panel's Sender and Trust sections.
//!
//! The contact index leaves automated mail out, so a newsletter or
//! notification sender has no contact history. These reads go to the stored
//! messages directly instead.

use super::messages::resolve_body;
use super::{serialization_error, Database, DbResult};
use crate::mime::RawMessage;
use crate::models::{SenderFamiliarity, SenderHistory, SenderThread};
use crate::sender_trust::{message_trust, AuthenticationVerdicts, MessageTrust};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

/// Most conversations a sender history lists.
pub(crate) const MAX_SENDER_THREADS: usize = 50;
/// Arrival times returned for estimating a cadence, newest first.
const MAX_SENDER_ARRIVALS: usize = 24;
/// Other addresses a familiarity read lists under the sender's display name.
const MAX_NAME_MATCHES: usize = 3;
/// Domains the user corresponds with that a familiarity read returns.
pub(crate) const MAX_KNOWN_DOMAINS: usize = 5000;

/// A display name folded for comparison: lowercased, quotes dropped, and
/// whitespace collapsed. Names of one word, or shorter than five characters,
/// fold to None: "Jane" or "Admin" is shared by too many people to suggest
/// impersonation.
fn comparable_name(name: &str) -> Option<String> {
    let folded = name
        .replace(['"', '\''], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (folded.split(' ').count() >= 2 && folded.chars().count() >= 5).then_some(folded)
}

/// One evaluated DKIM signature, as persisted in
/// `message_verification.signatures`. Passes carry their signing details;
/// every other outcome is recorded by name only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredSignature {
    pub outcome: String,
    pub domain: Option<String>,
    pub selector: Option<String>,
    pub algorithm: Option<String>,
    pub key_bits: Option<u32>,
    pub covers_list_unsubscribe: bool,
    pub covers_list_unsubscribe_post: bool,
}

/// The persisted DKIM verdict for one message (`message_verification`).
/// Summary and DMARC spellings are the table's CHECK vocabulary;
/// `signatures` holds [`StoredSignature`] records as JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredVerification {
    pub dkim_summary: String,
    pub dkim_neutral_reason: Option<String>,
    pub dmarc: Option<String>,
    pub from_domain: Option<String>,
    pub signer_domains: Vec<String>,
    pub signatures: String,
    pub one_click_url: Option<String>,
    pub verified_at: String,
}

/// Maps a stored (or freshly computed, not yet stored) verdict onto the
/// Trust section's authentication verdicts. Only ThreeStrands' own
/// verification reaches this mapping; SPF is never checked client-side,
/// and DMARC is `pass` only for an aligned DKIM pass under a published
/// policy — never `fail`, since without SPF a missing aligned pass is
/// not a DMARC failure.
pub(crate) fn authentication_from_stored(
    row: &StoredVerification,
) -> Option<AuthenticationVerdicts> {
    let verdicts = |dkim: &str, dmarc: Option<String>, domains: Vec<String>, aligned: bool| {
        AuthenticationVerdicts {
            spf: None,
            dkim: Some(dkim.to_string()),
            dmarc,
            dkim_domains: domains,
            spf_domains: Vec::new(),
            dkim_aligned: aligned,
        }
    };
    match row.dkim_summary.as_str() {
        "aligned_pass" => Some(verdicts(
            "pass",
            (row.dmarc.as_deref() == Some("pass")).then(|| "pass".to_string()),
            row.signer_domains.clone(),
            true,
        )),
        "unaligned_pass" => Some(verdicts("pass", None, row.signer_domains.clone(), false)),
        "crypto_failure" => Some(verdicts("fail", None, Vec::new(), false)),
        "neutral" => Some(verdicts(
            if row.dkim_neutral_reason.as_deref() == Some("no_signature") {
                "none"
            } else {
                "neutral"
            },
            None,
            Vec::new(),
            false,
        )),
        _ => None,
    }
}

impl Database {
    /// Every stored message from `email` in `account_id`: how many arrived and
    /// how many are read, when the first came, the user's latest message to
    /// the address, the conversations still in the Inbox, and the newest
    /// conversations outside Trash.
    pub fn sender_history(
        &self,
        account_id: &str,
        email: &str,
        limit: usize,
    ) -> DbResult<SenderHistory> {
        let email = email.trim().to_ascii_lowercase();
        let empty = SenderHistory {
            received_count: 0,
            read_count: 0,
            first_at: None,
            last_sent_at: None,
            recent_received_at: Vec::new(),
            inbox_thread_ids: Vec::new(),
            threads: Vec::new(),
        };
        if !email.contains('@') {
            return Ok(empty);
        }
        let limit = limit.clamp(1, MAX_SENDER_THREADS);
        self.with_read_snapshot(|connection| {
            let mut statement = connection.prepare(
                "SELECT m.thread_id, m.sent_at, m.unread, t.subject, t.snippet, t.archived, t.trashed
                 FROM messages m JOIN threads t ON t.id = m.thread_id
                 WHERE t.account_id = ?1 AND m.sender_email = ?2
                 ORDER BY m.sent_at DESC, m.id",
            )?;
            let rows = statement.query_map(params![account_id, email], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, bool>(6)?,
                ))
            })?;
            let mut history = empty;
            for row in rows {
                let (thread_id, sent_at, unread, subject, snippet, archived, trashed) = row?;
                history.received_count += 1;
                if !unread {
                    history.read_count += 1;
                }
                // Rows arrive newest first, so the last one seen is the first.
                history.first_at = Some(sent_at.clone());
                if history.recent_received_at.len() < MAX_SENDER_ARRIVALS {
                    history.recent_received_at.push(sent_at.clone());
                }
                if !archived && !trashed && !history.inbox_thread_ids.contains(&thread_id) {
                    history.inbox_thread_ids.push(thread_id.clone());
                }
                if !trashed && history.threads.len() < limit && !history.threads.iter().any(|item| item.thread_id == thread_id) {
                    history.threads.push(SenderThread { thread_id, subject, snippet, sent_at });
                }
            }
            history.last_sent_at = connection.query_row(
                "SELECT MAX(sent_at) FROM contact_interactions
                 WHERE direction = 'sent' AND email = ?1 AND account_id = lower(trim(?2))",
                params![email, account_id],
                |row| row.get(0),
            )?;
            Ok(history)
        })
    }

    /// How well the user knows `email`, the sender of `message_id`: what they
    /// sent it, whether its mail arrived before this message, its saved
    /// contact, other known addresses that go by `name`, and the domains the
    /// user corresponds with. Every account counts, since a person writes to
    /// one inbox from the same address they write to another.
    pub fn sender_familiarity(
        &self,
        message_id: &str,
        email: &str,
        name: &str,
    ) -> DbResult<SenderFamiliarity> {
        let email = email.trim().to_ascii_lowercase();
        let name = comparable_name(name);
        let delivery_patterns = self.sender_delivery_patterns(message_id)?;
        self.with_read_snapshot(|connection| {
            let mut familiarity = SenderFamiliarity { delivery_patterns, ..SenderFamiliarity::default() };
            if email.contains('@') {
                (familiarity.sent_count, familiarity.first_sent_at) = connection.query_row(
                    "SELECT COUNT(DISTINCT message_id), MIN(sent_at) FROM contact_interactions WHERE direction = 'sent' AND email = ?1",
                    [&email],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                familiarity.contact_name = connection.query_row(
                    "SELECT c.display_name FROM contact_addresses a JOIN contacts c ON c.id = a.contact_id WHERE a.email = ?1",
                    [&email],
                    |row| row.get::<_, Option<String>>(0),
                ).optional()?.flatten();
                // Any stored message counts, automated mail included.
                let sent_at: Option<String> = connection.query_row("SELECT sent_at FROM messages WHERE id = ?1", [message_id], |row| row.get(0)).optional()?;
                if let Some(sent_at) = sent_at {
                    if let Some(first_sent_at) = connection
                        .query_row(
                            "SELECT sent_at FROM messages WHERE sender_email = ?1 AND sent_at < ?2 AND id <> ?3
                             ORDER BY sent_at ASC, id ASC LIMIT 1",
                            params![email, sent_at, message_id],
                            |row| row.get(0),
                        )
                        .optional()?
                    {
                        familiarity.received_before = true;
                        familiarity.first_received_at = Some(first_sent_at);
                    }
                }
            }
            if let Some(name) = name {
                let mut statement = connection.prepare(
                    "SELECT email FROM (
                         SELECT a.email AS email FROM contact_addresses a JOIN contacts c ON c.id = a.contact_id WHERE lower(trim(c.display_name)) = ?1
                         UNION
                         SELECT email FROM contact_interactions WHERE direction = 'sent' AND lower(trim(display_name)) = ?1
                     ) WHERE email <> ?2 ORDER BY email LIMIT ?3",
                )?;
                familiarity.name_matches = statement
                    .query_map(params![name, email, MAX_NAME_MATCHES as i64], |row| row.get(0))?
                    .collect::<Result<_, _>>()?;
            }
            let mut statement = connection.prepare(
                "SELECT DISTINCT lower(substr(email, instr(email, '@') + 1)) AS domain FROM (
                     SELECT email FROM contact_interactions WHERE direction = 'sent'
                     UNION SELECT email FROM contact_addresses
                 ) WHERE instr(email, '@') > 0 ORDER BY domain LIMIT ?1",
            )?;
            familiarity.known_domains = statement
                .query_map([MAX_KNOWN_DOMAINS as i64], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(familiarity)
        })
    }

    /// Trust signals read from the message's stored headers, or None when
    /// its provider payload is not cached (or cannot be read). The
    /// authentication verdicts come from the persisted DKIM verdict when
    /// one exists; raw `Authentication-Results` headers never fill them.
    pub fn message_trust(&self, message_id: &str) -> DbResult<Option<MessageTrust>> {
        self.message_trust_with_verdict(message_id, None)
    }

    /// [`Self::message_trust`] with a freshly computed verdict supplied by
    /// the caller: when `verdict` is present it wins over the stored row
    /// (a transient result ThreeStrands shows once but does not persist);
    /// when it is absent the stored row decides.
    pub fn message_trust_with_verdict(
        &self,
        message_id: &str,
        verdict: Option<&StoredVerification>,
    ) -> DbResult<Option<MessageTrust>> {
        let stored = self.with_read_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT payload, payload_z FROM message_metadata WHERE id = ?1",
                    [message_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<Vec<u8>>>(1)?)),
                )
                .optional()?)
        })?;
        // Decoded after the connection is released; a payload that no longer
        // parses leaves the section out rather than failing the panel.
        let Some(mut trust) = stored
            .and_then(|(legacy, compressed)| resolve_body(1, legacy, compressed).ok())
            .and_then(|payload| serde_json::from_str::<RawMessage>(&payload).ok())
            .filter(|message| !message.payload.headers.is_empty())
            .map(|message| message_trust(&message))
        else {
            return Ok(None);
        };
        let row = match verdict {
            Some(row) => Some(row.clone()),
            None => self.stored_verification(message_id)?,
        };
        trust.authentication = row.as_ref().and_then(authentication_from_stored);
        Ok(Some(trust))
    }

    /// The persisted DKIM verdict for one message, if ThreeStrands has
    /// verified it. Stored verdicts are final: readers never re-verify.
    pub fn stored_verification(&self, message_id: &str) -> DbResult<Option<StoredVerification>> {
        self.with_read_connection(|connection| {
            let found = connection
                .query_row(
                    "SELECT dkim_summary, dkim_neutral_reason, dmarc, from_domain, signer_domains, signatures, one_click_url, verified_at
                     FROM message_verification WHERE message_id = ?1",
                    [message_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, Option<String>>(6)?,
                            row.get::<_, String>(7)?,
                        ))
                    },
                )
                .optional()?;
            match found {
                None => Ok(None),
                Some((summary, reason, dmarc, from_domain, signers, signatures, one_click, at)) => {
                    let signer_domains: Vec<String> =
                        serde_json::from_str(&signers).map_err(serialization_error)?;
                    Ok(Some(StoredVerification {
                        dkim_summary: summary,
                        dkim_neutral_reason: reason,
                        dmarc,
                        from_domain,
                        signer_domains,
                        signatures,
                        one_click_url: one_click,
                        verified_at: at,
                    }))
                }
            }
        })
    }

    /// Persists a final DKIM verdict for one message. Callers only store
    /// final outcomes; transient ones (DNS unavailable) stay in memory.
    pub fn store_verification(
        &self,
        message_id: &str,
        verdict: &StoredVerification,
    ) -> DbResult<()> {
        let signer_domains =
            serde_json::to_string(&verdict.signer_domains).map_err(serialization_error)?;
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO message_verification(message_id, dkim_summary, dkim_neutral_reason, dmarc, from_domain, signer_domains, signatures, one_click_url, verified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(message_id) DO UPDATE SET
                     dkim_summary = excluded.dkim_summary,
                     dkim_neutral_reason = excluded.dkim_neutral_reason,
                     dmarc = excluded.dmarc,
                     from_domain = excluded.from_domain,
                     signer_domains = excluded.signer_domains,
                     signatures = excluded.signatures,
                     one_click_url = excluded.one_click_url,
                     verified_at = excluded.verified_at",
                params![
                    message_id,
                    verdict.dkim_summary,
                    verdict.dkim_neutral_reason,
                    verdict.dmarc,
                    verdict.from_domain,
                    signer_domains,
                    verdict.signatures,
                    verdict.one_click_url,
                    verdict.verified_at,
                ],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "tests/sender.rs"]
mod tests;
