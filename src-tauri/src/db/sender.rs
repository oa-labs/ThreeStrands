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
use crate::sender_trust::{
    message_trust, AuthenticationVerdicts, MessageTrust, SmimeCertificate, SmimeVerdict,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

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

/// One evaluated S/MIME signer, as persisted in
/// `message_smime_verification.signers`. `status` is the
/// [`SmimeVerdict`] status vocabulary; the certificate is present
/// whenever the signer certificate was located.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredSmimeSigner {
    pub status: String,
    pub certificate: Option<StoredSmimeCertificate>,
    pub digest_algorithm: Option<String>,
    pub signature_algorithm: Option<String>,
    pub signing_time: Option<String>,
}

/// Display metadata for one S/MIME signer certificate, as persisted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredSmimeCertificate {
    pub subject: String,
    pub issuer: String,
    pub san_emails: Vec<String>,
    pub not_before: String,
    pub not_after: String,
    pub sha256_fingerprint: String,
}

/// The persisted S/MIME verdict for one message
/// (`message_smime_verification`). `kind` and `status` are the table's
/// CHECK vocabulary; `signers` holds [`StoredSmimeSigner`] records as
/// JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredSmimeVerification {
    pub kind: String,
    pub status: String,
    pub signers: String,
    pub verified_at: String,
}

/// Most certificates kept per (account, address) in
/// `smime_certificates`; older ones (by `last_seen_at`) are evicted.
pub(crate) const MAX_HARVESTED_SMIME_CERTIFICATES: i64 = 8;

/// One harvested trusted signer certificate (`smime_certificates`):
/// the leaf certificate of a `Trusted` S/MIME signer, saved per account
/// for Phase 3 outbound encryption. `email` is the lowercased `From`
/// address whose `rfc822Name` SAN matched the certificate; timestamps
/// are RFC 3339. The row outlives its source message
/// (`source_message_id` becomes NULL) but not its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SmimeCertificateRecord {
    pub account_id: String,
    pub email: String,
    pub sha256_fingerprint: String,
    pub certificate_der: Vec<u8>,
    pub subject: String,
    pub issuer: String,
    pub not_before: String,
    pub not_after: String,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub source_message_id: Option<String>,
}

fn smime_certificate_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SmimeCertificateRecord> {
    Ok(SmimeCertificateRecord {
        account_id: row.get(0)?,
        email: row.get(1)?,
        sha256_fingerprint: row.get(2)?,
        certificate_der: row.get(3)?,
        subject: row.get(4)?,
        issuer: row.get(5)?,
        not_before: row.get(6)?,
        not_after: row.get(7)?,
        first_seen_at: row.get(8)?,
        last_seen_at: row.get(9)?,
        source_message_id: row.get(10)?,
    })
}

const SMIME_CERTIFICATE_COLUMNS: &str = "account_id, email, sha256_fingerprint, \
    certificate_der, subject, issuer, not_before, not_after, first_seen_at, \
    last_seen_at, source_message_id";

/// Which S/MIME shape a stored payload's root MIME entity declares.
/// Root only, like every S/MIME decision here: a nested signed part
/// never makes a message S/MIME.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PayloadSmimeKind {
    DetachedSigned,
    OpaqueSigned,
    Encrypted,
}

impl PayloadSmimeKind {
    /// The `SmimeVerdict.kind` spelling for this shape.
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::DetachedSigned => "detachedSigned",
            Self::OpaqueSigned => "opaqueSigned",
            Self::Encrypted => "encrypted",
        }
    }

    /// Whether this shape carries a signature to verify (encrypted
    /// messages are detected only; decryption is Phase 3).
    pub(crate) fn is_signed(&self) -> bool {
        !matches!(self, Self::Encrypted)
    }
}

