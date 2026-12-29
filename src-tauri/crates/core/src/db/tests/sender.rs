use super::{
    SmimeCertificateRecord, StoredSmimeCertificate, StoredSmimeSigner, StoredSmimeVerification,
    StoredVerification,
};
use crate::db::test_support::{database, message};
use crate::mime::{MimeHeader, MimePart, NormalizedMessage, RawMessage};

const ACCOUNT: &str = "you@example.com";

/// The local id of a conversation stored under `ACCOUNT`.
fn local(thread: &str) -> String {
    format!("{ACCOUNT}:{thread}")
}

fn from(id: &str, thread: &str, date: &str, sender: &str, labels: &[&str]) -> NormalizedMessage {
    let mut item = message(id, thread, date, "body");
    item.from = sender.into();
    item.to = vec![ACCOUNT.into()];
    item.labels = labels.iter().map(|label| (*label).into()).collect();
    item
}

#[test]
fn sender_history_counts_automated_mail_the_contact_index_leaves_out() {
    let database = database();
    let mut newest = from(
        "n3",
        "news-3",
        "2026-10-07T09:00:00Z",
        "Launch News <News@Launch.example>",
        &["INBOX", "UNREAD"],
    );
    // Bulk mail: the contact index skips it, the sender history must not.
    newest.unsubscribe = Some(crate::mime::UnsubscribeMetadata {
        mailto_url: Some("mailto:leave@launch.example".into()),
        web_url: None,
        body_url: None,
        list_id: None,
    });
    database.upsert_thread(ACCOUNT, &[newest]).unwrap();
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "n2",
                "news-2",
                "2026-09-30T09:00:00Z",
                "news@launch.example",
                &["INBOX"],
            )],
        )
        .unwrap();
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "n1",
                "news-1",
                "2026-09-23T09:00:00Z",
                "\"Launch\" <news@launch.example>",
                &[],
            )],
        )
        .unwrap();
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "n0",
                "news-0",
                "2026-09-16T09:00:00Z",
                "news@launch.example",
                &["TRASH"],
            )],
        )
        .unwrap();
    // A look-alike address that merely contains the sender's.
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "x",
                "other",
                "2026-10-08T09:00:00Z",
                "breaking-news@launch.example",
                &["INBOX"],
            )],
        )
        .unwrap();
    // The same sender in another account stays out.
    database
        .upsert_thread(
            "work@example.org",
            &[from(
                "w",
                "work",
                "2026-10-09T09:00:00Z",
                "news@launch.example",
                &["INBOX"],
            )],
        )
        .unwrap();

    let history = database
        .sender_history(ACCOUNT, " News@Launch.example ", 10)
        .unwrap();
    assert_eq!(history.received_count, 4);
    assert_eq!(history.read_count, 3);
    assert_eq!(history.first_at.as_deref(), Some("2026-09-16T09:00:00Z"));
    assert_eq!(
        history.recent_received_at.first().map(String::as_str),
        Some("2026-10-07T09:00:00Z")
    );
    assert_eq!(
        history.inbox_thread_ids,
        vec![local("news-3"), local("news-2")]
    );
    assert_eq!(
        history
            .threads
            .iter()
            .map(|item| item.thread_id.clone())
            .collect::<Vec<_>>(),
        vec![local("news-3"), local("news-2"), local("news-1")],
        "trashed conversations are not listed",
    );
    assert_eq!(history.last_sent_at, None);
}

#[test]
fn sender_history_reports_the_users_latest_message_and_lists_each_conversation_once() {
    let database = database();
    let person = "Ana Ruiz <ana@studio.example>";
    database
        .upsert_thread(
            ACCOUNT,
            &[
                from("a1", "chat", "2026-08-01T10:00:00Z", person, &["INBOX"]),
                from("a2", "chat", "2026-08-03T10:00:00Z", person, &["INBOX"]),
            ],
        )
        .unwrap();
    let mut reply = message("r1", "chat-reply", "2026-08-02T10:00:00Z", "Thanks");
    reply.from = ACCOUNT.into();
    reply.to = vec![person.into()];
    database.upsert_thread(ACCOUNT, &[reply]).unwrap();

    let history = database
        .sender_history(ACCOUNT, "ana@studio.example", 1)
        .unwrap();
    assert_eq!(history.received_count, 2);
    assert_eq!(history.threads.len(), 1);
    assert_eq!(history.threads[0].thread_id, local("chat"));
    assert_eq!(history.threads[0].sent_at, "2026-08-03T10:00:00Z");
    assert_eq!(history.inbox_thread_ids, vec![local("chat")]);
    assert_eq!(
        history.last_sent_at.as_deref(),
        Some("2026-08-02T10:00:00Z")
    );
}

#[test]
fn sender_history_of_an_unknown_or_malformed_address_is_empty() {
    let database = database();
    for email in ["nobody@nowhere.example", "", "not-an-address"] {
        let history = database.sender_history(ACCOUNT, email, 10).unwrap();
        assert_eq!(history.received_count, 0);
        assert!(history.threads.is_empty());
        assert!(history.inbox_thread_ids.is_empty());
    }
}

#[test]
fn message_trust_reports_sender_details_but_does_not_attest_stored_headers() {
    let database = database();
    let raw = RawMessage {
        id: "signed".into(),
        thread_id: "signed-thread".into(),
        label_ids: vec!["INBOX".into()],
        snippet: String::new(),
        internal_date: String::new(),
        payload: MimePart {
            headers: vec![
                MimeHeader { name: "Authentication-Results".into(), value: "mx.example; dkim=pass header.d=launch.example; spf=pass smtp.mailfrom=bounce@launch.example; dmarc=pass header.from=launch.example".into() },
                MimeHeader { name: "From".into(), value: "news@launch.example".into() },
                MimeHeader { name: "Reply-To".into(), value: "desk@elsewhere.example".into() },
            ],
            ..MimePart::default()
        },
        smime_unwrapped: false,
        decode_body_charset: false,
    };
    let mut signed = from(
        "signed",
        "signed-thread",
        "2026-10-01T00:00:00Z",
        "news@launch.example",
        &["INBOX"],
    );
    signed.metadata_json = serde_json::to_string(&raw).unwrap();
    // The fixture default stores `{}`, which is not a provider payload.
    let bare = from(
        "bare",
        "bare-thread",
        "2026-10-01T00:00:00Z",
        "news@launch.example",
        &["INBOX"],
    );
    database.upsert_thread(ACCOUNT, &[signed]).unwrap();
    database.upsert_thread(ACCOUNT, &[bare]).unwrap();

    let trust = database.message_trust("signed").unwrap().unwrap();
    assert_eq!(trust.from_domain, "launch.example");
    assert!(trust.authentication.is_none());
    assert_eq!(trust.reply_to.as_deref(), Some("desk@elsewhere.example"));

    assert!(database.message_trust("bare").unwrap().is_none());
    assert!(database.message_trust("missing").unwrap().is_none());
}

