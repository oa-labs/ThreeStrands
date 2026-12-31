//! Client-side DKIM and S/MIME verification service (Mail Verification
//! Stages 2c and 4a).
//!
//! Verdicts are computed only when a caller needs one — the Trust section
//! or a one-click unsubscribe — never in a background sweep and never at
//! sync time. A final verdict is persisted once (`message_verification`
//! for DKIM, `message_smime_verification` for S/MIME) and never
//! re-queried, so later DNS key rotation cannot invalidate
//! already-verified mail. One raw fetch serves both checks: Gmail raw
//! fetches are gated at 5 MB of estimated raw size for DKIM-only checks,
//! while a signed S/MIME message is fetched regardless; IMAP verifies
//! from its body cache with no extra traffic. Raw bytes are never
//! stored. Nothing here logs a message id together with a domain,
//! selector, DNS name, or certificate detail above debug level.
//!
//! Automatic checks (the Trust section read) obey the Verify Sender
//! Signatures setting, because a DNS lookup or a certificate fetch
//! can tell a sender the message was opened: `manual` never looks
//! anything up, `known` (the default) looks only for known senders'
//! aligned signatures, and `all` checks everyone. Automatic S/MIME
//! chain evaluation is offline in every mode, and only a Trusted
//! offline result is persisted. Explicit checks (the Trust section's
//! check button and one-click unsubscribe) always run the full
//! check with the OS defaults. A check skipped by the setting
//! stores nothing and reads as not checked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use chrono::Utc;

use crate::db::{
    payload_smime_kind, Database, PayloadSmimeKind, SignatureVerification, SmimeCertificateRecord,
    StoredSignature, StoredSmimeCertificate, StoredSmimeSigner, StoredSmimeVerification,
    StoredVerification,
};
use crate::dkim::{
    has_aligned_signature, verify_dkim, verify_dkim_aligned_only, DmarcOutcome, NeutralReason,
    SignatureOutcome, SigningAlgorithm, VerificationOutcome, VerificationSummary,
};
use crate::dns::{CachingResolver, SharedTxtResolver};
use crate::mime::{MimePart, RawMessage};
use crate::provider::MailFetch;
use crate::{run_database_task, AccountRegistry};

/// Gmail messages estimated larger than this are reported "not checked"
/// instead of paying a `format=raw` fetch (which re-downloads attachments
/// the synced payload leaves out).
const GMAIL_RAW_SIZE_LIMIT: u64 = 5 * 1024 * 1024;

/// Who asked for a check. Automatic checks ride along with reading
/// the Trust section, so they obey the Verify Sender Signatures
/// setting and keep S/MIME chain evaluation offline. Explicit
/// checks (the Trust section's check button, one-click
/// unsubscribe) always run in full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerificationRequest {
    Automatic,
    Explicit,
}

pub struct MailVerificationService {
    database: Arc<Database>,
    resolver: SharedTxtResolver,
    /// The OS-trust boundary for S/MIME chains, injectable for tests
    /// (as the resolver is). Evaluation can block on network, so it
    /// runs on the blocking pool.
    smime_trust: Arc<dyn crate::smime::SmimeTrustVerifier>,
    /// One in-flight verification per message, so the Trust section and
    /// an unsubscribe click never fetch the same raw message twice.
    /// Entries live for the app's life (one small Arc per verified
    /// message); removing an entry while a waiter holds its Arc would
    /// let a third caller start a parallel fetch.
    guards: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl MailVerificationService {
    /// The production service: one shared TTL-caching resolver over the
    /// OS resolver, kept for the app's life so DNS answers are reused
    /// across messages.
    pub fn production(database: Arc<Database>) -> Self {
        Self::new(
            database,
            Arc::new(CachingResolver::new(crate::dns::system_resolver())),
        )
    }

    pub fn new(database: Arc<Database>, resolver: SharedTxtResolver) -> Self {
        Self {
            database,
            resolver,
            smime_trust: Arc::from(crate::smime::trust::platform_verifier()),
            guards: Mutex::new(HashMap::new()),
        }
    }

    /// Replaces the S/MIME trust verifier (tests inject a mock).
    #[cfg(test)]
    pub fn with_smime_trust_verifier(
        mut self,
        verifier: Arc<dyn crate::smime::SmimeTrustVerifier>,
    ) -> Self {
        self.smime_trust = verifier;
        self
    }

    /// The full check: every DKIM signature, DMARC for aligned
    /// passes, and S/MIME chain evaluation with the OS defaults
    /// (network allowed). Used for explicit requests — the Trust
    /// section's check button and one-click unsubscribe — which the
    /// Verify Sender Signatures setting never gates.
    pub async fn ensure_verdicts(
        &self,
        message_id: &str,
        fetch: &dyn MailFetch,
        gmail_size_gate: bool,
    ) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
        self.run_verification(
            message_id,
            fetch,
            gmail_size_gate,
            VerificationRequest::Explicit,
        )
        .await
    }