/// Reads the S/MIME shape off a stored payload's root part. An
/// unwrapped opaque message (`smime_unwrapped`, set only by our own
/// ingest unwrapping) reads as opaque-signed; otherwise the root
/// `Content-Type` decides, with a root `application/(x-)pkcs7-mime`
/// of any other (or no) `smime-type` reading as opaque-signed.
pub(crate) fn payload_smime_kind(message: &RawMessage) -> Option<PayloadSmimeKind> {
    if message.smime_unwrapped {
        return Some(PayloadSmimeKind::OpaqueSigned);
    }
    let root = &message.payload;
    let header_type = root
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case("Content-Type"))
        .map(|header| crate::smime::detect::parse_content_type(&header.value));
    let field_type = root
        .mime_type
        .contains(';')
        .then(|| crate::smime::detect::parse_content_type(&root.mime_type));
    let param = |name: &str| -> Option<String> {
        header_type
            .as_ref()
            .and_then(|parsed| parsed.param(name))
            .or_else(|| field_type.as_ref().and_then(|parsed| parsed.param(name)))
            .map(str::to_string)
    };
    let media = root
        .mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let media = if media.is_empty() {
        header_type
            .as_ref()
            .map(|parsed| parsed.media.clone())
            .unwrap_or_default()
    } else {
        media
    };
    match media.as_str() {
        "multipart/signed" => match param("protocol") {
            Some(protocol)
                if protocol
                    .trim()
                    .eq_ignore_ascii_case("application/pkcs7-signature")
                    || protocol
                        .trim()
                        .eq_ignore_ascii_case("application/x-pkcs7-signature") =>
            {
                Some(PayloadSmimeKind::DetachedSigned)
            }
            _ => None,
        },
        "application/pkcs7-mime" | "application/x-pkcs7-mime" => match param("smime-type") {
            Some(kind)
                if kind.trim().eq_ignore_ascii_case("enveloped-data")
                    || kind.trim().eq_ignore_ascii_case("authenveloped-data") =>
            {
                Some(PayloadSmimeKind::Encrypted)
            }
            _ => Some(PayloadSmimeKind::OpaqueSigned),
        },
        _ => None,
    }
}