fn delivery_message(id: &str, sender: &str, reply_to: &str, dmarc: &str) -> NormalizedMessage {
    let domain = sender.rsplit_once('@').unwrap().1;
    let raw = RawMessage {
        id: id.into(), thread_id: id.into(), label_ids: vec![], snippet: String::new(), internal_date: String::new(),
        payload: MimePart { headers: vec![
            MimeHeader { name: "From".into(), value: sender.into() },
            MimeHeader { name: "Reply-To".into(), value: reply_to.into() },
            MimeHeader { name: "Authentication-Results".into(), value: format!("mx.example; dmarc={dmarc} header.from={domain}; dkim=pass header.d={domain}") },
        ], ..MimePart::default() },
        smime_unwrapped: false,
        decode_body_charset: false,
    };
    let mut item = from(id, id, "2026-10-01T00:00:00Z", sender, &["INBOX"]);
    item.metadata_json = serde_json::to_string(&raw).unwrap();
    item
}

#[test]
fn sender_feedback_is_explicit_scoped_to_exact_requester_and_account_and_reversible() {
    let database = database();
    let sender = "requests@signing.example";
    let requester = "ana@partner.example";
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message("original", sender, requester, "pass")],
        )
        .unwrap();
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message("next", sender, requester, "pass")],
        )
        .unwrap();
    assert!(database
        .sender_familiarity("original", sender, "")
        .unwrap()
        .delivery_patterns
        .is_empty());

    database
        .confirm_sender_delivery(
            "original",
            &[
                "https://signing.example".into(),
                "https://help.example".into(),
                "https://signing.example/".into(),
            ],
        )
        .unwrap();
    database
        .confirm_sender_delivery(
            "original",
            &[
                "https://help.example".into(),
                "https://signing.example".into(),
            ],
        )
        .unwrap();
    let patterns = database
        .sender_familiarity("next", sender, "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(
        patterns.len(),
        1,
        "duplicate confirmations must be idempotent"
    );
    let pattern = &patterns[0];
    assert_eq!(pattern.sender_email, sender);
    assert_eq!(pattern.reply_to.as_deref(), Some(requester));
    assert_eq!(
        pattern.link_origins,
        ["https://help.example", "https://signing.example"]
    );
    assert!(!pattern.authenticated);
    assert_eq!(pattern.source_message_id, "original");

    // Same Reply-To, different delivery service: return the prior evidence
    // so the UI can call out a changed pattern, never copy trust to it.
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "changed",
                "requests@new-service.example",
                requester,
                "pass",
            )],
        )
        .unwrap();
    assert_eq!(
        database
            .sender_familiarity("changed", "requests@new-service.example", "")
            .unwrap()
            .delivery_patterns
            .len(),
        1
    );
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "another-person",
                sender,
                "bob@partner.example",
                "pass",
            )],
        )
        .unwrap();
    assert!(database
        .sender_familiarity("another-person", sender, "")
        .unwrap()
        .delivery_patterns
        .is_empty());
    database
        .upsert_thread(
            "other@example.com",
            &[delivery_message("other-account", sender, requester, "pass")],
        )
        .unwrap();
    assert!(database
        .sender_familiarity("other-account", sender, "")
        .unwrap()
        .delivery_patterns
        .is_empty());
    database.forget_sender_delivery(&pattern.id).unwrap();
    database.forget_sender_delivery(&pattern.id).unwrap();
    assert!(database
        .sender_familiarity("next", sender, "")
        .unwrap()
        .delivery_patterns
        .is_empty());
}

#[test]
fn sender_feedback_survives_reopening_and_cached_source_removal() {
    let temp = crate::db::test_support::TempDbPath::new();
    {
        let database = crate::db::Database::open(&temp.path).unwrap();
        database
            .upsert_thread(
                ACCOUNT,
                &[delivery_message(
                    "confirmed",
                    "notifications@portal.example",
                    "person@customer.example",
                    "pass",
                )],
            )
            .unwrap();
        database
            .confirm_sender_delivery("confirmed", &["https://portal.example".into()])
            .unwrap();
        database
            .connection()
            .unwrap()
            .execute("DELETE FROM threads WHERE id = ?1", [local("confirmed")])
            .unwrap();
    }
    let database = crate::db::Database::open(&temp.path).unwrap();
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "future",
                "notifications@portal.example",
                "person@customer.example",
                "pass",
            )],
        )
        .unwrap();
    let patterns = database
        .sender_familiarity("future", "notifications@portal.example", "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].source_message_id, "confirmed");
}

#[test]
fn sender_feedback_without_authentication_never_teaches_a_reusable_pattern() {
    let database = database();
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "unverified",
                "requests@service.example",
                "ana@partner.example",
                "fail",
            )],
        )
        .unwrap();
    database.confirm_sender_delivery("unverified", &[]).unwrap();
    let patterns = database
        .sender_familiarity("unverified", "requests@service.example", "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(patterns.len(), 1);
    assert!(!patterns[0].authenticated);
}