    /// The automatic check behind reading the Trust section. Honors
    /// the Verify Sender Signatures setting: `manual` performs no
    /// DKIM lookups, `known` only queries aligned signatures of
    /// known senders, and `all` behaves like the full check for
    /// DKIM. S/MIME chain evaluation is offline in every mode here,
    /// and only a Trusted result is persisted; every other outcome
    /// stays transient so an explicit check can still run. A DKIM
    /// half skipped by the setting reports `None` and stores
    /// nothing, reading as not checked.
    pub async fn ensure_verdicts_automatic(
        &self,
        message_id: &str,
        fetch: &dyn MailFetch,
        gmail_size_gate: bool,
    ) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
        self.run_verification(
            message_id,
            fetch,
            gmail_size_gate,
            VerificationRequest::Automatic,
        )
        .await
    }

    /// Computes whichever verdicts are missing for one message (DKIM
    /// and/or S/MIME) and returns the ones computed by this call —
    /// persisted when final, transient when not (`trustUnavailable`,
    /// a non-Trusted automatic S/MIME result, DNS-unavailable DKIM).
    /// A stored verdict is never recomputed. One raw fetch serves both
    /// checks; the 5 MB Gmail gate applies to DKIM-only fetches, while
    /// a signed S/MIME message is fetched regardless (up to the
    /// provider's raw cap). An encrypted message needs no raw bytes:
    /// its `unsupportedEncrypted` verdict is persisted directly. When
    /// the raw bytes say the message is not S/MIME at all, nothing is
    /// stored and the S/MIME half reports `None`.
    async fn run_verification(
        &self,
        message_id: &str,
        fetch: &dyn MailFetch,
        gmail_size_gate: bool,
        request: VerificationRequest,
    ) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
        let guard = self.guard_for(message_id);
        let _permit = guard.lock().await;
        let needs_dkim = self.stored(message_id).await.is_none();
        let smime_stored = self.stored_smime(message_id).await;
        let payload_message = self.stored_raw_message(message_id).await;
        let payload_kind = payload_message.as_ref().and_then(payload_smime_kind);
        let needs_smime_signed =
            payload_kind.is_some_and(|kind| kind.is_signed()) && smime_stored.is_none();
        let needs_smime_encrypted =
            payload_kind == Some(PayloadSmimeKind::Encrypted) && smime_stored.is_none();

        // The Verify Sender Signatures setting gates only automatic
        // DKIM lookups (and, below, S/MIME network use and
        // persistence). Explicit checks ignore it. In `known` mode
        // the sender must be someone the user knows before any fetch
        // is spent on DKIM; alignment is judged from the raw bytes
        // once fetched — fetching from the provider (Gmail API or
        // the IMAP body cache) tells the sender nothing.
        let explicit = request == VerificationRequest::Explicit;
        let setting = if explicit {
            SignatureVerification::All
        } else {
            self.signature_setting().await
        };
        let dkim_may_run = explicit
            || match setting {
                SignatureVerification::All => true,
                SignatureVerification::Manual => false,
                SignatureVerification::Known => {
                    needs_dkim && self.sender_is_known(message_id).await
                }
            };
        if needs_dkim && !dkim_may_run {
            log::debug!("dkim verification skipped by the signature setting");
        }
        let aligned_only = !explicit && setting == SignatureVerification::Known && dkim_may_run;

        let over_gate = gmail_size_gate
            && payload_message
                .as_ref()
                .is_some_and(|message| estimated_raw_size(&message.payload) > GMAIL_RAW_SIZE_LIMIT);
        if needs_dkim && over_gate && !needs_smime_signed {
            log::debug!("dkim verification skipped: message too large to fetch raw");
        }
        // On a partial IMAP message (lazy attachments), automatic verification
        // must not trigger a full-message BODY.PEEK[] download. Explicit checks
        // still run.
        let partial_skip = !gmail_size_gate
            && !explicit
            && !needs_smime_signed
            && payload_message
                .as_ref()
                .is_some_and(|message| has_unfetched_parts(&message.payload));
        if needs_dkim && partial_skip {
            log::debug!("dkim verification skipped: message has unfetched parts");
        }
        let fetch_needed =
            needs_smime_signed || (needs_dkim && dkim_may_run && !over_gate && !partial_skip);
        let raw = if fetch_needed {
            match fetch.raw_message(message_id).await {
                Ok(raw) => Some(raw),
                Err(_) => {
                    log::debug!("verification skipped: raw message unavailable");
                    None
                }
            }
        } else {
            None
        };

        let mut fresh_dkim = None;
        let mut fresh_smime = None;
        if let Some(raw) = &raw {
            if needs_dkim && dkim_may_run && (!aligned_only || has_aligned_signature(raw)) {
                let outcome = if aligned_only {
                    verify_dkim_aligned_only(raw, SystemTime::now(), &*self.resolver).await
                } else {
                    verify_dkim(raw, SystemTime::now(), &*self.resolver).await
                };
                let one_click_url = if outcome.unsubscribe_one_click_covered {
                    verified_one_click_url(raw, message_id)
                } else {
                    None
                };
                let verdict = to_stored_verification(&outcome, one_click_url);
                if !is_transient(&outcome) && self.store(message_id, &verdict).await.is_err() {
                    log::debug!("dkim verdict computed but could not be stored");
                }
                fresh_dkim = Some(verdict);
            }
            if needs_smime_signed {
                // OS trust evaluation can block on network: blocking pool.
                // Automatic checks evaluate offline (no fetch can tell
                // the issuer the message was opened); explicit checks
                // use the OS defaults.
                let verifier = self.smime_trust.clone();
                let raw_bytes = raw.clone();
                let now = SystemTime::now();
                let allow_network = explicit;
                let report = tokio::task::spawn_blocking(move || {
                    crate::smime::verify(&raw_bytes, verifier.as_ref(), now, allow_network)
                })
                .await
                .ok();
                if let Some(report) = report {
                    if report.outcome != crate::smime::SmimeOutcome::NotSmime {
                        if let Some(kind) = smime_kind_name(report.kind) {
                            let row = to_stored_smime(&report, kind, Utc::now().to_rfc3339());
                            // Automatic offline evaluation persists
                            // only Trusted: any other outcome may
                            // reflect a chain only a network fetch
                            // could complete, so it stays transient
                            // and an explicit check can still run.
                            // Explicit checks persist everything
                            // except trust-unavailable, as before.
                            let persist = if explicit {
                                report.outcome != crate::smime::SmimeOutcome::TrustUnavailable
                            } else {
                                report.outcome == crate::smime::SmimeOutcome::Trusted
                            };
                            if persist && self.store_smime(message_id, &row).await.is_err() {
                                log::debug!("smime verdict computed but could not be stored");
                            }
                            // Harvest trusted signers' certificates for
                            // Phase 3 encryption. Only a freshly computed
                            // message-level Trusted outcome qualifies, and
                            // failure here never fails verification.
                            if report.outcome == crate::smime::SmimeOutcome::Trusted {
                                self.harvest_trusted_signers(message_id, raw, &report).await;
                            }
                            fresh_smime = Some(row);
                        }
                    }
                }
            }
        }
        if needs_smime_encrypted && fresh_smime.is_none() {
            let row = StoredSmimeVerification {
                kind: PayloadSmimeKind::Encrypted.as_str().to_string(),
                status: "unsupportedEncrypted".to_string(),
                signers: "[]".to_string(),
                verified_at: Utc::now().to_rfc3339(),
            };
            if self.store_smime(message_id, &row).await.is_err() {
                log::debug!("encrypted smime verdict could not be stored");
            }
            fresh_smime = Some(row);
        }
        (fresh_dkim, fresh_smime)
    }

    fn guard_for(&self, message_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guards = match self.guards.lock() {
            Ok(guards) => guards,
            Err(poisoned) => poisoned.into_inner(),
        };
        guards
            .entry(message_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// The Verify Sender Signatures setting, read fresh for each
    /// automatic check so a change applies to the next message
    /// opened. A read failure falls back to the restrictive default
    /// rather than checking everyone.
    async fn signature_setting(&self) -> SignatureVerification {
        let database = self.database.clone();
        match run_database_task(move || database.signature_verification()).await {
            Ok(setting) => setting,
            Err(_) => {
                log::debug!("signature verification setting unreadable; using the default");
                SignatureVerification::Known
            }
        }
    }

    /// Whether the message's sender is known (mail sent to them or
    /// a saved contact). A read failure is not known.
    async fn sender_is_known(&self, message_id: &str) -> bool {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        match run_database_task(move || database.sender_is_known(&message_id)).await {
            Ok(known) => known,
            Err(_) => {
                log::debug!("sender familiarity unreadable; treating sender as not known");
                false
            }
        }
    }

    async fn stored(&self, message_id: &str) -> Option<StoredVerification> {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        run_database_task(move || database.stored_verification(&message_id))
            .await
            .ok()
            .flatten()
    }

    async fn store(&self, message_id: &str, verdict: &StoredVerification) -> Result<(), String> {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        let verdict = verdict.clone();
        run_database_task(move || database.store_verification(&message_id, &verdict))
            .await
            .map_err(|error| error.to_string())
    }

    async fn stored_smime(&self, message_id: &str) -> Option<StoredSmimeVerification> {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        run_database_task(move || database.stored_smime_verification(&message_id))
            .await
            .ok()
            .flatten()
    }

    async fn store_smime(
        &self,
        message_id: &str,
        verdict: &StoredSmimeVerification,
    ) -> Result<(), String> {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        let verdict = verdict.clone();
        run_database_task(move || database.store_smime_verification(&message_id, &verdict))
            .await
            .map_err(|error| error.to_string())
    }

    /// Saves each Trusted signer's leaf certificate from a freshly
    /// Trusted report, keyed by the message's account and its
    /// lowercased From address, so Phase 3 encryption has recipient
    /// certificates ready. Verification already matched the From
    /// address against the signer's rfc822Name SANs for a Trusted
    /// outcome; that match is rechecked here so a subject-name-only
    /// match never harvests. Best-effort: failures log at debug and
    /// never fail verification, and no address, subject, or
    /// fingerprint is ever logged.
    async fn harvest_trusted_signers(
        &self,
        message_id: &str,
        raw: &[u8],
        report: &crate::smime::VerificationReport,
    ) {
        let headers = crate::smime::detect::root_headers(raw);
        let Some(from) = crate::smime::detect::single_from_address(&headers) else {
            return;
        };
        let email = from.to_lowercase();
        // Fixed-width UTC, because the cap and the reads order
        // `last_seen_at` as text.
        let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
        let mut certificates: Vec<SmimeCertificateRecord> = Vec::new();
        for signer in &report.signers {
            if signer.outcome != crate::smime::SmimeOutcome::Trusted {
                continue;
            }
            let (Some(certificate), Some(certificate_der)) =
                (&signer.certificate, &signer.certificate_der)
            else {
                continue;
            };
            if !certificate
                .san_emails
                .iter()
                .any(|san| crate::smime::policy::addresses_equal(san, &from))
            {
                continue;
            }
            certificates.push(SmimeCertificateRecord {
                account_id: String::new(),
                email: email.clone(),
                sha256_fingerprint: certificate.sha256_fingerprint.clone(),
                certificate_der: certificate_der.clone(),
                subject: certificate.subject.clone(),
                issuer: certificate.issuer.clone(),
                not_before: rfc3339(certificate.not_before),
                not_after: rfc3339(certificate.not_after),
                first_seen_at: now.clone(),
                last_seen_at: now.clone(),
                source_message_id: Some(message_id.to_string()),
            });
        }
        if certificates.is_empty() {
            return;
        }
        let database = self.database.clone();
        let message_id = message_id.to_string();
        let harvested = run_database_task(move || -> crate::db::DbResult<()> {
            let account_id = database.message_account(&message_id)?;
            for certificate in &mut certificates {
                certificate.account_id = account_id.clone();
                database.harvest_smime_certificate(certificate)?;
            }
            Ok(())
        })
        .await;
        if harvested.is_err() {
            log::debug!("trusted smime certificates could not be harvested");
        }
    }

    /// The stored provider payload for one message, when it is cached
    /// and parses. The Gmail size gate estimates from its part sizes
    /// (every part's `body.size` at base64's 4/3, plus header bytes);
    /// no stored payload means no estimate and no gate — the fetch
    /// itself is capped by the provider.
    async fn stored_raw_message(&self, message_id: &str) -> Option<RawMessage> {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        let json = run_database_task(move || database.message_metadata(&message_id))
            .await
            .ok()
            .flatten()?;
        serde_json::from_str::<RawMessage>(&json).ok()
    }
}

/// Whether any MIME part in `root` is still unfetched (metadata only).
/// Iterative so a hostile part tree cannot overflow the stack.
fn has_unfetched_parts(root: &MimePart) -> bool {
    let mut stack: Vec<&MimePart> = vec![root];
    while let Some(part) = stack.pop() {
        if part.body.data.is_none() && part.body.attachment_id.is_some() {
            return true;
        }
        stack.extend(part.parts.iter());
    }
    false
}

/// Estimated raw RFC 5322 size of a stored payload. Iterative so a
/// hostile part tree cannot overflow the stack.
fn estimated_raw_size(root: &MimePart) -> u64 {
    let mut total: u64 = 0;
    let mut stack: Vec<&MimePart> = vec![root];
    while let Some(part) = stack.pop() {
        for header in &part.headers {
            total = total.saturating_add((header.name.len() + header.value.len() + 4) as u64);
        }
        total = total.saturating_add(part.body.size.saturating_mul(4) / 3);
        stack.extend(part.parts.iter());
    }
    total
}

/// The one-click endpoint to persist, when the verified raw message
/// carries exactly one `List-Unsubscribe` and one
/// `List-Unsubscribe-Post`: an extra unsigned copy above the signed one
/// (DKIM signs the bottom-most instance; readers take the first) could
/// otherwise redirect the POST.
fn verified_one_click_url(raw: &[u8], message_id: &str) -> Option<String> {
    let parsed = crate::provider::imap::rfc822::to_raw_message(raw, message_id, Vec::new()).ok()?;
    let count = |name: &str| {
        parsed
            .payload
            .headers
            .iter()
            .filter(|header| header.name.eq_ignore_ascii_case(name))
            .count()
    };
    if count("List-Unsubscribe") != 1 || count("List-Unsubscribe-Post") != 1 {
        return None;
    }
    crate::mime::one_click_unsubscribe_url(&parsed.payload)
}

/// Whether this outcome must not be persisted: the DMARC lookup failed,
/// or a signature could not be checked (DNS unavailable) without an
/// aligned pass carrying the verdict. Transient results are shown for
/// the current call and rechecked next time.
fn is_transient(outcome: &VerificationOutcome) -> bool {
    match &outcome.summary {
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::Unavailable,
            ..
        } => true,
        VerificationSummary::AlignedPass { .. } => false,
        _ => outcome
            .signatures
            .iter()
            .any(|signature| matches!(signature, SignatureOutcome::Unavailable)),
    }
}

