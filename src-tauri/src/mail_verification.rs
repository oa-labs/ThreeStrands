//! Client-side DKIM verification service (Mail Verification Stage 2c).
//!
//! Verdicts are computed only when a caller needs one — the Trust section
//! or a one-click unsubscribe — never in a background sweep and never at
//! sync time. A final verdict is persisted once in `message_verification`
//! and never re-queried, so later DNS key rotation cannot invalidate
//! already-verified mail. Gmail raw fetches are gated at 5 MB of estimated
//! raw size; IMAP verifies from its body cache with no extra traffic.
//! Raw bytes are never stored. Nothing here logs a message id together
//! with a domain, selector, or DNS name above debug level.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use chrono::Utc;

use crate::db::{Database, StoredSignature, StoredVerification};
use crate::dkim::{
    verify_dkim, DmarcOutcome, NeutralReason, SignatureOutcome, SigningAlgorithm,
    VerificationOutcome, VerificationSummary,
};
use crate::dns::{CachingResolver, SharedTxtResolver};
use crate::mime::{MimePart, RawMessage};
use crate::provider::MailFetch;
use crate::{run_database_task, AppState};

/// Gmail messages estimated larger than this are reported "not checked"
/// instead of paying a `format=raw` fetch (which re-downloads attachments
/// the synced payload leaves out).
const GMAIL_RAW_SIZE_LIMIT: u64 = 5 * 1024 * 1024;