#[test]
fn unverified_reconfirmation_does_not_extend_a_legacy_authenticated_record() {
    let database = database();
    let (sender, requester) = ("requests@service.example", "ana@partner.example");
    for (id, dmarc) in [("first", "pass"), ("again", "pass"), ("spoofed", "fail")] {
        database
            .upsert_thread(ACCOUNT, &[delivery_message(id, sender, requester, dmarc)])
            .unwrap();
    }
    let stored = |database: &crate::db::Database| {
        let patterns = database
            .sender_familiarity("first", sender, "")
            .unwrap()
            .delivery_patterns;
        assert_eq!(patterns.len(), 1);
        patterns.into_iter().next().unwrap()
    };
    let origins = ["https://service.example".to_string()];
    database.confirm_sender_delivery("first", &origins).unwrap();
    database
        .connection()
        .unwrap()
        .execute(
            "UPDATE sender_delivery_patterns SET authenticated=1, confirmed_at='2020-01-01T00:00:00+00:00'",
            [],
        )
        .unwrap();

    database
        .confirm_sender_delivery("spoofed", &origins)
        .unwrap();
    let unchanged = stored(&database);
    assert!(unchanged.authenticated);
    assert_eq!(unchanged.source_message_id, "first");
    assert!(unchanged.confirmed_at.starts_with("2020-01-01"));

    database.confirm_sender_delivery("again", &origins).unwrap();
    let later = database
        .sender_familiarity("again", sender, "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(later.len(), 2);
    let message_only = later
        .iter()
        .find(|pattern| pattern.source_message_id == "again")
        .unwrap();
    assert!(!message_only.authenticated);
    let reusable = later.iter().find(|pattern| pattern.authenticated).unwrap();
    assert_eq!(reusable.source_message_id, "first");
    assert!(reusable.confirmed_at.starts_with("2020-01-01"));
    let synced = database.list_sender_confirmations().unwrap();
    assert_eq!(synced.len(), 1);
    assert_eq!(synced[0].id, reusable.id);

    database.forget_sender_delivery(&message_only.id).unwrap();
    let after_forget = database
        .sender_familiarity("again", sender, "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(after_forget.len(), 1);
    assert_eq!(after_forget[0].id, reusable.id);
}

fn stored_verdict(summary: &str, dmarc: Option<&str>, signers: &[&str]) -> StoredVerification {
    StoredVerification {
        dkim_summary: summary.into(),
        dkim_neutral_reason: None,
        dmarc: dmarc.map(Into::into),
        from_domain: None,
        signer_domains: signers.iter().map(|signer| signer.to_string()).collect(),
        signatures: "[]".into(),
        one_click_url: None,
        verified_at: "2026-10-01T00:00:00Z".into(),
    }
}

fn confirmation_is_authenticated(verdict: StoredVerification) -> bool {
    confirmation_is_authenticated_with(Some(verdict), None)
}

fn confirmation_is_authenticated_with(
    verdict: Option<StoredVerification>,
    smime: Option<StoredSmimeVerification>,
) -> bool {
    let database = database();
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "stored-message",
                "requests@signing.example",
                "ana@partner.example",
                "pass",
            )],
        )
        .unwrap();
    if let Some(verdict) = verdict {
        database
            .store_verification("stored-message", &verdict)
            .unwrap();
    }
    if let Some(smime) = smime {
        database
            .store_smime_verification("stored-message", &smime)
            .unwrap();
    }
    database
        .confirm_sender_delivery("stored-message", &["https://signing.example".into()])
        .unwrap();
    let patterns = database
        .sender_familiarity("stored-message", "requests@signing.example", "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(patterns.len(), 1);
    patterns[0].authenticated
}

#[test]
fn sender_feedback_teaches_only_from_a_stored_aligned_dkim_dmarc_pass() {
    assert!(confirmation_is_authenticated(stored_verdict(
        "aligned_pass",
        Some("pass"),
        &["signing.example"],
    )));
    // An unaligned pass is real evidence of a signer, but only a DMARC
    // pass teaches reusable delivery patterns.
    assert!(!confirmation_is_authenticated(stored_verdict(
        "unaligned_pass",
        None,
        &["mailer.example"],
    )));
}

fn stored_smime(status: &str) -> StoredSmimeVerification {
    StoredSmimeVerification {
        kind: "detachedSigned".into(),
        status: status.into(),
        signers: "[]".into(),
        verified_at: "2026-10-01T00:00:00Z".into(),
    }
}

#[test]
fn sender_feedback_also_teaches_from_a_trusted_smime_signature() {
    // A trusted S/MIME signature authenticates the From address like a
    // DMARC pass, even without any DKIM verdict.
    assert!(confirmation_is_authenticated_with(
        None,
        Some(stored_smime("trusted"))
    ));
    assert!(confirmation_is_authenticated_with(
        Some(stored_verdict("unaligned_pass", None, &["mailer.example"])),
        Some(stored_smime("trusted")),
    ));
    // Any other S/MIME status teaches nothing on its own.
    for status in [
        "expired",
        "untrustedIssuer",
        "emailMismatch",
        "invalidSignature",
    ] {
        assert!(
            !confirmation_is_authenticated_with(None, Some(stored_smime(status))),
            "{status}"
        );
    }
}

#[test]
fn stored_verdict_round_trips_and_is_removed_with_its_account() {
    let database = database();
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "purge-me",
                "news@launch.example",
                "desk@other.example",
                "pass",
            )],
        )
        .unwrap();
    let verdict = stored_verdict("aligned_pass", Some("pass"), &["launch.example"]);
    database.store_verification("purge-me", &verdict).unwrap();
    assert_eq!(
        database.stored_verification("purge-me").unwrap(),
        Some(verdict)
    );
    database.remove_account(ACCOUNT).unwrap();
    assert!(database.stored_verification("purge-me").unwrap().is_none());
}

#[test]
fn sender_feedback_requires_cached_headers_and_never_stores_document_urls_or_tokens() {
    let database = database();
    assert!(database.confirm_sender_delivery("missing", &[]).is_err());
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "bare-feedback",
                "bare-feedback",
                "2026-10-01T00:00:00Z",
                "requests@service.example",
                &["INBOX"],
            )],
        )
        .unwrap();
    assert!(database
        .confirm_sender_delivery("bare-feedback", &[])
        .is_err());
    database
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "valid-feedback",
                "requests@service.example",
                "ana@partner.example",
                "pass",
            )],
        )
        .unwrap();
    for value in [
        "not-a-url",
        "javascript:alert(1)",
        "https://service.example/document/secret",
        "https://service.example?token=secret",
        "https://service.example/#secret",
        "https://user:secret@service.example/",
    ] {
        assert!(
            database
                .confirm_sender_delivery("valid-feedback", &[value.into()])
                .is_err(),
            "{value}"
        );
    }
    assert!(database
        .sender_familiarity("valid-feedback", "requests@service.example", "")
        .unwrap()
        .delivery_patterns
        .is_empty());
}