fn neutral_reason_name(reason: NeutralReason) -> &'static str {
    match reason {
        NeutralReason::NoSignature => "no_signature",
        NeutralReason::Unavailable => "unavailable",
        NeutralReason::KeyMissing => "key_missing",
        NeutralReason::KeyRevoked => "key_revoked",
        NeutralReason::KeyAmbiguous => "key_ambiguous",
        NeutralReason::Weak => "weak",
        NeutralReason::Partial => "partial",
        NeutralReason::Expired => "expired",
        NeutralReason::Malformed => "malformed",
    }
}

fn stored_signature(outcome: &SignatureOutcome) -> StoredSignature {
    let bare = |name: &str| StoredSignature {
        outcome: name.to_string(),
        domain: None,
        selector: None,
        algorithm: None,
        key_bits: None,
        covers_list_unsubscribe: false,
        covers_list_unsubscribe_post: false,
    };
    match outcome {
        SignatureOutcome::Pass(details) => StoredSignature {
            outcome: "pass".to_string(),
            domain: Some(details.domain.clone()),
            selector: Some(details.selector.clone()),
            algorithm: Some(
                match details.algorithm {
                    SigningAlgorithm::RsaSha256 => "rsa-sha256",
                    SigningAlgorithm::Ed25519Sha256 => "ed25519-sha256",
                }
                .to_string(),
            ),
            key_bits: details.key_bits,
            covers_list_unsubscribe: details.covers_list_unsubscribe,
            covers_list_unsubscribe_post: details.covers_list_unsubscribe_post,
        },
        SignatureOutcome::BodyHashMismatch => bare("body_hash_mismatch"),
        SignatureOutcome::BadSignature => bare("bad_signature"),
        SignatureOutcome::Weak => bare("weak"),
        SignatureOutcome::Partial(_) => bare("partial"),
        SignatureOutcome::Expired => bare("expired"),
        SignatureOutcome::KeyMissing => bare("key_missing"),
        SignatureOutcome::KeyRevoked => bare("key_revoked"),
        SignatureOutcome::KeyAmbiguous => bare("key_ambiguous"),
        SignatureOutcome::Unavailable => bare("unavailable"),
        SignatureOutcome::Malformed => bare("malformed"),
    }
}

fn to_stored_verification(
    outcome: &VerificationOutcome,
    one_click_url: Option<String>,
) -> StoredVerification {
    let (summary, dmarc, signer_domains, neutral_reason) = match &outcome.summary {
        VerificationSummary::AlignedPass {
            dmarc,
            signer_domains,
        } => (
            "aligned_pass",
            match dmarc {
                DmarcOutcome::Pass => Some("pass"),
                DmarcOutcome::NoPolicy => Some("no_policy"),
                DmarcOutcome::Unavailable => None,
            },
            signer_domains.clone(),
            None,
        ),
        VerificationSummary::UnalignedPass { signer_domains } => {
            ("unaligned_pass", None, signer_domains.clone(), None)
        }
        VerificationSummary::CryptoFailure => ("crypto_failure", None, Vec::new(), None),
        VerificationSummary::Neutral { reason } => (
            "neutral",
            None,
            Vec::new(),
            Some(neutral_reason_name(*reason)),
        ),
    };
    let signatures: Vec<StoredSignature> =
        outcome.signatures.iter().map(stored_signature).collect();
    StoredVerification {
        dkim_summary: summary.to_string(),
        dkim_neutral_reason: neutral_reason.map(str::to_string),
        dmarc: dmarc.map(str::to_string),
        from_domain: outcome.from_domain.clone(),
        signer_domains,
        signatures: serde_json::to_string(&signatures).unwrap_or_else(|_| "[]".to_string()),
        one_click_url,
        verified_at: Utc::now().to_rfc3339(),
    }
}

/// The `SmimeVerdict.status` spelling of a verifier outcome
/// (camelCase of the variant).
fn smime_status_name(outcome: crate::smime::SmimeOutcome) -> &'static str {
    match outcome {
        crate::smime::SmimeOutcome::Trusted => "trusted",
        crate::smime::SmimeOutcome::Expired => "expired",
        crate::smime::SmimeOutcome::UntrustedIssuer => "untrustedIssuer",
        crate::smime::SmimeOutcome::Revoked => "revoked",
        crate::smime::SmimeOutcome::TrustUnavailable => "trustUnavailable",
        crate::smime::SmimeOutcome::EmailMismatch => "emailMismatch",
        crate::smime::SmimeOutcome::WrongUsage => "wrongUsage",
        crate::smime::SmimeOutcome::InvalidSignature => "invalidSignature",
        crate::smime::SmimeOutcome::WeakAlgorithm => "weakAlgorithm",
        crate::smime::SmimeOutcome::Malformed => "malformed",
        crate::smime::SmimeOutcome::CertificateMissing => "certificateMissing",
        crate::smime::SmimeOutcome::UnsupportedEncrypted => "unsupportedEncrypted",
        crate::smime::SmimeOutcome::NotSmime => "notSmime",
    }
}

/// The `SmimeVerdict.kind` spelling of a detected shape, or `None`
/// for a message that is not S/MIME.
fn smime_kind_name(kind: crate::smime::SmimeKind) -> Option<&'static str> {
    match kind {
        crate::smime::SmimeKind::DetachedSigned => Some("detachedSigned"),
        crate::smime::SmimeKind::OpaqueSigned => Some("opaqueSigned"),
        crate::smime::SmimeKind::Encrypted => Some("encrypted"),
        crate::smime::SmimeKind::NotSmime => None,
    }
}

fn rfc3339(time: SystemTime) -> String {
    chrono::DateTime::<Utc>::from(time).to_rfc3339()
}