/// Maps a stored (or freshly computed, not yet stored) S/MIME verdict
/// onto the Trust section's verdict: the message-level outcome with
/// the first signer whose outcome equals it (its certificate,
/// algorithms, and signing time).
pub(crate) fn smime_verdict_from_stored(row: &StoredSmimeVerification) -> SmimeVerdict {
    let signers: Vec<StoredSmimeSigner> = serde_json::from_str(&row.signers).unwrap_or_default();
    let signer = signers.iter().find(|signer| signer.status == row.status);
    SmimeVerdict {
        kind: row.kind.clone(),
        status: row.status.clone(),
        certificate: signer
            .and_then(|signer| signer.certificate.as_ref())
            .map(|certificate| SmimeCertificate {
                subject: certificate.subject.clone(),
                issuer: certificate.issuer.clone(),
                san_emails: certificate.san_emails.clone(),
                not_before: certificate.not_before.clone(),
                not_after: certificate.not_after.clone(),
                sha256_fingerprint: certificate.sha256_fingerprint.clone(),
            }),
        digest_algorithm: signer.and_then(|signer| signer.digest_algorithm.clone()),
        signature_algorithm: signer.and_then(|signer| signer.signature_algorithm.clone()),
        signing_time: signer.and_then(|signer| signer.signing_time.clone()),
        verified_at: Some(row.verified_at.clone()),
        provisional: false,
    }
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

    /// Whether the sender of `message_id` is someone the user knows:
    /// the user has sent mail to the From address (in any account) or
    /// saved it as a contact. This is the same pair of signals
    /// [`Self::sender_familiarity`] reports as `sentCount` and
    /// `contactName`, so the automatic-verification gate and the
    /// Trust section's history agree. A missing message or sender
    /// address is not known.
    pub fn sender_is_known(&self, message_id: &str) -> DbResult<bool> {
        self.with_read_connection(|connection| {
            let known: i64 = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE id = ?1 AND (
                     EXISTS(SELECT 1 FROM contact_interactions
                            WHERE direction = 'sent' AND email = messages.sender_email)
                     OR EXISTS(SELECT 1 FROM contact_addresses
                               WHERE email = messages.sender_email)))",
                [message_id],
                |row| row.get(0),
            )?;
            Ok(known != 0)
        })
    }

    /// The account that owns `message_id`, or None when no stored message
    /// has that id. Callers gate a message read on this so a message in a
    /// hidden account answers exactly like a missing one.
    pub fn message_account_id(&self, message_id: &str) -> DbResult<Option<String>> {
        self.with_read_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT t.account_id FROM messages m JOIN threads t ON t.id = m.thread_id WHERE m.id = ?1",
                    [message_id],
                    |row| row.get(0),
                )
                .optional()?)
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
        self.message_trust_with_verdicts(message_id, verdict, None)
    }

    /// [`Self::message_trust_with_verdict`] plus a freshly computed
    /// S/MIME verdict on the same terms: when `smime_verdict` is present
    /// it wins over the stored row (a transient `trustUnavailable`
    /// ThreeStrands shows once but does not persist); when it is absent
    /// the stored row decides, and a payload whose root is S/MIME with
    /// no stored verdict reads `notChecked` with its kind.
    pub fn message_trust_with_verdicts(
        &self,
        message_id: &str,
        verdict: Option<&StoredVerification>,
        smime_verdict: Option<&StoredSmimeVerification>,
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
        let Some(raw_message) = stored
            .and_then(|(legacy, compressed)| resolve_body(1, legacy, compressed).ok())
            .and_then(|payload| serde_json::from_str::<RawMessage>(&payload).ok())
            .filter(|message| !message.payload.headers.is_empty())
        else {
            return Ok(None);
        };
        let mut trust = message_trust(&raw_message);
        let row = match verdict {
            Some(row) => Some(row.clone()),
            None => self.stored_verification(message_id)?,
        };
        trust.authentication = row.as_ref().and_then(authentication_from_stored);
        let stored_smime = self.stored_smime_verification(message_id)?;
        // A fresh verdict that was not stored is an offline or unavailable
        // result that an explicit check can still improve on.
        let provisional = smime_verdict.is_some() && stored_smime.is_none();
        let smime_row = smime_verdict.cloned().or(stored_smime);
        trust.smime = match smime_row {
            Some(row) => Some(SmimeVerdict {
                provisional,
                ..smime_verdict_from_stored(&row)
            }),
            None => payload_smime_kind(&raw_message).map(|kind| SmimeVerdict {
                kind: kind.as_str().to_string(),
                status: "notChecked".to_string(),
                certificate: None,
                digest_algorithm: None,
                signature_algorithm: None,
                signing_time: None,
                verified_at: None,
                provisional: false,
            }),
        };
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

    /// The persisted S/MIME verdict for one message, if ThreeStrands has
    /// verified it. Stored verdicts are final: readers never re-verify.
    pub fn stored_smime_verification(
        &self,
        message_id: &str,
    ) -> DbResult<Option<StoredSmimeVerification>> {
        self.with_read_connection(|connection| {
            let found = connection
                .query_row(
                    "SELECT kind, status, signers, verified_at
                     FROM message_smime_verification WHERE message_id = ?1",
                    [message_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?;
            Ok(found.map(
                |(kind, status, signers, verified_at)| StoredSmimeVerification {
                    kind,
                    status,
                    signers,
                    verified_at,
                },
            ))
        })
    }

    /// Persists a final S/MIME verdict for one message. Callers only
    /// store final outcomes; transient ones (trust unavailable) stay in
    /// memory.
    pub fn store_smime_verification(
        &self,
        message_id: &str,
        verdict: &StoredSmimeVerification,
    ) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO message_smime_verification(message_id, kind, status, signers, verified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(message_id) DO UPDATE SET
                     kind = excluded.kind,
                     status = excluded.status,
                     signers = excluded.signers,
                     verified_at = excluded.verified_at",
                params![
                    message_id,
                    verdict.kind,
                    verdict.status,
                    verdict.signers,
                    verdict.verified_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Saves one harvested trusted signer certificate: inserts it, or
    /// on conflict bumps `last_seen_at` and `source_message_id`. After
    /// an insert, keeps at most [`MAX_HARVESTED_SMIME_CERTIFICATES`]
    /// certificates per (account, address), evicting the oldest by
    /// `last_seen_at`. The certificate's email is stored lowercased.
    pub fn harvest_smime_certificate(&self, certificate: &SmimeCertificateRecord) -> DbResult<()> {
        let email = certificate.email.to_lowercase();
        self.with_transaction(|transaction| {
            transaction.execute(
                "INSERT INTO smime_certificates(account_id, email, sha256_fingerprint,
                     certificate_der, subject, issuer, not_before, not_after,
                     first_seen_at, last_seen_at, source_message_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(account_id, email, sha256_fingerprint) DO UPDATE SET
                     last_seen_at = excluded.last_seen_at,
                     source_message_id = excluded.source_message_id",
                params![
                    certificate.account_id,
                    email,
                    certificate.sha256_fingerprint,
                    certificate.certificate_der,
                    certificate.subject,
                    certificate.issuer,
                    certificate.not_before,
                    certificate.not_after,
                    certificate.first_seen_at,
                    certificate.last_seen_at,
                    certificate.source_message_id,
                ],
            )?;
            transaction.execute(
                "DELETE FROM smime_certificates
                 WHERE account_id = ?1 AND email = ?2
                   AND sha256_fingerprint NOT IN (
                       SELECT sha256_fingerprint FROM smime_certificates
                       WHERE account_id = ?1 AND email = ?2
                       ORDER BY last_seen_at DESC, sha256_fingerprint DESC
                       LIMIT ?3
                   )",
                params![
                    certificate.account_id,
                    email,
                    MAX_HARVESTED_SMIME_CERTIFICATES
                ],
            )?;
            Ok(())
        })
    }

    /// Deletes every harvested certificate whose validity window has
    /// ended. An expired certificate cannot be encrypted to, and
    /// verification never reads this table (each message keeps its own
    /// verdict), so it has no remaining use. A `not_after` that does not
    /// parse can never be selected either, so it goes too.
    pub fn prune_expired_smime_certificates(&self) -> DbResult<usize> {
        self.prune_smime_certificates_expired_at(Utc::now())
    }

    pub(crate) fn prune_smime_certificates_expired_at(
        &self,
        now: DateTime<Utc>,
    ) -> DbResult<usize> {
        self.with_transaction(|transaction| {
            let expired: Vec<(String, String, String)> = {
                let mut statement = transaction.prepare(
                    "SELECT account_id, email, sha256_fingerprint, not_after
                     FROM smime_certificates",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })?;
                let mut expired = Vec::new();
                for row in rows {
                    let (account_id, email, fingerprint, not_after) = row?;
                    let still_valid =
                        DateTime::parse_from_rfc3339(&not_after).is_ok_and(|until| now <= until);
                    if !still_valid {
                        expired.push((account_id, email, fingerprint));
                    }
                }
                expired
            };
            for (account_id, email, fingerprint) in &expired {
                transaction.execute(
                    "DELETE FROM smime_certificates
                     WHERE account_id = ?1 AND email = ?2 AND sha256_fingerprint = ?3",
                    params![account_id, email, fingerprint],
                )?;
            }
            Ok(expired.len())
        })
    }

    /// Harvested certificates for one (account, address), newest
    /// `last_seen_at` first. The address is matched lowercased.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Phase 3 encryption reads harvested certificates")
    )]
    pub fn smime_certificates_for(
        &self,
        account_id: &str,
        email: &str,
    ) -> DbResult<Vec<SmimeCertificateRecord>> {
        let email = email.to_lowercase();
        self.with_read_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {SMIME_CERTIFICATE_COLUMNS} FROM smime_certificates
                 WHERE account_id = ?1 AND email = ?2
                 ORDER BY last_seen_at DESC, sha256_fingerprint DESC"
            ))?;
            let rows =
                statement.query_map(params![account_id, email], smime_certificate_from_row)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// The newest harvested certificate for one (account, address)
    /// whose validity window contains `now` (RFC 3339, both ends
    /// inclusive), or `None` when no stored certificate is currently
    /// valid. Windows are compared as parsed instants, so equivalent
    /// RFC 3339 spellings compare equal.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Phase 3 encryption reads harvested certificates")
    )]
    pub fn current_smime_certificate_for(
        &self,
        account_id: &str,
        email: &str,
        now: &str,
    ) -> DbResult<Option<SmimeCertificateRecord>> {
        let Ok(now) = chrono::DateTime::parse_from_rfc3339(now) else {
            return Ok(None);
        };
        Ok(self
            .smime_certificates_for(account_id, email)?
            .into_iter()
            .find(|certificate| {
                let valid_from = chrono::DateTime::parse_from_rfc3339(&certificate.not_before);
                let valid_until = chrono::DateTime::parse_from_rfc3339(&certificate.not_after);
                matches!((valid_from, valid_until), (Ok(from), Ok(until)) if from <= now && now <= until)
            }))
    }
}

#[cfg(test)]
#[path = "tests/sender.rs"]
mod tests;