#[test]
fn sender_feedback_enforces_the_shared_origin_limit_locally_and_on_sync() {
    use threestrands_sync_protocol::{EntityType, MAX_SENDER_CONFIRMATION_ORIGINS};
    let source = database();
    source
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "limit-source",
                "requests@service.example",
                "ana@partner.example",
                "pass",
            )],
        )
        .unwrap();
    for count in [
        MAX_SENDER_CONFIRMATION_ORIGINS - 1,
        MAX_SENDER_CONFIRMATION_ORIGINS,
        MAX_SENDER_CONFIRMATION_ORIGINS + 1,
    ] {
        let origins: Vec<String> = (0..count)
            .map(|i| format!("https://site{i}.example"))
            .collect();
        assert_eq!(
            source
                .confirm_sender_delivery("limit-source", &origins)
                .is_ok(),
            count <= MAX_SENDER_CONFIRMATION_ORIGINS
        );
        let mut record = source.list_sender_confirmations().unwrap().remove(0);
        record.link_origins = origins;
        record.link_origins.sort();
        record.id = crate::db::sender_feedback::confirmation_id(
            &record.account_id,
            &record.requester,
            &record.sender_email,
            &serde_json::to_string(&record.link_origins).unwrap(),
        );
        let peer = database();
        let payload = serde_json::json!({"pattern": record});
        assert_eq!(
            peer.materialize_entity(
                EntityType::SenderConfirmation,
                &record.id,
                Some(&payload),
                false
            )
            .is_ok(),
            count <= MAX_SENDER_CONFIRMATION_ORIGINS
        );
    }
}

fn sync_feedback(peer: &crate::db::Database, source: &crate::db::Database) {
    let touched = peer
        .merge_replica_state(&source.load_replica_state().unwrap())
        .unwrap();
    peer.materialize_touched_entities(&touched).unwrap();
}

#[test]
fn sender_confirmations_sync_atomically_and_forgetting_survives_stale_snapshots() {
    use threestrands_sync_protocol::EntityType;
    let source = database();
    let peer = database();
    source.set_beta_features_enabled(true).unwrap();
    peer.set_beta_features_enabled(true).unwrap();
    let sender = "requests@service.example";
    let requester = "ana@partner.example";
    source
        .upsert_thread(
            ACCOUNT,
            &[delivery_message("original-sync", sender, requester, "pass")],
        )
        .unwrap();
    peer.upsert_thread(
        ACCOUNT,
        &[delivery_message("peer-sync", sender, requester, "fail")],
    )
    .unwrap();
    source
        .confirm_sender_delivery("original-sync", &["https://service.example".into()])
        .unwrap();
    // Two devices independently remember an identical pattern. Their evidence
    // remains atomic and their identity converges rather than duplicating.
    peer.confirm_sender_delivery("peer-sync", &["https://service.example".into()])
        .unwrap();
    let source_record = source.list_sender_confirmations().unwrap().remove(0);
    let peer_record = peer.list_sender_confirmations().unwrap().remove(0);
    assert_eq!(source_record.id, peer_record.id);
    assert!(!source_record.authenticated);
    assert!(!peer_record.authenticated);
    sync_feedback(&peer, &source);
    sync_feedback(&source, &peer);
    assert_eq!(peer.list_sender_confirmations().unwrap().len(), 1);
    let payload = source
        .resolve_field_winner(EntityType::SenderConfirmation, &source_record.id, "pattern")
        .unwrap()
        .unwrap();
    assert!(
        payload == serde_json::to_value(&source_record).unwrap()
            || payload == serde_json::to_value(&peer_record).unwrap()
    );
    assert_eq!(
        serde_json::to_value(peer.list_sender_confirmations().unwrap().remove(0)).unwrap(),
        payload
    );
    let stale = peer.load_replica_state().unwrap();
    peer.forget_sender_delivery(&source_record.id).unwrap();
    sync_feedback(&source, &peer);
    assert!(source.list_sender_confirmations().unwrap().is_empty());
    let touched = source.merge_replica_state(&stale).unwrap();
    source.materialize_touched_entities(&touched).unwrap();
    source.reconcile_replicated_sync_backlog().unwrap();
    assert!(source.list_sender_confirmations().unwrap().is_empty());
    assert_eq!(
        source
            .resolve_field_winner(EntityType::SenderConfirmation, &source_record.id, "pattern")
            .unwrap(),
        None
    );
    // An explicit new confirmation can be made after forgetting.
    source
        .confirm_sender_delivery("original-sync", &["https://service.example".into()])
        .unwrap();
    sync_feedback(&peer, &source);
    assert_eq!(peer.list_sender_confirmations().unwrap().len(), 1);
}

#[test]
fn existing_confirmations_backfill_without_broadening_account_requester_or_authentication_scope() {
    let source = database();
    let peer = database();
    let sender = "requests@service.example";
    let requester = "ana@partner.example";
    source
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "old-confirmation",
                sender,
                requester,
                "fail",
            )],
        )
        .unwrap();
    source
        .confirm_sender_delivery("old-confirmation", &[])
        .unwrap();
    source
        .connection()
        .unwrap()
        .execute("DELETE FROM messages WHERE id=?1", ["old-confirmation"])
        .unwrap();
    source.reconcile_replicated_sync_backlog().unwrap();
    assert_eq!(
        source.reconcile_replicated_sync_backlog().unwrap(),
        0,
        "backfill is idempotent"
    );
    sync_feedback(&peer, &source);
    peer.upsert_thread(
        ACCOUNT,
        &[delivery_message("future-peer", sender, requester, "pass")],
    )
    .unwrap();
    let patterns = peer
        .sender_familiarity("future-peer", sender, "")
        .unwrap()
        .delivery_patterns;
    assert_eq!(patterns.len(), 1);
    assert!(
        !patterns[0].authenticated,
        "sync must never upgrade authentication evidence"
    );
    assert_eq!(patterns[0].source_message_id, "old-confirmation");
    peer.upsert_thread(
        "other@example.com",
        &[delivery_message(
            "other-peer-account",
            sender,
            requester,
            "pass",
        )],
    )
    .unwrap();
    assert!(peer
        .sender_familiarity("other-peer-account", sender, "")
        .unwrap()
        .delivery_patterns
        .is_empty());
    peer.upsert_thread(
        ACCOUNT,
        &[delivery_message(
            "other-peer-person",
            sender,
            "bob@partner.example",
            "pass",
        )],
    )
    .unwrap();
    assert!(peer
        .sender_familiarity("other-peer-person", sender, "")
        .unwrap()
        .delivery_patterns
        .is_empty());
}