fn to_stored_smime(
    report: &crate::smime::VerificationReport,
    kind: &'static str,
    verified_at: String,
) -> StoredSmimeVerification {
    let signers: Vec<StoredSmimeSigner> = report
        .signers
        .iter()
        .map(|signer| StoredSmimeSigner {
            status: smime_status_name(signer.outcome).to_string(),
            certificate: signer
                .certificate
                .as_ref()
                .map(|certificate| StoredSmimeCertificate {
                    subject: certificate.subject.clone(),
                    issuer: certificate.issuer.clone(),
                    san_emails: certificate.san_emails.clone(),
                    not_before: rfc3339(certificate.not_before),
                    not_after: rfc3339(certificate.not_after),
                    sha256_fingerprint: certificate.sha256_fingerprint.clone(),
                }),
            digest_algorithm: Some(signer.digest_algorithm.clone()),
            signature_algorithm: Some(signer.signature_algorithm.clone()),
            signing_time: signer.signing_time.map(rfc3339),
        })
        .collect();
    StoredSmimeVerification {
        kind: kind.to_string(),
        status: smime_status_name(report.outcome).to_string(),
        signers: serde_json::to_string(&signers).unwrap_or_else(|_| "[]".to_string()),
        verified_at,
    }
}

/// Best-effort automatic verification for the Trust section read:
/// resolves the message's account and provider, then runs the
/// service under the Verify Sender Signatures setting. Any failure
/// — unknown message, disconnected account, provider error — means
/// "not checked" and yields `(None, None)`. Each half is the verdict
/// computed by this call (persisted when final, transient when not).
pub async fn ensure_for_message(
    database: &Arc<Database>,
    accounts: &AccountRegistry,
    service: &MailVerificationService,
    message_id: &str,
) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
    let Some((fetch, gmail_size_gate)) = fetch_for_message(database, accounts, message_id).await
    else {
        return (None, None);
    };
    service
        .ensure_verdicts_automatic(message_id, fetch.as_ref(), gmail_size_gate)
        .await
}

/// Best-effort explicit verification for the Trust section's check
/// button and one-click unsubscribe: the full check, whatever the
/// Verify Sender Signatures setting says. Same "not checked"
/// failure contract as [`ensure_for_message`].
pub async fn ensure_for_message_explicit(
    database: &Arc<Database>,
    accounts: &AccountRegistry,
    service: &MailVerificationService,
    message_id: &str,
) -> (Option<StoredVerification>, Option<StoredSmimeVerification>) {
    let Some((fetch, gmail_size_gate)) = fetch_for_message(database, accounts, message_id).await
    else {
        return (None, None);
    };
    service
        .ensure_verdicts(message_id, fetch.as_ref(), gmail_size_gate)
        .await
}