pub(crate) struct MailVerificationService {
    database: Arc<Database>,
    resolver: SharedTxtResolver,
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
            guards: Mutex::new(HashMap::new()),
        }
    }

    /// Returns the verdict computed by this call — persisted when it is
    /// final, transient when DNS was unavailable — or `None` when a
    /// stored verdict already exists, the Gmail size gate refused the
    /// fetch, or the raw bytes could not be read ("not checked").
    pub async fn ensure_dkim_verdict(
        &self,
        message_id: &str,
        fetch: &dyn MailFetch,
        gmail_size_gate: bool,
    ) -> Option<StoredVerification> {
        let guard = self.guard_for(message_id);
        let _permit = guard.lock().await;
        if self.stored(message_id).await.is_some() {
            return None;
        }
        if gmail_size_gate && self.over_gmail_size_gate(message_id).await {
            log::debug!("dkim verification skipped: message too large to fetch raw");
            return None;
        }
        let raw = match fetch.raw_message(message_id).await {
            Ok(raw) => raw,
            Err(_) => {
                log::debug!("dkim verification skipped: raw message unavailable");
                return None;
            }
        };
        let outcome = verify_dkim(&raw, SystemTime::now(), &*self.resolver).await;
        let one_click_url = if outcome.unsubscribe_one_click_covered {
            verified_one_click_url(&raw, message_id)
        } else {
            None
        };
        let verdict = to_stored_verification(&outcome, one_click_url);
        if !is_transient(&outcome) && self.store(message_id, &verdict).await.is_err() {
            log::debug!("dkim verdict computed but could not be stored");
        }
        Some(verdict)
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

    /// The Gmail gate: estimate the raw size from the stored
    /// `format=full` payload (every part's `body.size` at base64's 4/3,
    /// plus header bytes). No stored payload means no estimate and no
    /// gate — the fetch itself is capped by the provider.
    async fn over_gmail_size_gate(&self, message_id: &str) -> bool {
        let Some(part) = self.stored_payload(message_id).await else {
            return false;
        };
        estimated_raw_size(&part) > GMAIL_RAW_SIZE_LIMIT
    }

    async fn stored_payload(&self, message_id: &str) -> Option<MimePart> {
        let database = self.database.clone();
        let message_id = message_id.to_string();
        let json = run_database_task(move || database.message_metadata(&message_id))
            .await
            .ok()
            .flatten()?;
        serde_json::from_str::<RawMessage>(&json)
            .ok()
            .map(|message| message.payload)
    }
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

/// Best-effort verification for the two triggers that need a verdict (the
/// Trust section and one-click unsubscribe): resolves the message's
/// account and provider, then runs the service. Any failure — unknown
/// message, disconnected account, provider error — means "not checked"
/// and yields `None`.
pub(crate) async fn ensure_for_message(
    state: &AppState,
    message_id: &str,
) -> Option<StoredVerification> {
    let (fetch, gmail_size_gate) = fetch_for_message(state, message_id).await?;
    state
        .mail_verification
        .ensure_dkim_verdict(message_id, fetch.as_ref(), gmail_size_gate)
        .await
}

async fn fetch_for_message(
    state: &AppState,
    message_id: &str,
) -> Option<(Arc<dyn MailFetch>, bool)> {
    let database = state.database.clone();
    let message_id = message_id.to_string();
    let account_id = run_database_task(move || database.message_account(&message_id))
        .await
        .ok()?;
    // Clone the account's auth and release the registry lock before
    // building the provider, which reads the database: that runs on the
    // database pool like `Correspondence::provider_for`, never on the async
    // runtime while other commands wait for the lock.
    let auth = state
        .accounts
        .lock()
        .await
        .get(&account_id)
        .map(|connected| connected.auth.clone())?;
    let gmail_size_gate = auth.mail_provider() == crate::models::MailProviderKind::Gmail;
    let database = state.database.clone();
    let provider =
        run_database_task(move || auth.provider(&database).map_err(|error| error.to_string()))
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
        assert!(body.ends_with("\r\n") && !body.ends_with("\r\n\r\n"));
        let bh = B64.encode(Sha256::digest(body.as_bytes()));
        let tags = format!(
            "v=1; a=ed25519-sha256; c=simple/simple; d={DOMAIN}; s={SELECTOR}; h={}; bh={bh}; b=",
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

    #[tokio::test]
    async fn persisted_verdict_survives_key_rotation_without_new_fetches_or_dns() {
        let database = database_with_message("m1", 0, None);
        let resolver = MockResolver::new();
        script_answers(&resolver);
        let fetch = FakeFetch::new(signed_message());
        let service = service(database.clone(), resolver.clone());

        let verdict = service
            .ensure_dkim_verdict("m1", &fetch, false)
            .await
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

        let again = service.ensure_dkim_verdict("m1", &fetch, false).await;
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
            .ensure_dkim_verdict("m2", &fetch, false)
            .await
            .expect("transient verdict returned");
        assert_eq!(verdict.dkim_summary, "neutral");
        assert_eq!(verdict.dkim_neutral_reason.as_deref(), Some("unavailable"));
        assert!(
            database.stored_verification("m2").unwrap().is_none(),
            "transient results stay unstored"
        );

        let verdict = service
            .ensure_dkim_verdict("m2", &fetch, false)
            .await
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

        let verdict = service.ensure_dkim_verdict("m3", &fetch, true).await;
        assert!(verdict.is_none(), "oversize Gmail mail is not checked");
        assert_eq!(fetch.call_count(), 0);
        assert!(database.stored_verification("m3").unwrap().is_none());
        let trust = database.message_trust("m3").unwrap().expect("trust");
        assert!(trust.authentication.is_none(), "not checked reads neutral");

        // The same message over IMAP has no gate: raw bytes are cached.
        let verdict = service
            .ensure_dkim_verdict("m3", &fetch, false)
            .await
            .expect("IMAP verifies from cache");
        assert_eq!(verdict.dkim_summary, "aligned_pass");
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
            .ensure_dkim_verdict("m4", &fetch, false)
            .await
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
            .ensure_dkim_verdict("m5", &fetch, false)
            .await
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
            .ensure_dkim_verdict("m6", &fetch, false)
            .await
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
            .ensure_dkim_verdict("m7", &fetch, false)
            .await
            .expect("verifies");
        assert_eq!(verdict.one_click_url, None);
        let target = database.begin_unsubscribe("m7").unwrap();
        assert_eq!(target.method, UnsubscribeMethod::Mailto);
        assert_eq!(target.url, "mailto:leave@launch.example");
    }
}