#[test]
fn synchronized_confirmations_reject_unsafe_destinations_and_mismatched_evidence() {
    use threestrands_sync_protocol::EntityType;
    let source = database();
    source
        .upsert_thread(
            ACCOUNT,
            &[delivery_message(
                "validation-source",
                "requests@service.example",
                "ana@partner.example",
                "pass",
            )],
        )
        .unwrap();
    source
        .confirm_sender_delivery("validation-source", &["https://service.example".into()])
        .unwrap();
    let record = source.list_sender_confirmations().unwrap().remove(0);
    let valid = serde_json::json!({"pattern": record});
    let peer = database();
    for (field, value) in [
        ("linkOrigins", serde_json::json!(["javascript:alert(1)"])),
        (
            "linkOrigins",
            serde_json::json!(["https://service.example/document?token=secret"]),
        ),
        (
            "linkOrigins",
            serde_json::json!(["https://user:secret@service.example"]),
        ),
        ("requester", serde_json::json!("other@partner.example")),
        ("accountId", serde_json::json!("other@example.com")),
        ("senderEmail", serde_json::json!("spoof@service.example")),
        ("authenticated", serde_json::json!("true")),
        ("confirmedAt", serde_json::json!("yesterday")),
        ("secret", serde_json::json!("credential")),
    ] {
        let mut invalid = valid.clone();
        invalid["pattern"][field] = value;
        assert!(
            peer.materialize_entity(
                EntityType::SenderConfirmation,
                &record.id,
                Some(&invalid),
                false
            )
            .is_err(),
            "{field}"
        );
    }
    assert!(peer
        .materialize_entity(
            EntityType::SenderConfirmation,
            "wrong-id",
            Some(&valid),
            false
        )
        .is_err());
    assert!(peer.list_sender_confirmations().unwrap().is_empty());
    peer.materialize_entity(
        EntityType::SenderConfirmation,
        &record.id,
        Some(&valid),
        false,
    )
    .unwrap();
    assert_eq!(peer.list_sender_confirmations().unwrap().len(), 1);
}

fn save_contact(database: &crate::db::Database, name: &str, addresses: &[&str]) {
    database
        .save_contact_profile(&crate::models::SaveContactRequest {
            birthday: None,
            keep_in_touch: None,
            id: None,
            display_name: Some(name.into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: None,
            links: Vec::new(),
            photo_data: None,
            favorite: false,
            addresses: addresses.iter().map(|address| (*address).into()).collect(),
            time_zone: None,
        })
        .unwrap();
}

#[test]
fn sender_familiarity_reads_what_the_user_sent_received_and_saved() {
    let database = database();
    // The user wrote to Ana twice, and Ana wrote before the newest message.
    let mut chat = vec![
        from(
            "a1",
            "chat",
            "2026-08-01T10:00:00Z",
            "Ana Ruiz <Ana@Studio.example>",
            &["INBOX"],
        ),
        from(
            "a2",
            "chat",
            "2026-09-03T10:00:00Z",
            "Ana Ruiz <ana@studio.example>",
            &["INBOX"],
        ),
    ];
    for (id, date) in [
        ("s1", "2026-08-02T10:00:00Z"),
        ("s2", "2026-09-02T10:00:00Z"),
    ] {
        let mut sent = message(id, "chat", date, "Thanks");
        sent.from = ACCOUNT.into();
        sent.to = vec!["Ana Ruiz <ana@studio.example>".into()];
        chat.push(sent);
    }
    database.upsert_thread(ACCOUNT, &chat).unwrap();
    save_contact(&database, "Jane Rivera", &["jane@partner.example"]);

    let ana = database
        .sender_familiarity("a2", " ANA@studio.example ", "Ana Ruiz")
        .unwrap();
    assert_eq!(ana.sent_count, 2);
    assert_eq!(ana.first_sent_at.as_deref(), Some("2026-08-02T10:00:00Z"));
    assert!(ana.received_before);
    assert_eq!(ana.contact_name, None);
    assert!(
        ana.name_matches.is_empty(),
        "the sender's own address is not another address"
    );
    assert_eq!(
        ana.known_domains,
        vec!["partner.example".to_string(), "studio.example".to_string()]
    );

    // Ana's first message had nothing before it.
    assert!(
        !database
            .sender_familiarity("a1", "ana@studio.example", "Ana Ruiz")
            .unwrap()
            .received_before
    );

    let jane = database
        .sender_familiarity("missing", "jane@partner.example", "Jane Rivera")
        .unwrap();
    assert_eq!(jane.contact_name.as_deref(), Some("Jane Rivera"));
    assert_eq!(jane.sent_count, 0);
}

#[test]
fn sender_familiarity_lists_known_addresses_that_share_the_display_name() {
    let database = database();
    let mut sent = message("s1", "chat", "2026-08-02T10:00:00Z", "Thanks");
    sent.from = ACCOUNT.into();
    sent.to = vec!["Ana Ruiz <ana@studio.example>".into()];
    database.upsert_thread(ACCOUNT, &[sent]).unwrap();
    save_contact(
        &database,
        "Jane Rivera",
        &["jane@partner.example", "j.rivera@partner.example"],
    );
    // Only received mail does not make an address known.
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "x1",
                "spam",
                "2026-08-05T10:00:00Z",
                "Jane Rivera <jane.rivera@freemail.example>",
                &["INBOX"],
            )],
        )
        .unwrap();

    let impostor = database
        .sender_familiarity(
            "x2",
            "jane.rivera.office@freemail.example",
            "  \"jane  RIVERA\" ",
        )
        .unwrap();
    assert_eq!(
        impostor.name_matches,
        vec![
            "j.rivera@partner.example".to_string(),
            "jane@partner.example".to_string()
        ]
    );
    assert_eq!(impostor.sent_count, 0);
    assert_eq!(impostor.contact_name, None);
    assert_eq!(
        database
            .sender_familiarity("x2", "ana.r@freemail.example", "Ana Ruiz")
            .unwrap()
            .name_matches,
        vec!["ana@studio.example".to_string()]
    );
    // One-word or very short names are too common to compare.
    assert!(database
        .sender_familiarity("x2", "x@freemail.example", "Jane")
        .unwrap()
        .name_matches
        .is_empty());
    assert!(database
        .sender_familiarity("x2", "x@freemail.example", "A Ru")
        .unwrap()
        .name_matches
        .is_empty());
}