async fn fetch_for_message(
    database: &Arc<Database>,
    accounts: &AccountRegistry,
    message_id: &str,
) -> Option<(Arc<dyn MailFetch>, bool)> {
    let lookup_database = database.clone();
    let message_id = message_id.to_string();
    let account_id = run_database_task(move || lookup_database.message_account(&message_id))
        .await
        .ok()?;
    // Clone the account's auth and release the registry lock before
    // building the provider, which reads the database: that runs on the
    // database pool like `Correspondence::provider_for`, never on the async
    // runtime while other commands wait for the lock.
    let auth = accounts
        .lock()
        .await
        .get(&account_id)
        .map(|connected| connected.auth.clone())?;
    let gmail_size_gate = auth.mail_provider() == crate::models::MailProviderKind::Gmail;
    let provider_database = database.clone();
    let provider = run_database_task(move || {
        auth.provider(&provider_database)
            .map_err(|error| error.to_string())
    })
    .await
    .ok()?;
    let fetch: Arc<dyn MailFetch> = provider;
    Some((fetch, gmail_size_gate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::{DnsError, DnsName, MockResolver, TxtAnswer, TxtRecord};
    use crate::mime::{MimeBody, MimeHeader, MimePart, NormalizedMessage, UnsubscribeMetadata};
    use crate::models::UnsubscribeMethod;
    use crate::provider::{ProviderError, ProviderResult};
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use ed25519_dalek::{Signer, SigningKey};
    use sha2::{Digest, Sha256};
    use std::time::Duration;

    const ACCOUNT: &str = "you@example.com";
    const DOMAIN: &str = "launch.example";
    const SELECTOR: &str = "test";

    /// A `MailFetch` stand-in serving one scripted raw message (or none).
    struct FakeFetch {
        raw: Mutex<Option<Vec<u8>>>,
        calls: Mutex<usize>,
    }

    impl FakeFetch {
        fn new(raw: Vec<u8>) -> Self {
            Self {
                raw: Mutex::new(Some(raw)),
                calls: Mutex::new(0),
            }
        }
        fn call_count(&self) -> usize {
            *self.calls.lock().unwrap()
        }
        fn drop_raw(&self) {
            *self.raw.lock().unwrap() = None;
        }
    }

    #[async_trait::async_trait]
    impl MailFetch for FakeFetch {
        async fn fetch_message(&self, _id: &str) -> ProviderResult<RawMessage> {
            Err(ProviderError::Other("unused".into()))
        }
        async fn attachment_bytes(&self, _message: &str, _handle: &str) -> ProviderResult<Vec<u8>> {
            Err(ProviderError::Other("unused".into()))
        }
        async fn raw_message(&self, _id: &str) -> ProviderResult<Vec<u8>> {
            *self.calls.lock().unwrap() += 1;
            self.raw
                .lock()
                .unwrap()
                .clone()
                .ok_or(ProviderError::NotFound)
        }
    }

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn key_answer() -> TxtAnswer {
        let record = format!(
            "v=DKIM1; k=ed25519; p={}",
            B64.encode(signing_key().verifying_key().to_bytes())
        );
        TxtAnswer::Found {
            records: vec![TxtRecord {
                strings: vec![record.into_bytes()],
            }],
            ttl: Duration::from_secs(300),
        }
    }

    fn dmarc_answer() -> TxtAnswer {
        TxtAnswer::Found {
            records: vec![TxtRecord {
                strings: vec![b"v=DMARC1; p=reject;".to_vec()],
            }],
            ttl: Duration::from_secs(300),
        }
    }

    fn no_records() -> TxtAnswer {
        TxtAnswer::NoRecords {
            ttl: Duration::from_secs(300),
        }
    }

    fn script_answers(resolver: &MockResolver) {
        resolver.answer(
            &DnsName::parse(&format!("{SELECTOR}._domainkey.{DOMAIN}")).unwrap(),
            key_answer(),
        );
        resolver.answer(
            &DnsName::parse(&format!("_dmarc.{DOMAIN}")).unwrap(),
            dmarc_answer(),
        );
    }

    /// Sign with simple/simple canonicalization, the bottom-most instance
    /// of each signed header winning — the same choices the verifier
    /// makes. Bodies are single lines ending in CRLF, whose simple
    /// canonical form is the body itself.
    fn sign_message(headers: &[(String, String)], body: &str, signed: &[&str]) -> Vec<u8> {
        sign_message_at(headers, body, signed, DOMAIN)
    }

    fn sign_message_at(
        headers: &[(String, String)],
        body: &str,
        signed: &[&str],
        domain: &str,
    ) -> Vec<u8> {
        assert!(body.ends_with("\r\n") && !body.ends_with("\r\n\r\n"));
        let bh = B64.encode(Sha256::digest(body.as_bytes()));
        let tags = format!(
            "v=1; a=ed25519-sha256; c=simple/simple; d={domain}; s={SELECTOR}; h={}; bh={bh}; b=",
            signed.join(":")
        );
        let mut data = Vec::new();
        for name in signed {
            if let Some((header_name, value)) = headers
                .iter()
                .rev()
                .find(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
            {
                data.extend_from_slice(format!("{header_name}: {value}\r\n").as_bytes());
            }
        }
        data.extend_from_slice(format!("DKIM-Signature: {tags}").as_bytes());
        let signature = signing_key().sign(Sha256::digest(&data).as_slice());
        let mut message = format!(
            "DKIM-Signature: {tags}{}\r\n",
            B64.encode(signature.to_bytes())
        );
        for (name, value) in headers {
            message.push_str(&format!("{name}: {value}\r\n"));
        }
        message.push_str("\r\n");
        message.push_str(body);
        message.into_bytes()
    }

    fn base_headers() -> Vec<(String, String)> {
        vec![
            ("From".into(), "News <news@launch.example>".into()),
            ("To".into(), "Bob <bob@example.net>".into()),
            ("Subject".into(), "Hello".into()),
            ("Date".into(), "Fri, 11 Jul 2003 21:00:37 -0700".into()),
        ]
    }

    fn signed_message() -> Vec<u8> {
        sign_message(
            &base_headers(),
            "Hello body.\r\n",
            &["from", "to", "subject", "date"],
        )
    }

    /// An in-memory database holding one message whose stored provider
    /// payload mirrors the signed headers (plus any body size the test
    /// needs for the Gmail estimate).
    fn database_with_message(
        id: &str,
        body_size: u64,
        unsubscribe: Option<UnsubscribeMetadata>,
    ) -> Arc<Database> {
        let database = Arc::new(Database::open_memory());
        let payload = RawMessage {
            id: id.into(),
            thread_id: format!("{id}-thread"),
            label_ids: vec!["INBOX".into()],
            snippet: String::new(),
            internal_date: String::new(),
            payload: MimePart {
                headers: base_headers()
                    .iter()
                    .map(|(name, value)| MimeHeader {
                        name: name.clone(),
                        value: value.clone(),
                    })
                    .collect(),
                body: MimeBody {
                    size: body_size,
                    ..MimeBody::default()
                },
                ..MimePart::default()
            },
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        let item = NormalizedMessage {
            id: id.into(),
            thread_id: format!("{id}-thread"),
            subject: "Hello".into(),
            from: "News <news@launch.example>".into(),
            to: vec![ACCOUNT.into()],
            cc: Vec::new(),
            cc_bcc: Vec::new(),
            date: "2026-11-01T00:00:00Z".into(),
            body_html: String::new(),
            body_text: "Hello body.".into(),
            snippet: "Hello body.".into(),
            labels: vec!["INBOX".into()],
            metadata_json: serde_json::to_string(&payload).unwrap(),
            unsubscribe,
            attachments: Vec::new(),
        };
        database.upsert_thread(ACCOUNT, &[item]).unwrap();
        database
    }

    fn service(database: Arc<Database>, resolver: MockResolver) -> MailVerificationService {
        MailVerificationService::new(database, Arc::new(resolver))
    }

    /// Saves the fixture sender (`news@launch.example`) as a contact,
    /// which makes them a known sender for the automatic gate.
    fn save_news_contact(database: &Database) {
        database
            .save_contact_profile(&crate::models::SaveContactRequest {
                birthday: None,
                keep_in_touch: None,
                id: None,
                display_name: Some("News".into()),
                role: None,
                company: None,
                phone: None,
                location: None,
                bio: None,
                notes: None,
                links: Vec::new(),
                photo_data: None,
                favorite: false,
                addresses: vec!["news@launch.example".into()],
                time_zone: None,
            })
            .unwrap();
    }

    /// A trust verifier that records the network flag of every call,
    /// so tests can prove automatic evaluation stayed offline and
    /// explicit evaluation used the OS defaults.
    struct RecordingTrustVerifier {
        result: crate::smime::trust::TrustResult,
        calls: Arc<Mutex<Vec<bool>>>,
    }

    impl crate::smime::SmimeTrustVerifier for RecordingTrustVerifier {
        fn evaluate(
            &self,
            _leaf_der: &[u8],
            _intermediates_der: &[Vec<u8>],
            _now: SystemTime,
            allow_network: bool,
        ) -> crate::smime::trust::TrustResult {
            self.calls.lock().unwrap().push(allow_network);
            self.result
        }
    }

    fn recording_service(
        database: Arc<Database>,
        resolver: MockResolver,
        result: crate::smime::trust::TrustResult,
        calls: Arc<Mutex<Vec<bool>>>,
    ) -> MailVerificationService {
        MailVerificationService::new(database, Arc::new(resolver))
            .with_smime_trust_verifier(Arc::new(RecordingTrustVerifier { result, calls }))
    }

    #[tokio::test]
    async fn persisted_verdict_survives_key_rotation_without_new_fetches_or_dns() {
        let database = database_with_message("m1", 0, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver.clone());

        let verdict = service
            .ensure_verdicts("m1", &fetch, false)
            .await
            .0
            .expect("first call verifies");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert_eq!(verdict.dmarc.as_deref(), Some("pass"));
        assert_eq!(verdict.signer_domains, vec![DOMAIN.to_string()]);
        let stored = database.stored_verification("m1").unwrap().expect("stored");
        assert_eq!(stored, verdict);
        let trust = database.message_trust("m1").unwrap().expect("trust");
        let authentication = trust.authentication.expect("verdicts");
        assert_eq!(authentication.dkim.as_deref(), Some("pass"));
        assert_eq!(authentication.dmarc.as_deref(), Some("pass"));
        assert!(authentication.dkim_aligned);
        assert_eq!(authentication.spf, None);

        // Key rotation: DNS now says nothing, and the raw source is gone.
        resolver.answer(
            &DnsName::parse(&format!("{SELECTOR}._domainkey.{DOMAIN}")).unwrap(),
            no_records(),
        );
        resolver.answer(
            &DnsName::parse(&format!("_dmarc.{DOMAIN}")).unwrap(),
            no_records(),
        );
        fetch.drop_raw();
        let fetches = fetch.call_count();
        let dns_calls = resolver.call_count();

        let again = service.ensure_verdicts("m1", &fetch, false).await.0;
        assert!(again.is_none(), "a stored verdict wins without fetching");
        assert_eq!(fetch.call_count(), fetches);
        assert_eq!(resolver.call_count(), dns_calls);
        let trust = database.message_trust("m1").unwrap().expect("trust");
        let authentication = trust.authentication.expect("verdicts survive");
        assert_eq!(authentication.dkim.as_deref(), Some("pass"));
        assert_eq!(authentication.dmarc.as_deref(), Some("pass"));
    }

    #[tokio::test]
    async fn transient_dns_failure_is_not_stored_and_is_rechecked() {
        let database = database_with_message("m2", 0, None);
        let resolver = MockResolver::new();
        let key_name = DnsName::parse(&format!("{SELECTOR}._domainkey.{DOMAIN}")).unwrap();
        resolver.error(&key_name, DnsError::Unavailable);
        resolver.answer(&key_name, key_answer());
        resolver.answer(
            &DnsName::parse(&format!("_dmarc.{DOMAIN}")).unwrap(),
            dmarc_answer(),
        );
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver);

        let verdict = service
            .ensure_verdicts("m2", &fetch, false)
            .await
            .0
            .expect("transient verdict returned");
        assert_eq!(verdict.dkim_summary, "neutral");
        assert_eq!(verdict.dkim_neutral_reason.as_deref(), Some("unavailable"));
        assert!(
            database.stored_verification("m2").unwrap().is_none(),
            "transient results stay unstored"
        );

        let verdict = service
            .ensure_verdicts("m2", &fetch, false)
            .await
            .0
            .expect("second call rechecks");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert_eq!(fetch.call_count(), 2);
        assert!(database.stored_verification("m2").unwrap().is_some());
    }

    #[tokio::test]
    async fn gmail_size_gate_skips_oversize_without_fetching() {
        // 4,000,000 decoded bytes estimate to ~5.33 MB raw — over 5 MiB.
        let database = database_with_message("m3", 4_000_000, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver);

        let verdict = service.ensure_verdicts("m3", &fetch, true).await.0;
        assert!(verdict.is_none(), "oversize Gmail mail is not checked");
        assert_eq!(fetch.call_count(), 0);
        assert!(database.stored_verification("m3").unwrap().is_none());
        let trust = database.message_trust("m3").unwrap().expect("trust");
        assert!(trust.authentication.is_none(), "not checked reads neutral");

        // The same message over IMAP has no gate: raw bytes are cached.
        let verdict = service
            .ensure_verdicts("m3", &fetch, false)
            .await
            .0
            .expect("IMAP verifies from cache");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert_eq!(fetch.call_count(), 1);
    }

    #[tokio::test]
    async fn partial_imap_message_skips_automatic_raw_fetch_but_runs_explicit() {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(ACCOUNT).unwrap();
        let partial_raw = RawMessage {
            id: "m-partial".into(),
            thread_id: "t-m-partial".into(),
            label_ids: vec!["INBOX".into()],
            snippet: String::new(),
            internal_date: String::new(),
            smime_unwrapped: false,
            decode_body_charset: false,
            payload: MimePart {
                mime_type: "multipart/mixed".into(),
                filename: String::new(),
                headers: base_headers()
                    .into_iter()
                    .map(|(name, value)| MimeHeader { name, value })
                    .collect(),
                body: MimeBody::default(),
                parts: vec![
                    MimePart {
                        mime_type: "text/plain".into(),
                        filename: String::new(),
                        headers: Vec::new(),
                        body: MimeBody {
                            data: Some(
                                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("hi"),
                            ),
                            attachment_id: None,
                            size: 2,
                        },
                        parts: Vec::new(),
                    },
                    MimePart {
                        mime_type: "application/pdf".into(),
                        filename: "big.pdf".into(),
                        headers: Vec::new(),
                        body: MimeBody {
                            data: None,
                            attachment_id: Some("2".into()),
                            size: 5_000_000,
                        },
                        parts: Vec::new(),
                    },
                ],
            },
        };
        let normalized = crate::mime::normalize(&partial_raw).unwrap();
        database.upsert_thread(ACCOUNT, &[normalized]).unwrap();

        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver);
        database
            .set_signature_verification(SignatureVerification::All)
            .unwrap();

        // Automatic check skips fetching raw bytes for a partial IMAP message.
        let automatic = service
            .ensure_verdicts_automatic("m-partial", &fetch, false)
            .await
            .0;
        assert!(automatic.is_none());
        assert_eq!(fetch.call_count(), 0);

        // Explicit check still fetches and verifies.
        let explicit = service
            .ensure_verdicts("m-partial", &fetch, false)
            .await
            .0
            .expect("explicit check fetches raw");
        assert_eq!(explicit.dkim_summary, "aligned_pass");
        assert_eq!(fetch.call_count(), 1);
    }

    #[tokio::test]
    async fn unavailable_raw_is_not_checked_and_not_stored() {
        let database = database_with_message("m4", 0, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch {
            raw: Mutex::new(None),
            calls: Mutex::new(0),
        };
        let service = service(database.clone(), resolver);
        assert!(service
            .ensure_verdicts("m4", &fetch, false)
            .await
            .0
            .is_none());
        assert!(database.stored_verification("m4").unwrap().is_none());
    }

    fn unsubscribe_headers() -> Vec<(String, String)> {
        let mut headers = base_headers();
        headers.push((
            "List-Unsubscribe".into(),
            "<https://list.example/one>".into(),
        ));
        headers.push((
            "List-Unsubscribe-Post".into(),
            "List-Unsubscribe=One-Click".into(),
        ));
        headers
    }

    #[tokio::test]
    async fn verified_one_click_is_stored_and_preferred() {
        let database = database_with_message("m5", 0, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let raw = sign_message(
            &unsubscribe_headers(),
            "Hello body.\r\n",
            &[
                "from",
                "to",
                "subject",
                "date",
                "list-unsubscribe",
                "list-unsubscribe-post",
            ],
        );
        let fetch = FakeFetch::new(raw);
        let service = service(database.clone(), resolver);

        let verdict = service
            .ensure_verdicts("m5", &fetch, false)
            .await
            .0
            .expect("verifies");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert_eq!(
            verdict.one_click_url.as_deref(),
            Some("https://list.example/one")
        );
        let target = database.begin_unsubscribe("m5").unwrap();
        assert_eq!(target.method, UnsubscribeMethod::OneClick);
        assert_eq!(target.url, "https://list.example/one");
    }

    #[tokio::test]
    async fn one_click_withheld_when_a_second_list_unsubscribe_hides_above_the_signed_one() {
        let database = database_with_message("m6", 0, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        // An unsigned copy above the signed (bottom-most) one.
        let mut headers = vec![(
            "List-Unsubscribe".into(),
            "<https://evil.example/steal>".into(),
        )];
        headers.extend(unsubscribe_headers());
        let raw = sign_message(
            &headers,
            "Hello body.\r\n",
            &[
                "from",
                "to",
                "subject",
                "date",
                "list-unsubscribe",
                "list-unsubscribe-post",
            ],
        );
        let fetch = FakeFetch::new(raw);
        let service = service(database.clone(), resolver);

        let verdict = service
            .ensure_verdicts("m6", &fetch, false)
            .await
            .0
            .expect("verifies");
        assert_eq!(
            verdict.dkim_summary, "aligned_pass",
            "the signature still passes"
        );
        assert_eq!(verdict.one_click_url, None, "but no one-click is stored");
        assert!(database
            .stored_verification("m6")
            .unwrap()
            .expect("stored")
            .one_click_url
            .is_none());
    }

    #[tokio::test]
    async fn uncovered_one_click_keeps_todays_mailto_choice() {
        let metadata = UnsubscribeMetadata {
            mailto_url: Some("mailto:leave@launch.example".into()),
            web_url: None,
            body_url: None,
            list_id: None,
        };
        let database = database_with_message("m7", 0, Some(metadata));
        let resolver = MockResolver::new();
        script_answers(&resolver);
        // Signs List-Unsubscribe but not List-Unsubscribe-Post.
        let raw = sign_message(
            &unsubscribe_headers(),
            "Hello body.\r\n",
            &["from", "to", "subject", "date", "list-unsubscribe"],
        );
        let fetch = FakeFetch::new(raw);
        let service = service(database.clone(), resolver);

        let verdict = service
            .ensure_verdicts("m7", &fetch, false)
            .await
            .0
            .expect("verifies");
        assert_eq!(verdict.one_click_url, None);
        let target = database.begin_unsubscribe("m7").unwrap();
        assert_eq!(target.method, UnsubscribeMethod::Mailto);
        assert_eq!(target.url, "mailto:leave@launch.example");
    }

    const DETACHED_RSA: &[u8] = include_bytes!("../../smime/src/fixtures/detached-rsa.eml");
    const ENVELOPED: &[u8] = include_bytes!("../../smime/src/fixtures/enveloped.eml");

    /// A database holding one message whose stored payload is the
    /// provider parse of `wire` (the shape ingest stores). `body_size`
    /// inflates the root part's recorded size for the Gmail estimate.
    fn database_with_wire_message(id: &str, wire: &[u8], body_size: u64) -> Arc<Database> {
        let database = Arc::new(Database::open_memory());
        let mut payload =
            crate::provider::imap::rfc822::to_raw_message(wire, id, vec!["INBOX".into()]).unwrap();
        payload.payload.body.size = body_size;
        let item = NormalizedMessage {
            id: id.into(),
            thread_id: format!("{id}-thread"),
            subject: "Fixture".into(),
            from: "Alice Example <alice@example.com>".into(),
            to: vec![ACCOUNT.into()],
            cc: Vec::new(),
            cc_bcc: Vec::new(),
            date: "2026-11-01T00:00:00Z".into(),
            body_html: String::new(),
            body_text: "fixture".into(),
            snippet: "fixture".into(),
            labels: vec!["INBOX".into()],
            metadata_json: serde_json::to_string(&payload).unwrap(),
            unsubscribe: None,
            attachments: Vec::new(),
        };
        database.upsert_thread(ACCOUNT, &[item]).unwrap();
        database
    }

    fn smime_service(
        database: Arc<Database>,
        resolver: MockResolver,
        trust: crate::smime::trust::TrustResult,
    ) -> MailVerificationService {
        MailVerificationService::new(database, Arc::new(resolver))
            .with_smime_trust_verifier(Arc::new(crate::smime::trust::MockTrustVerifier::new(trust)))
    }

    #[tokio::test]
    async fn smime_verdict_persisted_once_and_one_fetch_serves_both_checks() {
        use crate::smime::trust::TrustResult;
        // Oversize for the Gmail gate: a DKIM-only fetch would be
        // refused, but the S/MIME fetch is exempt, and that one fetch
        // serves both checks.
        let database = database_with_wire_message("s1", DETACHED_RSA, 9_000_000);
        let service = smime_service(database.clone(), MockResolver::new(), TrustResult::Trusted);
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());

        let (dkim, smime) = service.ensure_verdicts("s1", &fetch, true).await;
        let dkim = dkim.expect("dkim computed from the same fetch");
        assert_eq!(dkim.dkim_summary, "neutral");
        let smime = smime.expect("smime computed");
        assert_eq!(smime.kind, "detachedSigned");
        assert_eq!(smime.status, "trusted");
        assert!(!smime.verified_at.is_empty());
        assert_eq!(fetch.call_count(), 1, "one raw fetch served both checks");

        let stored = database
            .stored_smime_verification("s1")
            .unwrap()
            .expect("smime verdict stored");
        assert_eq!(stored.kind, "detachedSigned");
        assert_eq!(stored.status, "trusted");
        assert!(database.stored_verification("s1").unwrap().is_some());

        let trust = database.message_trust("s1").unwrap().expect("trust");
        let verdict = trust.smime.expect("smime verdict in trust");
        assert_eq!(verdict.status, "trusted");
        assert_eq!(verdict.digest_algorithm.as_deref(), Some("SHA-256"));
        assert_eq!(
            verdict.signature_algorithm.as_deref(),
            Some("RSASSA-PKCS1-v1_5")
        );
        let certificate = verdict.certificate.expect("signer certificate");
        assert!(
            certificate.subject.contains("Alice Example"),
            "{certificate:?}"
        );
        assert_eq!(
            certificate.san_emails,
            vec!["alice@example.com".to_string()]
        );

        // A stored verdict is never recomputed: no second fetch.
        let (dkim, smime) = service.ensure_verdicts("s1", &fetch, true).await;
        assert!(dkim.is_none() && smime.is_none());
        assert_eq!(fetch.call_count(), 1);
    }

    #[tokio::test]
    async fn trust_unavailable_is_returned_but_never_stored() {
        use crate::smime::trust::TrustResult;
        let database = database_with_wire_message("s2", DETACHED_RSA, 0);
        let service = smime_service(
            database.clone(),
            MockResolver::new(),
            TrustResult::Unavailable,
        );
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());

        let (_, smime) = service.ensure_verdicts("s2", &fetch, false).await;
        let smime = smime.expect("transient verdict returned");
        assert_eq!(smime.status, "trustUnavailable");
        assert_eq!(fetch.call_count(), 1);
        assert!(
            database.stored_smime_verification("s2").unwrap().is_none(),
            "transient results stay unstored"
        );
        // The fresh transient verdict wins for this read.
        let trust = database
            .message_trust_with_verdicts("s2", None, Some(&smime))
            .unwrap()
            .expect("trust");
        assert_eq!(
            trust.smime.expect("smime in trust").status,
            "trustUnavailable"
        );

        // Rechecked next time (the DKIM verdict from the same first
        // fetch is stored, so only S/MIME drives the second fetch).
        let (_, smime) = service.ensure_verdicts("s2", &fetch, false).await;
        assert_eq!(smime.expect("rechecked").status, "trustUnavailable");
        assert_eq!(fetch.call_count(), 2);
        assert!(database.stored_smime_verification("s2").unwrap().is_none());
    }

    #[tokio::test]
    async fn encrypted_verdict_is_persisted_without_any_fetch() {
        use crate::smime::trust::TrustResult;
        let database = database_with_wire_message("s3", ENVELOPED, 0);
        // DKIM already checked: nothing in this call needs raw bytes.
        database
            .store_verification(
                "s3",
                &StoredVerification {
                    dkim_summary: "neutral".into(),
                    dkim_neutral_reason: Some("no_signature".into()),
                    dmarc: None,
                    from_domain: Some("alice@example.com".into()),
                    signer_domains: Vec::new(),
                    signatures: "[]".into(),
                    one_click_url: None,
                    verified_at: "2026-11-01T00:00:00Z".into(),
                },
            )
            .unwrap();
        let fetch = FakeFetch {
            raw: Mutex::new(None),
            calls: Mutex::new(0),
        };
        let service = smime_service(database.clone(), MockResolver::new(), TrustResult::Trusted);

        let (dkim, smime) = service.ensure_verdicts("s3", &fetch, false).await;
        assert!(dkim.is_none());
        let smime = smime.expect("encrypted verdict computed without raw bytes");
        assert_eq!(smime.kind, "encrypted");
        assert_eq!(smime.status, "unsupportedEncrypted");
        assert_eq!(fetch.call_count(), 0, "encrypted needs no fetch");
        let stored = database
            .stored_smime_verification("s3")
            .unwrap()
            .expect("encrypted verdict stored");
        assert_eq!(stored.status, "unsupportedEncrypted");

        let trust = database.message_trust("s3").unwrap().expect("trust");
        let verdict = trust.smime.expect("smime in trust");
        assert_eq!(verdict.kind, "encrypted");
        assert_eq!(verdict.status, "unsupportedEncrypted");
        assert!(verdict.certificate.is_none());
    }

    #[test]
    fn message_trust_reports_not_checked_for_signed_payloads_and_none_for_plain() {
        let database = database_with_wire_message("s4", DETACHED_RSA, 0);
        let trust = database.message_trust("s4").unwrap().expect("trust");
        let verdict = trust.smime.expect("signed payload reads smime");
        assert_eq!(verdict.kind, "detachedSigned");
        assert_eq!(verdict.status, "notChecked");
        assert!(verdict.certificate.is_none());
        assert!(verdict.verified_at.is_none());

        let plain = database_with_message("s5", 0, None);
        let trust = plain.message_trust("s5").unwrap().expect("trust");
        assert!(trust.smime.is_none(), "plain mail has no smime verdict");
    }

    #[tokio::test]
    async fn malformed_cms_through_the_service_is_stored_without_panicking() {
        use crate::smime::trust::TrustResult;
        let database = database_with_wire_message("s6", DETACHED_RSA, 0);
        let garbage: Vec<u8> = b"From: Alice Example <alice@example.com>\r\n\
Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=\"b\"\r\n\r\n\
--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n\
--b\r\nContent-Type: application/pkcs7-signature\r\nContent-Transfer-Encoding: base64\r\n\r\nAAAA\r\n--b--\r\n"
            .to_vec();
        let fetch = FakeFetch::new(garbage);
        let service = smime_service(database.clone(), MockResolver::new(), TrustResult::Trusted);

        let (_, smime) = service.ensure_verdicts("s6", &fetch, false).await;
        let smime = smime.expect("malformed verdict computed");
        assert_eq!(smime.kind, "detachedSigned");
        assert_eq!(smime.status, "malformed");
        assert_eq!(
            database
                .stored_smime_verification("s6")
                .unwrap()
                .expect("stored")
                .status,
            "malformed"
        );
    }

    #[tokio::test]
    async fn trusted_smime_signer_certificate_is_harvested() {
        use crate::smime::trust::TrustResult;
        let database = database_with_wire_message("h1", DETACHED_RSA, 0);
        let service = smime_service(database.clone(), MockResolver::new(), TrustResult::Trusted);
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());

        let (_, smime) = service.ensure_verdicts("h1", &fetch, false).await;
        assert_eq!(smime.expect("computed").status, "trusted");

        let harvested = database
            .smime_certificates_for(ACCOUNT, "alice@example.com")
            .unwrap();
        assert_eq!(harvested.len(), 1, "the trusted signer was harvested");
        let certificate = &harvested[0];
        assert_eq!(certificate.account_id, ACCOUNT);
        assert_eq!(certificate.email, "alice@example.com");
        assert_eq!(certificate.source_message_id.as_deref(), Some("h1"));
        assert!(!certificate.certificate_der.is_empty());
        assert_eq!(certificate.sha256_fingerprint.len(), 64);
        assert!(
            certificate.subject.contains("Alice Example"),
            "{}",
            certificate.subject
        );
        assert_eq!(certificate.first_seen_at, certificate.last_seen_at);
    }

    #[tokio::test]
    async fn second_trusted_message_upserts_the_same_certificate() {
        use crate::smime::trust::TrustResult;
        let database = database_with_wire_message("h1", DETACHED_RSA, 0);
        database
            .upsert_thread(
                ACCOUNT,
                &[NormalizedMessage {
                    id: "h2".into(),
                    thread_id: "h2-thread".into(),
                    subject: "Fixture".into(),
                    from: "Alice Example <alice@example.com>".into(),
                    to: vec![ACCOUNT.into()],
                    cc: Vec::new(),
                    cc_bcc: Vec::new(),
                    date: "2026-11-01T00:00:00Z".into(),
                    body_html: String::new(),
                    body_text: "fixture".into(),
                    snippet: "fixture".into(),
                    labels: vec!["INBOX".into()],
                    metadata_json: database
                        .message_metadata("h1")
                        .unwrap()
                        .expect("h1 payload"),
                    unsubscribe: None,
                    attachments: Vec::new(),
                }],
            )
            .unwrap();
        let service = smime_service(database.clone(), MockResolver::new(), TrustResult::Trusted);
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());

        for id in ["h1", "h2"] {
            let (_, smime) = service.ensure_verdicts(id, &fetch, false).await;
            assert_eq!(smime.expect("computed").status, "trusted", "{id}");
        }

        let harvested = database
            .smime_certificates_for(ACCOUNT, "alice@example.com")
            .unwrap();
        assert_eq!(harvested.len(), 1, "one row per certificate");
        assert_eq!(
            harvested[0].source_message_id.as_deref(),
            Some("h2"),
            "the newest source message wins"
        );
    }

    #[tokio::test]
    async fn only_trusted_signers_harvest() {
        use crate::smime::trust::TrustResult;
        for (label, trust, status) in [
            ("untrusted", TrustResult::UntrustedIssuer, "untrustedIssuer"),
            ("expired", TrustResult::Expired, "expired"),
            ("unavailable", TrustResult::Unavailable, "trustUnavailable"),
        ] {
            let id = format!("h-{label}");
            let database = database_with_wire_message(&id, DETACHED_RSA, 0);
            let service = smime_service(database.clone(), MockResolver::new(), trust);
            let fetch = FakeFetch::new(DETACHED_RSA.to_vec());

            let (_, smime) = service.ensure_verdicts(&id, &fetch, false).await;
            assert_eq!(smime.expect("computed").status, status, "{label}");
            assert!(
                database
                    .smime_certificates_for(ACCOUNT, "alice@example.com")
                    .unwrap()
                    .is_empty(),
                "{label} must not harvest"
            );
        }

        // A tampered signed body fails the signature: no harvest either.
        let mut tampered = DETACHED_RSA.to_vec();
        let needle = b"Hello from the signed fixture.";
        let at = tampered
            .windows(needle.len())
            .position(|window| window == needle)
            .expect("fixture body");
        tampered[at] = b'X';
        let database = database_with_wire_message("h-invalid", DETACHED_RSA, 0);
        let service = smime_service(database.clone(), MockResolver::new(), TrustResult::Trusted);
        let fetch = FakeFetch::new(tampered);

        let (_, smime) = service.ensure_verdicts("h-invalid", &fetch, false).await;
        assert_eq!(smime.expect("computed").status, "invalidSignature");
        assert!(
            database
                .smime_certificates_for(ACCOUNT, "alice@example.com")
                .unwrap()
                .is_empty(),
            "invalid signature must not harvest"
        );
    }

    #[tokio::test]
    async fn automatic_manual_setting_looks_up_nothing_until_explicitly_asked() {
        let database = database_with_message("a-manual", 0, None);
        database
            .set_signature_verification(SignatureVerification::Manual)
            .unwrap();
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver.clone());

        let (dkim, smime) = service
            .ensure_verdicts_automatic("a-manual", &fetch, false)
            .await;
        assert!(dkim.is_none() && smime.is_none(), "manual skips the check");
        assert_eq!(resolver.call_count(), 0, "manual performs no DNS lookups");
        assert_eq!(fetch.call_count(), 0, "manual does not even fetch raw mail");
        assert!(database.stored_verification("a-manual").unwrap().is_none());
        let trust = database.message_trust("a-manual").unwrap().expect("trust");
        assert!(
            trust.authentication.is_none(),
            "skipped reads as not checked"
        );

        // The explicit check (the button, unsubscribe) runs in full.
        let verdict = service
            .ensure_verdicts("a-manual", &fetch, false)
            .await
            .0
            .expect("explicit check verifies");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert!(resolver.call_count() > 0);
        assert!(database.stored_verification("a-manual").unwrap().is_some());
    }

    #[tokio::test]
    async fn automatic_known_setting_skips_unknown_senders_by_default() {
        // No setting stored: the default is `known`.
        let database = database_with_message("a-unknown", 0, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver.clone());

        let (dkim, _) = service
            .ensure_verdicts_automatic("a-unknown", &fetch, false)
            .await;
        assert!(dkim.is_none(), "an unknown sender is not auto-checked");
        assert_eq!(resolver.call_count(), 0, "no lookups for unknown senders");
        assert_eq!(fetch.call_count(), 0);
        assert!(database.stored_verification("a-unknown").unwrap().is_none());
        let trust = database.message_trust("a-unknown").unwrap().expect("trust");
        assert!(
            trust.authentication.is_none(),
            "skipped reads as not checked"
        );
    }

    #[tokio::test]
    async fn automatic_known_setting_checks_known_senders_aligned_signatures() {
        let database = database_with_message("a-known", 0, None);
        save_news_contact(&database);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver);

        let verdict = service
            .ensure_verdicts_automatic("a-known", &fetch, false)
            .await
            .0
            .expect("known sender is auto-checked");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert_eq!(verdict.dmarc.as_deref(), Some("pass"));
        assert!(database.stored_verification("a-known").unwrap().is_some());
    }

    #[tokio::test]
    async fn automatic_known_setting_never_queries_unaligned_signatures() {
        // A spoofed known address signed by an unrelated domain: the
        // alignment gate must stop every lookup.
        let database = database_with_message("a-spoofed", 0, None);
        save_news_contact(&database);
        let resolver = MockResolver::new();
        resolver.answer(
            &DnsName::parse(&format!("{SELECTOR}._domainkey.other.example")).unwrap(),
            key_answer(),
        );
        resolver.answer(
            &DnsName::parse(&format!("_dmarc.{DOMAIN}")).unwrap(),
            dmarc_answer(),
        );
        let raw = sign_message_at(
            &base_headers(),
            "Hello body.\r\n",
            &["from", "to", "subject", "date"],
            "other.example",
        );
        let fetch = FakeFetch::new(raw);
        let service = service(database.clone(), resolver.clone());

        let (dkim, _) = service
            .ensure_verdicts_automatic("a-spoofed", &fetch, false)
            .await;
        assert!(dkim.is_none(), "unaligned-only mail is not auto-checked");
        assert_eq!(
            resolver.call_count(),
            0,
            "no DNS lookup was directed elsewhere"
        );
        assert!(database.stored_verification("a-spoofed").unwrap().is_none());

        // Explicitly asked, the same message verifies as an
        // unaligned (third-party) pass.
        let verdict = service
            .ensure_verdicts("a-spoofed", &fetch, false)
            .await
            .0
            .expect("explicit check verifies");
        assert_eq!(verdict.dkim_summary, "unaligned_pass");
        assert!(database.stored_verification("a-spoofed").unwrap().is_some());
    }

    #[tokio::test]
    async fn automatic_all_setting_checks_unknown_senders() {
        let database = database_with_message("a-all", 0, None);
        database
            .set_signature_verification(SignatureVerification::All)
            .unwrap();
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver);

        let verdict = service
            .ensure_verdicts_automatic("a-all", &fetch, false)
            .await
            .0
            .expect("everyone is auto-checked");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
        assert!(database.stored_verification("a-all").unwrap().is_some());
    }

    #[tokio::test]
    async fn automatic_smime_is_offline_and_only_trusted_persists() {
        use crate::smime::trust::TrustResult;

        // Automatic, manual setting: S/MIME still evaluates, but
        // offline, and an untrusted result stays transient.
        let database = database_with_wire_message("a-smime", DETACHED_RSA, 0);
        database
            .set_signature_verification(SignatureVerification::Manual)
            .unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let service = recording_service(
            database.clone(),
            MockResolver::new(),
            TrustResult::UntrustedIssuer,
            calls.clone(),
        );
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());

        let (dkim, smime) = service
            .ensure_verdicts_automatic("a-smime", &fetch, false)
            .await;
        assert_eq!(smime.expect("transient verdict").status, "untrustedIssuer");
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            [false],
            "automatic chain evaluation used no network"
        );
        assert!(
            database
                .stored_smime_verification("a-smime")
                .unwrap()
                .is_none(),
            "a non-Trusted offline result is not persisted"
        );
        // DKIM also ran from the same fetch under manual? No: manual
        // skips DKIM lookups, and this unsigned fixture stores none.
        assert!(dkim.is_none());

        // Automatic Trusted offline persists.
        let database = database_with_wire_message("a-smime-ok", DETACHED_RSA, 0);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let service = recording_service(
            database.clone(),
            MockResolver::new(),
            TrustResult::Trusted,
            calls.clone(),
        );
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());
        let (_, smime) = service
            .ensure_verdicts_automatic("a-smime-ok", &fetch, false)
            .await;
        assert_eq!(smime.expect("computed").status, "trusted");
        assert_eq!(calls.lock().unwrap().as_slice(), [false]);
        assert!(database
            .stored_smime_verification("a-smime-ok")
            .unwrap()
            .is_some());

        // Explicit evaluation uses the OS defaults (network allowed)
        // and persists the untrusted outcome.
        let database = database_with_wire_message("a-smime-explicit", DETACHED_RSA, 0);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let service = recording_service(
            database.clone(),
            MockResolver::new(),
            TrustResult::UntrustedIssuer,
            calls.clone(),
        );
        let fetch = FakeFetch::new(DETACHED_RSA.to_vec());
        let (_, smime) = service
            .ensure_verdicts("a-smime-explicit", &fetch, false)
            .await;
        assert_eq!(smime.expect("computed").status, "untrustedIssuer");
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            [true],
            "explicit chain evaluation may use the network"
        );
        assert!(database
            .stored_smime_verification("a-smime-explicit")
            .unwrap()
            .is_some());
    }
}