#[test]
fn sender_familiarity_reports_the_earliest_earlier_message_from_the_exact_address() {
    let database = database();
    let sender = "Alerts <alerts@portal.example>";
    for (id, date, from_header) in [
        ("late", "2026-10-05T09:00:00Z", sender),
        ("early", "2026-10-02T09:00:00Z", sender),
        // A different address that contains the address must not count.
        (
            "lookalike",
            "2026-10-01T09:00:00Z",
            "x <xalerts@portal.example>",
        ),
        ("current", "2026-10-09T09:00:00Z", sender),
        ("after", "2026-10-12T09:00:00Z", sender),
    ] {
        database
            .upsert_thread(ACCOUNT, &[from(id, id, date, from_header, &["INBOX"])])
            .unwrap();
    }
    let familiarity = database
        .sender_familiarity("current", "alerts@portal.example", "")
        .unwrap();
    assert!(familiarity.received_before);
    assert_eq!(
        familiarity.first_received_at.as_deref(),
        Some("2026-10-02T09:00:00Z")
    );

    let first = database
        .sender_familiarity("early", "alerts@portal.example", "")
        .unwrap();
    assert!(!first.received_before);
    assert_eq!(first.first_received_at, None);
}

fn smime_payload(
    id: &str,
    mime_type: &str,
    headers: &[(&str, &str)],
    parts: Vec<MimePart>,
    smime_unwrapped: bool,
) -> NormalizedMessage {
    let raw = RawMessage {
        id: id.into(),
        thread_id: format!("{id}-thread"),
        label_ids: vec!["INBOX".into()],
        snippet: String::new(),
        internal_date: String::new(),
        smime_unwrapped,
        decode_body_charset: false,
        payload: MimePart {
            mime_type: mime_type.into(),
            headers: vec![
                MimeHeader {
                    name: "From".into(),
                    value: "Alice Example <alice@example.com>".into(),
                },
                MimeHeader {
                    name: "Subject".into(),
                    value: "Signed".into(),
                },
            ]
            .into_iter()
            .chain(headers.iter().map(|(name, value)| MimeHeader {
                name: (*name).into(),
                value: (*value).into(),
            }))
            .collect(),
            parts,
            ..MimePart::default()
        },
    };
    let mut item = from(
        id,
        &format!("{id}-thread"),
        "2026-10-01T00:00:00Z",
        "alice@example.com",
        &["INBOX"],
    );
    item.metadata_json = serde_json::to_string(&raw).unwrap();
    item
}

#[test]
fn message_trust_reads_the_smime_shape_from_the_payload_root_only() {
    let database = database();
    // Root detached-signed: not checked yet, with its kind.
    database
        .upsert_thread(
            ACCOUNT,
            &[smime_payload(
                "detached",
                "multipart/signed",
                &[(
                    "Content-Type",
                    "multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=\"b\"",
                )],
                vec![],
                false,
            )],
        )
        .unwrap();
    // Our own unwrapped opaque payload: opaque-signed.
    database
        .upsert_thread(
            ACCOUNT,
            &[smime_payload("opaque", "text/plain", &[], vec![], true)],
        )
        .unwrap();
    // Root enveloped-data: encrypted.
    database
        .upsert_thread(
            ACCOUNT,
            &[smime_payload(
                "encrypted",
                "application/pkcs7-mime",
                &[(
                    "Content-Type",
                    "application/pkcs7-mime; smime-type=enveloped-data",
                )],
                vec![],
                false,
            )],
        )
        .unwrap();
    // A signed part nested in an unsigned outer message never counts.
    database
        .upsert_thread(
            ACCOUNT,
            &[smime_payload(
                "nested",
                "multipart/mixed",
                &[],
                vec![MimePart {
                    mime_type: "multipart/signed".into(),
                    headers: vec![MimeHeader {
                        name: "Content-Type".into(),
                        value: "multipart/signed; protocol=\"application/pkcs7-signature\"".into(),
                    }],
                    ..MimePart::default()
                }],
                false,
            )],
        )
        .unwrap();
    // Plain mail: no S/MIME verdict at all.
    database
        .upsert_thread(
            ACCOUNT,
            &[smime_payload("plain", "text/plain", &[], vec![], false)],
        )
        .unwrap();

    let detached = database.message_trust("detached").unwrap().unwrap();
    let verdict = detached.smime.expect("detached reads smime");
    assert_eq!(verdict.kind, "detachedSigned");
    assert_eq!(verdict.status, "notChecked");
    assert!(verdict.certificate.is_none());
    assert!(verdict.verified_at.is_none());

    let opaque = database.message_trust("opaque").unwrap().unwrap();
    let verdict = opaque.smime.expect("unwrapped reads smime");
    assert_eq!(verdict.kind, "opaqueSigned");
    assert_eq!(verdict.status, "notChecked");

    let encrypted = database.message_trust("encrypted").unwrap().unwrap();
    let verdict = encrypted.smime.expect("enveloped reads smime");
    assert_eq!(verdict.kind, "encrypted");
    assert_eq!(verdict.status, "notChecked");

    let nested = database.message_trust("nested").unwrap().unwrap();
    assert!(nested.smime.is_none(), "nested signed part never counts");

    let plain = database.message_trust("plain").unwrap().unwrap();
    assert!(plain.smime.is_none());
}

#[test]
fn stored_smime_verdict_shows_the_first_signer_matching_the_outcome() {
    let database = database();
    database
        .upsert_thread(
            ACCOUNT,
            &[smime_payload(
                "multi",
                "multipart/signed",
                &[(
                    "Content-Type",
                    "multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=\"b\"",
                )],
                vec![],
                false,
            )],
        )
        .unwrap();
    let certificate = |subject: &str, email: &str| StoredSmimeCertificate {
        subject: subject.into(),
        issuer: "CN=Test Intermediate CA".into(),
        san_emails: vec![email.into()],
        not_before: "2026-01-01T00:00:00Z".into(),
        not_after: "2036-01-01T00:00:00Z".into(),
        sha256_fingerprint: "ab".repeat(32),
    };
    let signers = serde_json::to_string(&vec![
        StoredSmimeSigner {
            status: "expired".into(),
            certificate: Some(certificate("CN=Bob Example", "bob@example.com")),
            digest_algorithm: Some("SHA-1".into()),
            signature_algorithm: Some("RSASSA-PKCS1-v1_5".into()),
            signing_time: Some("2026-01-01T00:00:00Z".into()),
        },
        StoredSmimeSigner {
            status: "trusted".into(),
            certificate: Some(certificate("CN=Alice Example", "alice@example.com")),
            digest_algorithm: Some("SHA-256".into()),
            signature_algorithm: Some("RSASSA-PKCS1-v1_5".into()),
            signing_time: Some("2026-06-01T12:00:00Z".into()),
        },
    ])
    .unwrap();
    database
        .store_smime_verification(
            "multi",
            &StoredSmimeVerification {
                kind: "detachedSigned".into(),
                status: "trusted".into(),
                signers,
                verified_at: "2026-10-01T00:00:00Z".into(),
            },
        )
        .unwrap();

    let trust = database.message_trust("multi").unwrap().unwrap();
    let verdict = trust.smime.expect("stored verdict shown");
    assert_eq!(verdict.status, "trusted");
    assert_eq!(verdict.digest_algorithm.as_deref(), Some("SHA-256"));
    assert_eq!(
        verdict.signing_time.as_deref(),
        Some("2026-06-01T12:00:00Z")
    );
    assert_eq!(verdict.verified_at.as_deref(), Some("2026-10-01T00:00:00Z"));
    let shown = verdict.certificate.expect("matching signer certificate");
    assert_eq!(shown.subject, "CN=Alice Example");
    assert_eq!(shown.san_emails, vec!["alice@example.com".to_string()]);

    // A freshly computed verdict wins over the stored row.
    let fresh = StoredSmimeVerification {
        kind: "detachedSigned".into(),
        status: "invalidSignature".into(),
        signers: "[]".into(),
        verified_at: "2026-10-02T00:00:00Z".into(),
    };
    let trust = database
        .message_trust_with_verdicts("multi", None, Some(&fresh))
        .unwrap()
        .unwrap();
    let verdict = trust.smime.expect("fresh verdict shown");
    assert_eq!(verdict.status, "invalidSignature");
    assert!(verdict.certificate.is_none());
}

/// A harvested-certificate record for `ACCOUNT`/`alice@example.com`
/// (mixed-case address on purpose: storage lowercases it), with the
/// given fingerprint, seen-at instant, and source message.
fn harvested(
    fingerprint: &str,
    seen_at: &str,
    source_message_id: Option<&str>,
) -> SmimeCertificateRecord {
    SmimeCertificateRecord {
        account_id: ACCOUNT.into(),
        email: "Alice@Example.com".into(),
        sha256_fingerprint: fingerprint.into(),
        certificate_der: vec![0x30, 0x03, 0x02, 0x01, 0x2a],
        subject: "CN=Alice Example".into(),
        issuer: "CN=Test Intermediate CA".into(),
        not_before: "2026-01-01T00:00:00Z".into(),
        not_after: "2036-01-01T00:00:00Z".into(),
        first_seen_at: seen_at.into(),
        last_seen_at: seen_at.into(),
        source_message_id: source_message_id.map(str::to_string),
    }
}

fn store_message(database: &crate::db::Database, id: &str) {
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                id,
                &format!("thread-{id}"),
                "2026-11-01T00:00:00Z",
                "Alice Example <alice@example.com>",
                &["INBOX"],
            )],
        )
        .unwrap();
}

#[test]
fn harvesting_twice_upserts_one_row_and_bumps_last_seen() {
    let database = database();
    store_message(&database, "src-1");
    store_message(&database, "src-2");
    database
        .harvest_smime_certificate(&harvested("aa", "2026-01-01T00:00:00Z", Some("src-1")))
        .unwrap();
    database
        .harvest_smime_certificate(&harvested("aa", "2026-02-01T00:00:00Z", Some("src-2")))
        .unwrap();

    let rows = database
        .smime_certificates_for(ACCOUNT, "alice@example.com")
        .unwrap();
    assert_eq!(rows.len(), 1, "same fingerprint upserts, not duplicates");
    let row = &rows[0];
    assert_eq!(row.email, "alice@example.com", "stored lowercased");
    assert_eq!(row.first_seen_at, "2026-01-01T00:00:00Z");
    assert_eq!(row.last_seen_at, "2026-02-01T00:00:00Z");
    assert_eq!(row.source_message_id.as_deref(), Some("src-2"));
    assert_eq!(row.certificate_der, vec![0x30, 0x03, 0x02, 0x01, 0x2a]);
}

#[test]
fn harvest_keeps_at_most_eight_certificates_per_address() {
    let database = database();
    for day in 1..=9 {
        let fingerprint = format!("{day:064x}");
        let seen_at = format!("2026-01-{day:02}T00:00:00Z");
        database
            .harvest_smime_certificate(&harvested(&fingerprint, &seen_at, None))
            .unwrap();
    }

    let rows = database
        .smime_certificates_for(ACCOUNT, "alice@example.com")
        .unwrap();
    assert_eq!(rows.len(), 8);
    // Newest last_seen_at first; the oldest (day 1) was evicted.
    assert_eq!(rows[0].sha256_fingerprint, format!("{:064x}", 9));
    assert_eq!(rows[7].sha256_fingerprint, format!("{:064x}", 2));
    assert!(
        !rows
            .iter()
            .any(|row| row.sha256_fingerprint == format!("{:064x}", 1)),
        "oldest evicted"
    );
    // Another address under the same account is unaffected.
    assert!(database
        .smime_certificates_for(ACCOUNT, "bob@example.com")
        .unwrap()
        .is_empty());
}

#[test]
fn harvested_certificate_survives_source_message_deletion() {
    let database = database();
    store_message(&database, "src-1");
    database
        .harvest_smime_certificate(&harvested("aa", "2026-01-01T00:00:00Z", Some("src-1")))
        .unwrap();

    let connection = database.connection().unwrap();
    connection
        .execute("DELETE FROM messages WHERE id='src-1'", [])
        .unwrap();
    drop(connection);

    let rows = database
        .smime_certificates_for(ACCOUNT, "alice@example.com")
        .unwrap();
    assert_eq!(rows.len(), 1, "the certificate outlives its source message");
    assert_eq!(rows[0].source_message_id, None);
}

#[test]
fn harvested_certificates_are_purged_with_their_account() {
    let database = database();
    database.adopt_account(ACCOUNT).unwrap();
    database
        .harvest_smime_certificate(&harvested("aa", "2026-01-01T00:00:00Z", None))
        .unwrap();
    assert_eq!(
        database
            .smime_certificates_for(ACCOUNT, "alice@example.com")
            .unwrap()
            .len(),
        1
    );

    database.remove_account(ACCOUNT).unwrap();

    assert!(database
        .smime_certificates_for(ACCOUNT, "alice@example.com")
        .unwrap()
        .is_empty());
}

#[test]
fn current_certificate_picks_the_newest_still_valid() {
    let database = database();
    let mut expired_newest = harvested("expired-newest", "2026-06-04T00:00:00Z", None);
    expired_newest.not_before = "2025-01-01T00:00:00Z".into();
    expired_newest.not_after = "2025-12-31T00:00:00Z".into();
    let current = harvested("current", "2026-06-03T00:00:00Z", None);
    let mut also_current_older = harvested("also-current-older", "2026-06-02T00:00:00Z", None);
    also_current_older.not_before = "2026-02-01T00:00:00Z".into();
    for record in [&also_current_older, &current, &expired_newest] {
        database.harvest_smime_certificate(record).unwrap();
    }

    // Newest overall is expired; the newest still-valid wins.
    let picked = database
        .current_smime_certificate_for(ACCOUNT, "ALICE@example.com", "2026-06-15T00:00:00Z")
        .unwrap()
        .expect("a currently valid certificate");
    assert_eq!(picked.sha256_fingerprint, "current");

    // Both validity ends are inclusive.
    let picked = database
        .current_smime_certificate_for(ACCOUNT, "alice@example.com", "2036-01-01T00:00:00Z")
        .unwrap()
        .expect("valid at not_after");
    assert_eq!(picked.sha256_fingerprint, "current");

    // Nothing valid: no certificate.
    assert!(database
        .current_smime_certificate_for(ACCOUNT, "alice@example.com", "2040-01-01T00:00:00Z")
        .unwrap()
        .is_none());
}

#[test]
fn expired_harvested_certificates_are_pruned() {
    let database = database();
    let mut expired = harvested("expired", "2026-06-01T00:00:00Z", None);
    expired.not_after = "2026-05-31T23:59:59Z".into();
    let mut ends_now = harvested("ends-now", "2026-06-01T00:00:00Z", None);
    ends_now.not_after = "2026-06-15T00:00:00Z".into();
    let mut unparseable = harvested("unparseable", "2026-06-01T00:00:00Z", None);
    unparseable.not_after = "not a time".into();
    let current = harvested("current", "2026-06-01T00:00:00Z", None);
    let mut other_account = harvested("other-account", "2026-06-01T00:00:00Z", None);
    other_account.account_id = "other@example.com".into();
    other_account.not_after = "2025-01-01T00:00:00Z".into();
    for record in [&expired, &ends_now, &unparseable, &current, &other_account] {
        database.harvest_smime_certificate(record).unwrap();
    }

    let now = chrono::DateTime::parse_from_rfc3339("2026-06-15T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        database.prune_smime_certificates_expired_at(now).unwrap(),
        3
    );

    let kept: Vec<String> = database
        .smime_certificates_for(ACCOUNT, "alice@example.com")
        .unwrap()
        .into_iter()
        .map(|certificate| certificate.sha256_fingerprint)
        .collect();
    // Valid through its last instant (not_after is inclusive).
    assert_eq!(kept, ["ends-now", "current"]);
    assert!(database
        .smime_certificates_for("other@example.com", "alice@example.com")
        .unwrap()
        .is_empty());
    assert_eq!(
        database.prune_smime_certificates_expired_at(now).unwrap(),
        0
    );
}

#[test]
fn sender_is_known_only_for_sent_to_or_saved_senders() {
    let database = database();
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "incoming",
                "chat",
                "2026-09-03T10:00:00Z",
                "Ana Ruiz <ana@studio.example>",
                &["INBOX"],
            )],
        )
        .unwrap();
    assert!(
        !database.sender_is_known("incoming").unwrap(),
        "merely received mail does not make a sender known"
    );
    assert!(
        !database.sender_is_known("missing").unwrap(),
        "a missing message is not known"
    );

    // Mail the user sent to Ana makes her known. (One upsert for the
    // thread, as `sender_familiarity`'s own tests seed it.)
    let mut sent = message("outgoing", "chat", "2026-09-04T10:00:00Z", "Thanks");
    sent.from = ACCOUNT.into();
    sent.to = vec!["Ana Ruiz <ana@studio.example>".into()];
    database
        .upsert_thread(
            ACCOUNT,
            &[
                from(
                    "incoming",
                    "chat",
                    "2026-09-03T10:00:00Z",
                    "Ana Ruiz <ana@studio.example>",
                    &["INBOX"],
                ),
                sent,
            ],
        )
        .unwrap();
    assert!(database.sender_is_known("incoming").unwrap());

    // A saved contact counts without any sent mail.
    database
        .upsert_thread(
            ACCOUNT,
            &[from(
                "from-jane",
                "jane",
                "2026-09-03T10:00:00Z",
                "Jane Rivera <jane@partner.example>",
                &["INBOX"],
            )],
        )
        .unwrap();
    assert!(!database.sender_is_known("from-jane").unwrap());
    save_contact(&database, "Jane Rivera", &["jane@partner.example"]);
    assert!(database.sender_is_known("from-jane").unwrap());
}
