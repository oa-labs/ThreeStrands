use std::collections::BTreeSet;
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde_bytes::ByteBuf;
use threestrands_sync_envelope::limits::{MAX_EARLIER_EPOCH_KEYS, MLKEM_PUBLIC_KEY_LEN};
use threestrands_sync_envelope::{
    compute_cid, decode_signed_enrollment_grant, decode_signed_key_rotation,
    encode_signed_enrollment_grant, encode_signed_key_rotation, generate_mlkem_seed,
    generate_recovery_seed, invite_mlkem_seed, mlkem_encapsulation_key_from_seed,
    protocol_marker_cid, seal_to_recipient, sign_device_head, sign_enrollment_grant,
    sign_key_rotation, try_open_sealed_box, verify_enrollment_grant, DeviceHead,
    DeviceId as EnvelopeDeviceId, EnrollmentGrant, KeyRotation, RequestId, RosterEntry,
    RotationProof, SignedEnrollmentGrant, SignedKeyRotation, X25519PublicKey,
    LEGACY_PROTOCOL_MARKERS, PROTOCOL_MARKER,
};
use threestrands_sync_protocol::EntityType;
use threestrands_sync_transport::fake::FakeTransport;
use threestrands_sync_transport::{Cid as TransportCid, SyncTransport};

use super::crypto::*;
use super::join_codes::{
    find_invitation, verify_fetched_invitation, MAX_JOIN_CODE_HOURS, MIN_JOIN_CODE_HOURS,
};
use super::service::*;
use super::test_support::{local_keys_for, test_identity, FakeEpochKeyStore};
use super::*;
use crate::db::Database;
use crate::replicated_sync::{
    encode_id, pull_from_transports, push_local_state, random_id, x25519_public_bytes,
    DeviceIdentity, LocalKeys, SPACE_ID,
};

fn fake_transports(name: &str) -> Vec<Arc<dyn SyncTransport>> {
    let transport: Arc<dyn SyncTransport> = Arc::new(FakeTransport::new(name));
    vec![transport]
}

/// A valid ML-KEM public key for tests that need a stand-in key that
/// signing accepts: the encapsulation key expanded from a fixed seed.
fn valid_mlkem_public(byte: u8) -> Vec<u8> {
    mlkem_encapsulation_key_from_seed(&[byte; 64]).to_vec()
}

fn valid_mldsa_public(byte: u8) -> Vec<u8> {
    threestrands_sync_envelope::mldsa_verifying_key_from_seed(&[byte; 32]).to_vec()
}

#[test]
fn enrollment_status_serializes_all_variant_fields_in_camel_case() {
    let cases = [
        (
            EnrollmentStatus::NotStarted,
            serde_json::json!({ "state": "notStarted" }),
        ),
        (
            EnrollmentStatus::AwaitingGrant {
                request_id: "request-1".to_string(),
                fingerprint: "AAAA-BBBB".to_string(),
                created_at: "2026-09-22T19:40:01Z".to_string(),
            },
            serde_json::json!({
                "state": "awaitingGrant",
                "requestId": "request-1",
                "fingerprint": "AAAA-BBBB",
                "createdAt": "2026-09-22T19:40:01Z",
            }),
        ),
        (
            EnrollmentStatus::AwaitingConfirmation {
                request_id: "request-2".to_string(),
                fingerprint: "CCCC-DDDD".to_string(),
                approver_fingerprint: "EEEE-FFFF".to_string(),
            },
            serde_json::json!({
                "state": "awaitingConfirmation",
                "requestId": "request-2",
                "fingerprint": "CCCC-DDDD",
                "approverFingerprint": "EEEE-FFFF",
            }),
        ),
        (
            EnrollmentStatus::Rejected {
                request_id: "request-3".to_string(),
                fingerprint: "AAAA-CCCC".to_string(),
            },
            serde_json::json!({ "state": "rejected", "requestId": "request-3", "fingerprint": "AAAA-CCCC" }),
        ),
        (
            EnrollmentStatus::Enrolled {
                device_count: 2,
                awaiting_admission_from: None,
                awaiting_admission_expired: false,
                history_handoff_warning: None,
            },
            serde_json::json!({ "state": "enrolled", "deviceCount": 2, "awaitingAdmissionFrom": null }),
        ),
        (
            EnrollmentStatus::Enrolled {
                device_count: 1,
                awaiting_admission_from: Some("Work laptop".to_string()),
                awaiting_admission_expired: false,
                history_handoff_warning: None,
            },
            serde_json::json!({ "state": "enrolled", "deviceCount": 1, "awaitingAdmissionFrom": "Work laptop" }),
        ),
        (
            EnrollmentStatus::Enrolled {
                device_count: 1,
                awaiting_admission_from: Some("Work laptop".to_string()),
                awaiting_admission_expired: true,
                history_handoff_warning: None,
            },
            serde_json::json!({
                "state": "enrolled",
                "deviceCount": 1,
                "awaitingAdmissionFrom": "Work laptop",
                "awaitingAdmissionExpired": true,
            }),
        ),
        (
            EnrollmentStatus::Enrolled {
                device_count: 1,
                awaiting_admission_from: None,
                awaiting_admission_expired: false,
                history_handoff_warning: Some(HistoryHandoffWarning {
                    used: 820,
                    limit: MAX_EARLIER_EPOCH_KEYS,
                }),
            },
            serde_json::json!({
                "state": "enrolled",
                "deviceCount": 1,
                "awaitingAdmissionFrom": null,
                "historyHandoffWarning": { "used": 820, "limit": MAX_EARLIER_EPOCH_KEYS }
            }),
        ),
    ];

    for (status, expected) in cases {
        assert_eq!(serde_json::to_value(status).unwrap(), expected);
    }
}

#[test]
fn beta_toggle_defaults_off_and_persists() {
    let database = Database::open_memory();
    assert!(!database.beta_features_enabled().unwrap());
    database.set_beta_features_enabled(true).unwrap();
    assert!(database.beta_features_enabled().unwrap());
    database.set_beta_features_enabled(false).unwrap();
    assert!(!database.beta_features_enabled().unwrap());
}

#[tokio::test]
async fn enrollment_status_progresses_from_not_started_to_enrolled_after_genesis() {
    let database = Database::open_memory();
    assert!(matches!(
        database.enrollment_status().unwrap(),
        EnrollmentStatus::NotStarted
    ));

    let identity = test_identity(&database);
    let epoch_keys = FakeEpochKeyStore::default();
    let transports = fake_transports("genesis");
    let phrase = begin_genesis(&database, &identity, &epoch_keys, &transports, false)
        .await
        .unwrap();
    assert_eq!(phrase.split_whitespace().count(), 24);

    match database.enrollment_status().unwrap() {
        EnrollmentStatus::Enrolled { device_count, .. } => assert_eq!(device_count, 1),
        other => panic!("expected Enrolled, got {other:?}"),
    }
}

#[tokio::test]
async fn enrollment_status_warns_as_history_handoff_capacity_approaches_its_limit() {
    let database = Database::open_memory();
    let identity = test_identity(&database);
    let epoch_keys = FakeEpochKeyStore::default();
    begin_genesis(
        &database,
        &identity,
        &epoch_keys,
        &fake_transports("history-limit"),
        false,
    )
    .await
    .unwrap();

    {
        let connection = database.test_connection().unwrap();
        for epoch in 1..=820 {
            connection
                .execute(
                    "INSERT INTO sync_epoch_history(key_epoch, activated_at) VALUES (?1, 'now')",
                    [epoch],
                )
                .unwrap();
        }
        connection
            .execute("UPDATE sync_spaces SET active_epoch=819", [])
            .unwrap();
    }
    assert!(matches!(
        database.enrollment_status().unwrap(),
        EnrollmentStatus::Enrolled {
            history_handoff_warning: None,
            ..
        }
    ));

    database
        .test_connection()
        .unwrap()
        .execute("UPDATE sync_spaces SET active_epoch=820", [])
        .unwrap();
    match database.enrollment_status().unwrap() {
        EnrollmentStatus::Enrolled {
            history_handoff_warning: Some(warning),
            ..
        } => {
            assert_eq!(warning.used, 820);
            assert_eq!(warning.limit, MAX_EARLIER_EPOCH_KEYS);
        }
        other => panic!("expected history handoff warning, got {other:?}"),
    }
}

#[tokio::test]
async fn cross_device_sync_counts_as_enrolled_only_while_the_beta_is_on() {
    let database = Database::open_memory();
    let identity = test_identity(&database);
    let epoch_keys = FakeEpochKeyStore::default();
    begin_genesis(
        &database,
        &identity,
        &epoch_keys,
        &fake_transports("genesis"),
        false,
    )
    .await
    .unwrap();

    database.set_beta_features_enabled(true).unwrap();
    assert!(database.cross_device_sync_enrolled().unwrap());
    // Turning the beta off returns account removal to local-only
    // semantics even though the enrollment itself is kept.
    database.set_beta_features_enabled(false).unwrap();
    assert!(!database.cross_device_sync_enrolled().unwrap());
}

#[tokio::test]
async fn two_device_peer_enrollment_lets_the_new_device_push_and_the_first_pull_it() {
    assert_peer_enrollment_round_trips(fake_transports("shared")).await;
}

#[tokio::test]
async fn another_existing_device_clears_a_request_after_a_trusted_peer_approves_it() {
    let transports = fake_transports("shared");
    let database_a = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let phrase = begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();

    let database_b = Database::open_memory();
    let identity_b = test_identity(&database_b);
    let epoch_keys_b = FakeEpochKeyStore::default();
    join_with_recovery_phrase(
        &database_b,
        &identity_b,
        &epoch_keys_b,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();

    let database_c = Database::open_memory();
    let identity_c = test_identity(&database_c);
    publish_enrollment_request(&database_c, &identity_c, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    let pending_a = database_a.pending_incoming_enrollment_requests().unwrap();
    let pending_b = database_b.pending_incoming_enrollment_requests().unwrap();
    assert_eq!(pending_a.len(), 1);
    assert_eq!(pending_b.len(), 1);

    let keys_a = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    approve_enrollment_request(
        &database_a,
        &identity_a,
        &keys_a,
        &pending_a[0].request_id,
        &transports,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    assert!(database_b
        .pending_incoming_enrollment_requests()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn rejecting_a_request_resolves_it_for_the_group_and_the_joining_device() {
    let transports = fake_transports("shared");
    let database_a = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let phrase = begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();

    let database_b = Database::open_memory();
    let identity_b = test_identity(&database_b);
    let epoch_keys_b = FakeEpochKeyStore::default();
    join_with_recovery_phrase(
        &database_b,
        &identity_b,
        &epoch_keys_b,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();

    let database_c = Database::open_memory();
    let identity_c = test_identity(&database_c);
    publish_enrollment_request(&database_c, &identity_c, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    let request_id = database_a.pending_incoming_enrollment_requests().unwrap()[0]
        .request_id
        .clone();

    reject_enrollment_request(&database_a, &identity_a, &request_id, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(
        &database_c,
        &identity_c,
        &FakeEpochKeyStore::default(),
        &transports,
    )
    .await
    .unwrap();

    assert!(database_b
        .pending_incoming_enrollment_requests()
        .unwrap()
        .is_empty());
    assert!(matches!(
        database_c.enrollment_status().unwrap(),
        EnrollmentStatus::Rejected { .. }
    ));
}

#[tokio::test]
async fn a_published_approval_takes_precedence_over_a_concurrent_rejection() {
    let transports = fake_transports("shared");
    let database_a = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let phrase = begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();

    let database_b = Database::open_memory();
    let identity_b = test_identity(&database_b);
    let epoch_keys_b = FakeEpochKeyStore::default();
    join_with_recovery_phrase(
        &database_b,
        &identity_b,
        &epoch_keys_b,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();

    let database_c = Database::open_memory();
    let identity_c = test_identity(&database_c);
    let epoch_keys_c = FakeEpochKeyStore::default();
    publish_enrollment_request(&database_c, &identity_c, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    let request_id = database_a.pending_incoming_enrollment_requests().unwrap()[0]
        .request_id
        .clone();

    let keys_a = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    approve_enrollment_request(&database_a, &identity_a, &keys_a, &request_id, &transports)
        .await
        .unwrap();
    reject_enrollment_request(&database_b, &identity_b, &request_id, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_c, &identity_c, &epoch_keys_c, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();

    assert!(matches!(
        database_c.enrollment_status().unwrap(),
        EnrollmentStatus::AwaitingConfirmation { .. }
    ));
    assert!(database_b
        .pending_incoming_enrollment_requests()
        .unwrap()
        .is_empty());
}

/// Two S3 connector instances (one per device) pointed at the same
/// bucket, over a real SigV4-verifying fake S3 server.
async fn shared_s3_transports(
    server: &crate::s3_transport::fake_server::FakeS3Server,
) -> (Vec<Arc<dyn SyncTransport>>, Vec<Arc<dyn SyncTransport>>) {
    use crate::s3_transport::{fake_server::FakeS3Server, S3Transport};
    let open = |id: &str| -> Vec<Arc<dyn SyncTransport>> {
        vec![Arc::new(
            S3Transport::new(id, &server.config("group"), &FakeS3Server::credentials()).unwrap(),
        )]
    };
    (open("s3-device-a"), open("s3-device-b"))
}

#[tokio::test]
async fn peer_enrollment_round_trips_over_an_s3_connector() {
    let server = crate::s3_transport::fake_server::FakeS3Server::spawn().await;
    let (transports, _) = shared_s3_transports(&server).await;
    assert_peer_enrollment_round_trips(transports).await;
    assert!(!server.state().objects.is_empty());
}

#[tokio::test]
async fn recovery_phrase_join_round_trips_over_s3_connectors() {
    let server = crate::s3_transport::fake_server::FakeS3Server::spawn().await;
    let (transports_a, transports_c) = shared_s3_transports(&server).await;
    let database_a = Database::open_memory();
    let database_c = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let identity_c = test_identity(&database_c);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let epoch_keys_c = FakeEpochKeyStore::default();

    let phrase = begin_genesis(
        &database_a,
        &identity_a,
        &epoch_keys_a,
        &transports_a,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        inspect_sync_space(&transports_c).await,
        SyncSpacePresence::Existing
    );
    join_with_recovery_phrase(
        &database_c,
        &identity_c,
        &epoch_keys_c,
        &phrase,
        &transports_c,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports_a)
        .await
        .unwrap();
    assert!(database_a
        .known_device_roster()
        .unwrap()
        .iter()
        .any(|(id, _)| *id == identity_c.device_id));

    database_c
        .record_replicated_write(
            EntityType::Snippet,
            "c-1",
            &fields(&["id", "name", "body", "createdAt"]),
            &snippet_payload("c-1", "From C over S3"),
        )
        .unwrap();
    let keys_c = local_keys_for(&database_c, &identity_c, &epoch_keys_c);
    push_local_state(&database_c, &keys_c, &transports_c)
        .await
        .unwrap();
    let keys_a = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    let outcome = pull_from_transports(&database_a, &keys_a, &transports_a)
        .await
        .unwrap();
    assert_eq!(outcome.merged_states, 1);
    let name: String = database_a
        .test_connection()
        .unwrap()
        .query_row("SELECT name FROM snippets WHERE id='c-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(name, "From C over S3");
}

#[tokio::test]
async fn an_s3_connection_test_finds_a_group_another_device_created() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let (transports_a, _) = shared_s3_transports(&server).await;
    let database_a = Database::open_memory();
    let identity_a = test_identity(&database_a);
    begin_genesis(
        &database_a,
        &identity_a,
        &FakeEpochKeyStore::default(),
        &transports_a,
        false,
    )
    .await
    .unwrap();

    let engine = crate::replicated_sync::ReplicatedSync::new(Arc::new(Database::open_memory()));
    let found = engine
        .probe_s3(&server.config("group"), &FakeS3Server::credentials())
        .await
        .unwrap();
    assert_eq!(found.space_presence, Some(SyncSpacePresence::Existing));
    let elsewhere = engine
        .probe_s3(&server.config("other-prefix"), &FakeS3Server::credentials())
        .await
        .unwrap();
    assert_eq!(elsewhere.space_presence, Some(SyncSpacePresence::None));
}

async fn assert_peer_enrollment_round_trips(transports: Vec<Arc<dyn SyncTransport>>) {
    let database_a = Database::open_memory();
    let database_b = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let identity_b = test_identity(&database_b);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let epoch_keys_b = FakeEpochKeyStore::default();

    // A creates the space.
    begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();

    // B requests to join.
    let fingerprint_b = publish_enrollment_request(&database_b, &identity_b, &transports)
        .await
        .unwrap();
    assert_eq!(fingerprint_b.split('-').count(), 4);

    // A's sweep discovers the request.
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    let pending = database_a.pending_incoming_enrollment_requests().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].fingerprint, fingerprint_b);

    // A approves it, publishing a grant.
    let keys_a = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    approve_enrollment_request(
        &database_a,
        &identity_a,
        &keys_a,
        &pending[0].request_id,
        &transports,
    )
    .await
    .unwrap();

    // B's sweep discovers and stages the grant, matching the fingerprint
    // it already displayed when it made the request.
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    match database_b.enrollment_status().unwrap() {
        EnrollmentStatus::AwaitingConfirmation {
            fingerprint,
            approver_fingerprint,
            ..
        } => {
            assert_eq!(fingerprint, fingerprint_b);
            assert!(!approver_fingerprint.is_empty());
        }
        other => panic!("expected AwaitingConfirmation, got {other:?}"),
    }

    // B confirms (the human compared fingerprints across two screens).
    let outgoing_request_id: String = database_b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT request_id FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    confirm_and_import_grant(
        &database_b,
        &identity_b,
        &epoch_keys_b,
        &outgoing_request_id,
    )
    .await
    .unwrap();
    match database_b.enrollment_status().unwrap() {
        EnrollmentStatus::Enrolled { device_count, .. } => assert_eq!(device_count, 2),
        other => panic!("expected Enrolled, got {other:?}"),
    }

    // Prove it actually works end to end: B writes a snippet, pushes,
    // and A — who now trusts B — pulls and materializes it.
    database_b
        .record_replicated_write(
            EntityType::Snippet,
            "b-1",
            &fields(&["id", "name", "body", "createdAt"]),
            &snippet_payload("b-1", "From B"),
        )
        .unwrap();
    let keys_b = local_keys_for(&database_b, &identity_b, &epoch_keys_b);
    push_local_state(&database_b, &keys_b, &transports)
        .await
        .unwrap();

    let keys_a_after = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    let outcome = pull_from_transports(&database_a, &keys_a_after, &transports)
        .await
        .unwrap();
    assert_eq!(outcome.merged_states, 1);
    let snippet_name: String = database_a
        .test_connection()
        .unwrap()
        .query_row("SELECT name FROM snippets WHERE id='b-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(snippet_name, "From B");
}

#[tokio::test]
async fn revoking_a_device_stops_its_future_head_from_being_trusted() {
    let database_a = Database::open_memory();
    let database_b = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let identity_b = test_identity(&database_b);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let epoch_keys_b = FakeEpochKeyStore::default();
    let transports = fake_transports("shared");

    begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();
    publish_enrollment_request(&database_b, &identity_b, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    let pending = database_a.pending_incoming_enrollment_requests().unwrap();
    let keys_a = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    approve_enrollment_request(
        &database_a,
        &identity_a,
        &keys_a,
        &pending[0].request_id,
        &transports,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    let outgoing_request_id: String = database_b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT request_id FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    confirm_and_import_grant(
        &database_b,
        &identity_b,
        &epoch_keys_b,
        &outgoing_request_id,
    )
    .await
    .unwrap();

    // B is enrolled and trusted by A.
    assert_eq!(database_a.known_device_roster().unwrap().len(), 2);

    // A revokes B.
    let keys_a_2 = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    rotate_epoch(
        &database_a,
        &identity_a,
        &keys_a_2,
        &epoch_keys_a,
        &transports,
        Some(&encode_id(identity_b.device_id.as_bytes())),
    )
    .await
    .unwrap();

    // A's active roster now excludes B.
    let roster_after = database_a.known_device_roster().unwrap();
    assert_eq!(roster_after.len(), 1);
    assert!(!roster_after
        .iter()
        .any(|(id, _)| *id == identity_b.device_id));

    // B is still able to decrypt everything it already had, but a
    // fresh push from B after revocation is never pulled by A: B's
    // device id is no longer in A's locator set at all.
    database_b
        .record_replicated_write(
            EntityType::Snippet,
            "after-revoke",
            &fields(&["id", "name", "body", "createdAt"]),
            &snippet_payload("after-revoke", "Should not sync"),
        )
        .unwrap();
    let keys_b_after = local_keys_for(&database_b, &identity_b, &epoch_keys_b);
    push_local_state(&database_b, &keys_b_after, &transports)
        .await
        .unwrap();
    let keys_a_after_revoke = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    let outcome = pull_from_transports(&database_a, &keys_a_after_revoke, &transports)
        .await
        .unwrap();
    assert_eq!(outcome.merged_states, 0);
    let exists: Option<String> = database_a
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT name FROM snippets WHERE id='after-revoke'",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(exists, None);
}

#[tokio::test]
async fn recovery_phrase_bootstraps_a_third_device_and_announces_it_to_the_first() {
    let database_a = Database::open_memory();
    let database_c = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let identity_c = test_identity(&database_c);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let epoch_keys_c = FakeEpochKeyStore::default();
    let transports = fake_transports("shared");

    let phrase = begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();

    join_with_recovery_phrase(
        &database_c,
        &identity_c,
        &epoch_keys_c,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    match database_c.enrollment_status().unwrap() {
        // C now trusts both the recovered roster (A) and itself.
        EnrollmentStatus::Enrolled { device_count, .. } => assert_eq!(device_count, 2),
        other => panic!("expected Enrolled, got {other:?}"),
    }

    // A's sweep discovers C's recovery-signed self-announcement and
    // trusts it without any staged confirmation step.
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    let roster = database_a.known_device_roster().unwrap();
    assert_eq!(roster.len(), 2);
    assert!(roster.iter().any(|(id, _)| *id == identity_c.device_id));
}

/// One simulated device with its own database, identity, and keychain.
struct Member {
    database: Database,
    identity: DeviceIdentity,
    epoch_keys: FakeEpochKeyStore,
}

impl Member {
    fn new() -> Self {
        let database = Database::open_memory();
        let identity = test_identity(&database);
        Self {
            database,
            identity,
            epoch_keys: FakeEpochKeyStore::default(),
        }
    }

    fn keys(&self) -> LocalKeys {
        local_keys_for(&self.database, &self.identity, &self.epoch_keys)
    }

    fn active_epoch(&self) -> u32 {
        self.database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT active_epoch FROM sync_spaces WHERE id=?1",
                params![SPACE_ID],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn write_snippet(&self, id: &str) {
        self.database
            .record_replicated_write(
                EntityType::Snippet,
                id,
                &fields(&["id", "name", "body", "createdAt"]),
                &snippet_payload(id, id),
            )
            .unwrap();
    }

    async fn push(&self, transports: &[Arc<dyn SyncTransport>]) {
        push_local_state(&self.database, &self.keys(), transports)
            .await
            .unwrap();
    }

    async fn pull(
        &self,
        transports: &[Arc<dyn SyncTransport>],
    ) -> crate::replicated_sync::PullOutcome {
        pull_from_transports(&self.database, &self.keys(), transports)
            .await
            .unwrap()
    }

    async fn sweep(&self, transports: &[Arc<dyn SyncTransport>]) {
        run_enrollment_sweep(&self.database, &self.identity, &self.epoch_keys, transports)
            .await
            .unwrap();
    }

    async fn rotate(&self, transports: &[Arc<dyn SyncTransport>]) {
        rotate_epoch(
            &self.database,
            &self.identity,
            &self.keys(),
            &self.epoch_keys,
            transports,
            None,
        )
        .await
        .unwrap();
    }

    fn snippet(&self, id: &str) -> Option<String> {
        self.database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT name FROM snippets WHERE id=?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
    }
}

/// A founding device that wrote under epoch 0, rotated twice, and wrote
/// under epoch 2.
async fn founder_with_history_across_rotations(transports: &[Arc<dyn SyncTransport>]) -> Member {
    let a = Member::new();
    begin_genesis(&a.database, &a.identity, &a.epoch_keys, transports, false)
        .await
        .unwrap();
    a.write_snippet("epoch-0");
    a.push(transports).await;
    a.rotate(transports).await;
    a.rotate(transports).await;
    assert_eq!(a.active_epoch(), 2);
    a.write_snippet("epoch-2");
    a.push(transports).await;
    a
}

#[tokio::test]
async fn a_device_approved_after_rotations_reads_history_from_every_epoch() {
    let transports = fake_transports("shared");
    let a = founder_with_history_across_rotations(&transports).await;

    let b = Member::new();
    publish_enrollment_request(&b.database, &b.identity, &transports)
        .await
        .unwrap();
    a.sweep(&transports).await;
    let pending = a.database.pending_incoming_enrollment_requests().unwrap();
    approve_enrollment_request(
        &a.database,
        &a.identity,
        &a.keys(),
        &pending[0].request_id,
        &transports,
    )
    .await
    .unwrap();
    b.sweep(&transports).await;
    let request_id: String = b
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT request_id FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    confirm_and_import_grant(&b.database, &b.identity, &b.epoch_keys, &request_id)
        .await
        .unwrap();

    assert_eq!(b.active_epoch(), 2);
    for epoch in 0..=2 {
        assert_eq!(
            b.epoch_keys.get(epoch),
            a.epoch_keys.get(epoch),
            "epoch {epoch}"
        );
    }
    let outcome = b.pull(&transports).await;
    assert_eq!(outcome.failed_transports, 0);
    assert_eq!(outcome.merged_states, 1);
    assert_eq!(b.snippet("epoch-0").as_deref(), Some("epoch-0"));
    assert_eq!(b.snippet("epoch-2").as_deref(), Some("epoch-2"));
}

#[tokio::test]
async fn a_grant_whose_earlier_keys_are_not_sealed_to_this_device_is_refused() {
    let transports = fake_transports("shared");
    let a = founder_with_history_across_rotations(&transports).await;
    let b = Member::new();
    publish_enrollment_request(&b.database, &b.identity, &transports)
        .await
        .unwrap();
    a.sweep(&transports).await;
    let pending = a.database.pending_incoming_enrollment_requests().unwrap();
    approve_enrollment_request(
        &a.database,
        &a.identity,
        &a.keys(),
        &pending[0].request_id,
        &transports,
    )
    .await
    .unwrap();
    b.sweep(&transports).await;

    // Swap one earlier key for a box sealed to someone else, re-signed
    // by the approver so only the sealing is wrong.
    let (request_id, grant_cbor): (String, Vec<u8>) = b
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT request_id, pending_grant_cbor FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let mut grant = decode_signed_enrollment_grant(&grant_cbor).unwrap().grant;
    grant.earlier_epoch_keys[0].sealed_key = ByteBuf::from(
        seal_to_recipient(
            &threestrands_sync_envelope::KemRecipient::new(
                [9u8; 32],
                mlkem_encapsulation_key_from_seed(&[9u8; 64]),
            ),
            &[1u8; 32],
        )
        .expect("stranger recipient is valid"),
    );
    let resigned = encode_signed_enrollment_grant(
        &sign_enrollment_grant(&a.identity.hybrid_signing_key(), grant).unwrap(),
    )
    .unwrap();
    b.database
        .test_connection()
        .unwrap()
        .execute("UPDATE replicated_sync_enrollment_requests SET pending_grant_cbor=?1 WHERE request_id=?2", params![resigned, request_id])
        .unwrap();

    assert!(
        confirm_and_import_grant(&b.database, &b.identity, &b.epoch_keys, &request_id)
            .await
            .is_err()
    );
    assert!(b.epoch_keys.get(2).is_none());
    assert!(!matches!(
        b.database.enrollment_status().unwrap(),
        EnrollmentStatus::Enrolled { .. }
    ));
}

#[tokio::test]
async fn a_recovery_phrase_join_after_rotations_adopts_the_newest_epoch_and_reads_every_one() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    a.write_snippet("epoch-0");
    a.push(&transports).await;
    a.rotate(&transports).await;
    a.rotate(&transports).await;
    a.write_snippet("epoch-2");
    a.push(&transports).await;

    let c = Member::new();
    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    assert_eq!(c.active_epoch(), 2);
    for epoch in 0..=2 {
        assert_eq!(
            c.epoch_keys.get(epoch),
            a.epoch_keys.get(epoch),
            "epoch {epoch}"
        );
    }
    let outcome = c.pull(&transports).await;
    assert_eq!(outcome.failed_transports, 0);
    assert_eq!(c.snippet("epoch-0").as_deref(), Some("epoch-0"));
    assert_eq!(c.snippet("epoch-2").as_deref(), Some("epoch-2"));
}

#[tokio::test]
async fn a_recovery_join_waits_until_every_epochs_rotation_has_arrived() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    a.rotate(&transports).await;
    a.rotate(&transports).await;
    a.write_snippet("epoch-2");
    a.push(&transports).await;

    let mut rotations: std::collections::BTreeMap<u32, (String, Vec<u8>)> =
        std::collections::BTreeMap::new();
    let page = transports[0].scan(None).await.unwrap().unwrap();
    for locator in page.objects {
        let bytes = transports[0].get_object(&locator.cid).await.unwrap();
        if let Ok(signed) = decode_signed_key_rotation(&bytes) {
            rotations.insert(signed.rotation.key_epoch, (locator.cid.0, bytes));
        }
    }
    assert_eq!(rotations.keys().copied().collect::<Vec<_>>(), vec![0, 1, 2]);
    let hide = |epoch: u32| {
        let transport = transports[0].clone();
        let cid = rotations[&epoch].0.clone();
        async move { transport.delete_object(&TransportCid(cid)).await.unwrap() }
    };
    let restore = |epoch: u32| {
        let transport = transports[0].clone();
        let (cid, bytes) = rotations[&epoch].clone();
        async move {
            transport
                .put_object(&TransportCid(cid), &bytes)
                .await
                .unwrap()
        }
    };

    // A gap in the middle.
    hide(1).await;
    let c = Member::new();
    let refused = join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await;
    assert!(matches!(
        refused.unwrap_err(),
        EnrollmentError::RecoveryIncomplete
    ));
    restore(1).await;

    // The newest rotation missing, while A's head already says epoch 2.
    hide(2).await;
    let refused = join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await;
    assert!(matches!(
        refused.unwrap_err(),
        EnrollmentError::RecoveryIncomplete
    ));
    assert!(
        c.epoch_keys.get(0).is_none(),
        "a refused join stores no keys"
    );
    restore(2).await;

    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    assert_eq!(c.active_epoch(), 2);
    c.pull(&transports).await;
    assert_eq!(c.snippet("epoch-2").as_deref(), Some("epoch-2"));
}

#[tokio::test]
async fn a_member_offline_across_a_rotation_catches_up_on_events_from_before_it() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let c = Member::new();
    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    a.sweep(&transports).await;

    // While C is away, A writes, rotates, and writes again.
    a.write_snippet("before-rotation");
    a.push(&transports).await;
    a.rotate(&transports).await;
    a.write_snippet("after-rotation");
    a.push(&transports).await;

    c.sweep(&transports).await;
    assert_eq!(c.active_epoch(), 1);
    let outcome = c.pull(&transports).await;
    assert_eq!(outcome.failed_transports, 0);
    assert_eq!(outcome.merged_states, 1);
    assert_eq!(
        c.snippet("before-rotation").as_deref(),
        Some("before-rotation")
    );
    assert_eq!(
        c.snippet("after-rotation").as_deref(),
        Some("after-rotation")
    );
}

#[tokio::test]
async fn a_member_a_rotation_was_never_sealed_to_catches_up_from_a_peer() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let c = Member::new();
    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();

    // A rotates before hearing that C joined, so the new key isn't
    // sealed to C, and writes under it.
    a.rotate(&transports).await;
    a.write_snippet("after-rotation");
    a.push(&transports).await;
    c.sweep(&transports).await;
    assert_eq!(c.active_epoch(), 0);
    assert!(c.epoch_keys.get(1).is_none());
    c.push(&transports).await;
    assert_eq!(
        c.pull(&transports).await.failed_transports,
        1,
        "C can't open A's snapshot yet"
    );

    // A learns of C, sees C's head still on epoch 0, and shares its keys.
    a.sweep(&transports).await;
    a.pull(&transports).await;
    assert_eq!(
        share_keys_with_lagging_peers(&a.database, &a.keys(), &transports)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        share_keys_with_lagging_peers(&a.database, &a.keys(), &transports)
            .await
            .unwrap(),
        0,
        "once per epoch"
    );

    c.sweep(&transports).await;
    assert_eq!(c.active_epoch(), 1);
    assert_eq!(c.epoch_keys.get(1), a.epoch_keys.get(1));
    let outcome = c.pull(&transports).await;
    assert_eq!((outcome.merged_states, outcome.failed_transports), (1, 0));
    assert_eq!(
        c.snippet("after-rotation").as_deref(),
        Some("after-rotation")
    );
}

#[tokio::test]
async fn concurrent_rotations_to_the_same_epoch_converge_on_a_fresh_epoch_without_the_revoked_device(
) {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let b = Member::new();
    join_with_recovery_phrase(
        &b.database,
        &b.identity,
        &b.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    let x = Member::new();
    join_with_recovery_phrase(
        &x.database,
        &x.identity,
        &x.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    for member in [&a, &b, &x] {
        member.sweep(&transports).await;
    }
    let start = a.active_epoch();
    assert_eq!(b.active_epoch(), start);

    // A revokes X while B, not having seen that yet, rotates too: both
    // create the same epoch number under different keys, and B's key is
    // sealed to X.
    let x_hex = encode_id(x.identity.device_id.as_bytes());
    rotate_epoch(
        &a.database,
        &a.identity,
        &a.keys(),
        &a.epoch_keys,
        &transports,
        Some(&x_hex),
    )
    .await
    .unwrap();
    b.rotate(&transports).await;
    let collided = start + 1;
    let a_key = a.epoch_keys.get(collided).unwrap();
    let b_key = b.epoch_keys.get(collided).unwrap();
    assert_ne!(a_key, b_key);

    let a_resolves = run_enrollment_sweep(&a.database, &a.identity, &a.epoch_keys, &transports)
        .await
        .unwrap();
    let b_resolves = run_enrollment_sweep(&b.database, &b.identity, &b.epoch_keys, &transports)
        .await
        .unwrap();
    assert!(
        a_resolves != b_resolves,
        "exactly one initiator resolves the collision"
    );
    // Neither device swaps its key for the other's.
    assert_eq!(a.epoch_keys.get(collided), Some(a_key));
    assert_eq!(b.epoch_keys.get(collided), Some(b_key));
    // A sweep without a rotation in between still asks to resolve it.
    let resolver = if a_resolves { &a } else { &b };
    assert!(run_enrollment_sweep(
        &resolver.database,
        &resolver.identity,
        &resolver.epoch_keys,
        &transports
    )
    .await
    .unwrap());

    resolver.rotate(&transports).await;
    assert!(!run_enrollment_sweep(
        &resolver.database,
        &resolver.identity,
        &resolver.epoch_keys,
        &transports
    )
    .await
    .unwrap());
    for member in [&a, &b, &x] {
        member.sweep(&transports).await;
    }
    let fresh = collided + 1;
    assert_eq!(a.active_epoch(), fresh);
    assert_eq!(b.active_epoch(), fresh);
    assert!(a.epoch_keys.get(fresh).is_some());
    assert_eq!(a.epoch_keys.get(fresh), b.epoch_keys.get(fresh));
    assert!(
        x.epoch_keys.get(fresh).is_none(),
        "the revoked device never receives the fresh key"
    );

    // Data written under the fresh epoch reaches the other device.
    a.write_snippet("after-collision");
    a.push(&transports).await;
    b.pull(&transports).await;
    assert_eq!(
        b.snippet("after-collision").as_deref(),
        Some("after-collision")
    );
}

#[tokio::test]
async fn rotating_from_stale_keys_is_refused_without_touching_the_newer_epoch() {
    let transports = fake_transports("shared");
    let a = Member::new();
    begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let stale = a.keys();
    a.rotate(&transports).await;
    let current = a.active_epoch();
    let current_key = a.epoch_keys.get(current);

    let error = rotate_epoch(
        &a.database,
        &a.identity,
        &stale,
        &a.epoch_keys,
        &transports,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, EnrollmentError::EpochChanged), "{error}");
    assert_eq!(a.active_epoch(), current);
    assert_eq!(a.epoch_keys.get(current), current_key);
}

/// Callers branch on the failure category, never on message text: a
/// malformed id, a request that is gone, a recovery phrase that doesn't
/// parse, and a keychain refusal each arrive as their own variant.
#[tokio::test]
async fn enrollment_failures_keep_their_category() {
    let transports = fake_transports("shared");
    let a = Member::new();
    begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();

    let error = rotate_epoch(
        &a.database,
        &a.identity,
        &a.keys(),
        &a.epoch_keys,
        &transports,
        Some("not-hex"),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, EnrollmentError::MalformedId(_)), "{error}");

    let error = reject_enrollment_request(
        &a.database,
        &a.identity,
        &encode_id(&random_id()),
        &transports,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, EnrollmentError::RequestNotPending),
        "{error}"
    );
    assert_eq!(String::from(error), "This request is no longer pending.");

    let b = Member::new();
    let error = join_with_recovery_phrase(
        &b.database,
        &b.identity,
        &b.epoch_keys,
        "not a phrase",
        &transports,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, EnrollmentError::InvalidRecoveryPhrase(_)),
        "{error}"
    );

    struct RefusingKeychain;
    impl EpochKeyStore for RefusingKeychain {
        fn store(&self, _: u32, _: &[u8; 32]) -> EnrollmentResult<()> {
            Err(EnrollmentError::Keychain("keychain locked".to_string()))
        }
        fn load(&self, _: u32) -> EnrollmentResult<Option<[u8; 32]>> {
            Ok(None)
        }
    }
    let c = Member::new();
    let error = begin_genesis(
        &c.database,
        &c.identity,
        &RefusingKeychain,
        &fake_transports("other"),
        false,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, EnrollmentError::Keychain(_)), "{error}");
}

/// Settings shows these sentences verbatim, and the shared constants are
/// still what each refusal displays.
#[test]
fn refusals_display_the_sentences_settings_shows() {
    assert_eq!(
        EnrollmentError::LegacySpace.to_string(),
        LEGACY_SPACE_REFUSAL
    );
    assert_eq!(
        EnrollmentError::ExistingSpace.to_string(),
        EXISTING_SPACE_REFUSAL
    );
    assert_eq!(
        EnrollmentError::RecoveryIncomplete.to_string(),
        RECOVERY_INCOMPLETE
    );
    assert_eq!(
        EnrollmentError::InvitationNotFound.to_string(),
        join_codes::INVITATION_NOT_FOUND
    );
    assert_eq!(
        EnrollmentError::CredentialsRejected.to_string(),
        join_codes::CREDENTIALS_REJECTED
    );
    assert_eq!(
        EnrollmentError::StorageUnreachable.to_string(),
        join_codes::STORAGE_UNREACHABLE
    );
    assert_eq!(
        EnrollmentError::HistoryLimitReached.to_string(),
        format!(
            "This sync group has changed its keys more than {MAX_EARLIER_EPOCH_KEYS} times, so it can't hand its history to a new device. Create a new sync group instead."
        )
    );
}

#[test]
fn a_peer_key_never_replaces_a_different_key_held_for_the_same_epoch() {
    let store = FakeEpochKeyStore::default();
    assert!(adopt_epoch_key(&store, 3, &[1; 32]).unwrap());
    assert!(adopt_epoch_key(&store, 3, &[1; 32]).unwrap());
    assert!(!adopt_epoch_key(&store, 3, &[2; 32]).unwrap());
    assert_eq!(store.get(3), Some([1; 32]));
}

#[tokio::test]
async fn a_stale_roster_cannot_reactivate_a_revoked_device() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let b = Member::new();
    join_with_recovery_phrase(
        &b.database,
        &b.identity,
        &b.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    let c = Member::new();
    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    a.sweep(&transports).await;
    c.sweep(&transports).await;
    let b_hex = encode_id(b.identity.device_id.as_bytes());
    let status_on_c = || -> String {
        c.database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT status FROM sync_devices WHERE device_id=?1",
                params![b_hex],
                |row| row.get(0),
            )
            .unwrap()
    };
    // A roster snapshot taken while B was still active.
    let stale_roster = a.database.full_roster_snapshot().unwrap();
    assert!(stale_roster
        .iter()
        .any(|entry| entry.device_id == b.identity.device_id && entry.status == "active"));

    rotate_epoch(
        &a.database,
        &a.identity,
        &a.keys(),
        &a.epoch_keys,
        &transports,
        Some(&b_hex),
    )
    .await
    .unwrap();
    c.sweep(&transports).await;
    assert_eq!(status_on_c(), "revoked");

    // A lagging key share from A, still carrying the pre-revocation
    // roster, reaches C after the revocation.
    let keys = a.keys();
    let c_recipient = threestrands_sync_envelope::KemRecipient::new(
        x25519_public_bytes(&c.identity.x25519_secret),
        c.identity.mlkem_public,
    );
    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) =
        a.database.recovery_public_keys().unwrap().unwrap();
    let lagging = sign_enrollment_grant(
        &a.identity.hybrid_signing_key(),
        EnrollmentGrant {
            request_id: RequestId::from_bytes(random_id()),
            approver_device_id: a.identity.device_id,
            signed_by_recovery: false,
            key_epoch: a.active_epoch(),
            sealed_epoch_key: ByteBuf::from(
                seal_to_recipient(&c_recipient, &a.epoch_keys.get(a.active_epoch()).unwrap())
                    .expect("C's hybrid recipient is valid"),
            ),
            roster: stale_roster,
            recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
            recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
            recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
            recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
            created_at_ms: now_ms(),
            earlier_epoch_keys: seal_earlier_epoch_keys(&keys, &c_recipient).unwrap(),
        },
    )
    .unwrap();
    assert!(matches!(
        apply_key_share(
            &c.database,
            &c.identity,
            &c.epoch_keys,
            &lagging,
            "lagging-share"
        )
        .unwrap(),
        KeyShare::Applied
    ));
    assert_eq!(status_on_c(), "revoked");
    assert!(!c
        .database
        .full_roster_snapshot()
        .unwrap()
        .iter()
        .any(|entry| entry.device_id == b.identity.device_id && entry.status == "active"));
}

#[tokio::test]
async fn a_key_share_from_a_revoked_or_unknown_member_is_not_applied() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let c = Member::new();
    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    a.sweep(&transports).await;
    a.rotate(&transports).await;
    // A share signed by a stranger, sealed to C, carrying a made-up key.
    let stranger = threestrands_sync_envelope::HybridSigningKey::generate();
    let c_recipient = threestrands_sync_envelope::KemRecipient::new(
        x25519_public_bytes(&c.identity.x25519_secret),
        c.identity.mlkem_public,
    );
    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) =
        a.database.recovery_public_keys().unwrap().unwrap();
    let forged = sign_enrollment_grant(
        &stranger,
        EnrollmentGrant {
            request_id: RequestId::from_bytes(random_id()),
            approver_device_id: threestrands_sync_envelope::DeviceId::from_bytes([0x5a; 16]),
            signed_by_recovery: false,
            key_epoch: 7,
            sealed_epoch_key: ByteBuf::from(
                seal_to_recipient(&c_recipient, &[0x42; 32]).expect("C's recipient is valid"),
            ),
            roster: vec![],
            recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
            recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
            recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
            recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
            created_at_ms: now_ms(),
            earlier_epoch_keys: vec![],
        },
    )
    .unwrap();
    assert!(matches!(
        apply_key_share(
            &c.database,
            &c.identity,
            &c.epoch_keys,
            &forged,
            "forged-unknown"
        )
        .unwrap(),
        KeyShare::UnknownSender
    ));
    publish_to_all(
        &transports,
        &encode_signed_enrollment_grant(&forged).unwrap(),
    )
    .await;
    c.sweep(&transports).await;
    assert!(c.epoch_keys.get(7).is_none());
    assert_eq!(c.active_epoch(), 1, "the real rotation still applies");

    // A share that claims to come from A, a trusted active member, but is
    // signed by a different key fails signature verification and is
    // deliberately consumed without applying anything.
    let a_status: String = c
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT status FROM sync_devices WHERE device_id=?1",
            params![encode_id(a.identity.device_id.as_bytes())],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(a_status, "active");
    let impersonating = sign_enrollment_grant(
        &stranger,
        EnrollmentGrant {
            request_id: RequestId::from_bytes(random_id()),
            approver_device_id: a.identity.device_id,
            signed_by_recovery: false,
            key_epoch: 8,
            sealed_epoch_key: ByteBuf::from(
                seal_to_recipient(&c_recipient, &[0x44; 32]).expect("C's recipient is valid"),
            ),
            roster: vec![],
            recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
            recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
            recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
            recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
            created_at_ms: now_ms(),
            earlier_epoch_keys: vec![],
        },
    )
    .unwrap();
    assert!(verify_enrollment_grant(&a.identity.hybrid_verifying_key(), &impersonating).is_err());
    assert!(matches!(
        apply_key_share(
            &c.database,
            &c.identity,
            &c.epoch_keys,
            &impersonating,
            "forged-impersonating"
        )
        .unwrap(),
        KeyShare::Applied
    ));
    assert!(c.epoch_keys.get(8).is_none());
    assert_eq!(c.active_epoch(), 1);
    publish_to_all(
        &transports,
        &encode_signed_enrollment_grant(&impersonating).unwrap(),
    )
    .await;
    c.sweep(&transports).await;
    assert!(c.epoch_keys.get(8).is_none());
    assert_eq!(c.active_epoch(), 1);

    // A share from a member C has since revoked is ignored too.
    let shared_before_revocation = {
        let keys = a.keys();
        let recipient = c_recipient;
        sign_enrollment_grant(
            &a.identity.hybrid_signing_key(),
            EnrollmentGrant {
                request_id: RequestId::from_bytes(random_id()),
                approver_device_id: a.identity.device_id,
                signed_by_recovery: false,
                key_epoch: 9,
                sealed_epoch_key: ByteBuf::from(
                    seal_to_recipient(&recipient, &[0x43; 32]).expect("C's recipient is valid"),
                ),
                roster: vec![],
                recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
                recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
                recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
                recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
                created_at_ms: now_ms(),
                earlier_epoch_keys: seal_earlier_epoch_keys(&keys, &recipient).unwrap(),
            },
        )
        .unwrap()
    };
    c.database
        .revoke_device(a.identity.device_id.as_bytes())
        .unwrap();
    publish_to_all(
        &transports,
        &encode_signed_enrollment_grant(&shared_before_revocation).unwrap(),
    )
    .await;
    c.sweep(&transports).await;
    assert!(c.epoch_keys.get(9).is_none());
}

#[tokio::test]
async fn meeting_an_older_rotation_after_a_newer_one_never_moves_the_active_epoch_back() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let c = Member::new();
    join_with_recovery_phrase(
        &c.database,
        &c.identity,
        &c.epoch_keys,
        &phrase,
        &transports,
    )
    .await
    .unwrap();
    a.sweep(&transports).await;
    a.rotate(&transports).await;
    a.rotate(&transports).await;

    let rotation_cids: Vec<String> = {
        let connection = a.database.test_connection().unwrap();
        let mut statement = connection
            .prepare("SELECT cid FROM sync_control_objects_seen WHERE object_kind='key_rotation'")
            .unwrap();
        let rows = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<String>, _>>()
            .unwrap();
        rows
    };
    let mut rotations = Vec::new();
    for cid in rotation_cids {
        let bytes = transports[0]
            .get_object(&TransportCid(cid.clone()))
            .await
            .unwrap();
        rotations.push((decode_signed_key_rotation(&bytes).unwrap(), cid));
    }
    rotations.sort_by_key(|(signed, _)| std::cmp::Reverse(signed.rotation.key_epoch));
    for (signed, cid) in rotations {
        assert!(matches!(
            apply_incoming_rotation(&c.database, &c.identity, &c.epoch_keys, signed, &cid).unwrap(),
            RotationOutcome::Done
        ));
    }
    assert_eq!(c.active_epoch(), 2);
    assert_eq!(c.epoch_keys.get(1), a.epoch_keys.get(1));
    assert_eq!(c.epoch_keys.get(2), a.epoch_keys.get(2));
}

// ===================== Recovery joins trust only the chain =====================

/// Every key rotation on the transport, with its CID.
async fn rotations_on(transport: &Arc<dyn SyncTransport>) -> Vec<(String, SignedKeyRotation)> {
    let mut found = Vec::new();
    let page = transport.scan(None).await.unwrap().unwrap();
    for locator in page.objects {
        let bytes = transport.get_object(&locator.cid).await.unwrap();
        if let Ok(signed) = decode_signed_key_rotation(&bytes) {
            found.push((locator.cid.0, signed));
        }
    }
    found
}

async fn rotation_at(
    transport: &Arc<dyn SyncTransport>,
    key_epoch: u32,
) -> (String, SignedKeyRotation) {
    let mut at_epoch: Vec<_> = rotations_on(transport)
        .await
        .into_iter()
        .filter(|(_, signed)| signed.rotation.key_epoch == key_epoch)
        .collect();
    assert_eq!(at_epoch.len(), 1, "one rotation at epoch {key_epoch}");
    at_epoch.remove(0)
}

/// Someone who can write to the connector but was never a member: it has
/// its own device key and sees every rotation's cleartext, including the
/// recovery public keys, but holds no epoch key and not the phrase.
struct Intruder {
    signing_key: threestrands_sync_envelope::HybridSigningKey,
    x25519_secret: [u8; 32],
    mlkem_seed: [u8; 64],
    device_id: EnvelopeDeviceId,
}

impl Intruder {
    fn new() -> Self {
        let mut x25519_secret = [0u8; 32];
        rand::Rng::fill_bytes(
            &mut threestrands_sync_envelope::os_rng(),
            &mut x25519_secret,
        );
        Self {
            signing_key: threestrands_sync_envelope::HybridSigningKey::generate(),
            x25519_secret,
            mlkem_seed: generate_mlkem_seed(),
            device_id: EnvelopeDeviceId::from_bytes(random_id()),
        }
    }

    fn roster_entry(&self) -> RosterEntry {
        let vk = self.signing_key.verifying_key();
        RosterEntry {
            device_id: self.device_id,
            ed25519_public: ByteBuf::from(vk.ed25519().to_bytes().to_vec()),
            x25519_public: ByteBuf::from(x25519_public_bytes(&self.x25519_secret).to_vec()),
            mlkem_public: ByteBuf::from(
                mlkem_encapsulation_key_from_seed(&self.mlkem_seed).to_vec(),
            ),
            mldsa_public: ByteBuf::from(vk.mldsa_bytes().to_vec()),
            status: "active".to_string(),
        }
    }

    fn device_id_hex(&self) -> String {
        encode_id(self.device_id.as_bytes())
    }

    /// A rotation it signs as initiator, adding itself to `roster`, sealing
    /// a key of its choosing to the recovery hybrid keys and itself, and
    /// carrying `recovery_*` as its recovery keys.
    fn forge(
        &self,
        key_epoch: u32,
        mut roster: Vec<RosterEntry>,
        recovery: (
            [u8; 32],
            [u8; 32],
            [u8; MLKEM_PUBLIC_KEY_LEN],
            [u8; threestrands_sync_envelope::limits::MLDSA_PUBLIC_KEY_LEN],
        ),
        created_at_ms: i64,
        proof: RotationProof<'_>,
    ) -> SignedKeyRotation {
        roster.push(self.roster_entry());
        let chosen_key = [0x66u8; 32];
        let self_recipient = threestrands_sync_envelope::KemRecipient::new(
            x25519_public_bytes(&self.x25519_secret),
            mlkem_encapsulation_key_from_seed(&self.mlkem_seed),
        );
        let recovery_recipient =
            threestrands_sync_envelope::KemRecipient::new(recovery.1, recovery.2);
        sign_key_rotation(
            &self.signing_key,
            KeyRotation {
                key_epoch,
                initiator_device_id: self.device_id,
                roster,
                sealed_stanzas: vec![
                    ByteBuf::from(
                        seal_to_recipient(&self_recipient, &chosen_key)
                            .expect("intruder self recipient is valid"),
                    ),
                    ByteBuf::from(
                        seal_to_recipient(&recovery_recipient, &chosen_key)
                            .expect("recovery recipient is valid"),
                    ),
                ],
                recovery_ed25519_public: ByteBuf::from(recovery.0.to_vec()),
                recovery_x25519_public: ByteBuf::from(recovery.1.to_vec()),
                recovery_mlkem_public: ByteBuf::from(recovery.2.to_vec()),
                recovery_mldsa_public: ByteBuf::from(recovery.3.to_vec()),
                created_at_ms,
            },
            proof,
        )
        .unwrap()
    }

    /// A rotation it can make for `key_epoch` without any group secret:
    /// the real recovery keys, a stanza sealed to the real recovery keys, and
    /// a link made with a key it guessed.
    fn forge_successor(
        &self,
        key_epoch: u32,
        roster: Vec<RosterEntry>,
        recovery: (
            [u8; 32],
            [u8; 32],
            [u8; MLKEM_PUBLIC_KEY_LEN],
            [u8; threestrands_sync_envelope::limits::MLDSA_PUBLIC_KEY_LEN],
        ),
        created_at_ms: i64,
    ) -> SignedKeyRotation {
        self.forge(
            key_epoch,
            roster,
            recovery,
            created_at_ms,
            RotationProof::Successor {
                previous_k_epoch: &[0x55u8; 32],
            },
        )
    }

    /// Publishes a head claiming it is still on epoch 0, the way a lagging
    /// member would ask for key catch-up.
    async fn publish_lagging_head(&self, transports: &[Arc<dyn SyncTransport>]) {
        let head = sign_device_head(
            &self.signing_key,
            DeviceHead {
                sync_space_id: SPACE_ID.as_bytes().to_vec(),
                device_id: self.device_id,
                epoch: 0,
                state_sequence: 1,
                state_cid: Some(compute_cid(b"the intruder's state")),
                published_at_ms: now_ms(),
            },
        )
        .unwrap();
        for transport in transports {
            transport.publish_head(&head).await.unwrap();
        }
    }

    /// Whether any grant or rotation on the transport opens with its keys.
    async fn received_any_key(&self, transport: &Arc<dyn SyncTransport>) -> bool {
        let page = transport.scan(None).await.unwrap().unwrap();
        for locator in page.objects {
            let bytes = transport.get_object(&locator.cid).await.unwrap();
            if let Ok(signed) = decode_signed_enrollment_grant(&bytes) {
                if try_open_sealed_box(
                    &self.x25519_secret,
                    &self.mlkem_seed,
                    &signed.grant.sealed_epoch_key,
                )
                .is_some()
                {
                    return true;
                }
            }
            if let Ok(signed) = decode_signed_key_rotation(&bytes) {
                // Its own forgeries open, of course; only members' count.
                if signed.rotation.initiator_device_id != self.device_id
                    && signed.rotation.sealed_stanzas.iter().any(|stanza| {
                        try_open_sealed_box(&self.x25519_secret, &self.mlkem_seed, stanza).is_some()
                    })
                {
                    return true;
                }
            }
        }
        false
    }
}

/// The recovery-signed announcement `device` published when it joined.
async fn recovery_announcement_of(
    transport: &Arc<dyn SyncTransport>,
    device: &DeviceIdentity,
) -> SignedEnrollmentGrant {
    let page = transport.scan(None).await.unwrap().unwrap();
    for locator in page.objects {
        let bytes = transport.get_object(&locator.cid).await.unwrap();
        if let Ok(signed) = decode_signed_enrollment_grant(&bytes) {
            if signed.grant.signed_by_recovery
                && signed.grant.approver_device_id == device.device_id
            {
                return signed;
            }
        }
    }
    panic!("no recovery announcement from this device");
}

/// A founder at epoch 2 that has published a head there, and its phrase.
async fn founder_at_epoch_two(transports: &[Arc<dyn SyncTransport>]) -> (Member, String) {
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, transports, false)
        .await
        .unwrap();
    a.write_snippet("epoch-0");
    a.push(transports).await;
    a.rotate(transports).await;
    a.rotate(transports).await;
    a.write_snippet("epoch-2");
    a.push(transports).await;
    assert_eq!(a.active_epoch(), 2);
    (a, phrase)
}

fn recovery_keys_of(
    member: &Member,
) -> (
    [u8; 32],
    [u8; 32],
    [u8; MLKEM_PUBLIC_KEY_LEN],
    [u8; threestrands_sync_envelope::limits::MLDSA_PUBLIC_KEY_LEN],
) {
    member.database.recovery_public_keys().unwrap().unwrap()
}

async fn recover(
    member: &Member,
    phrase: &str,
    transports: &[Arc<dyn SyncTransport>],
) -> EnrollmentResult<()> {
    join_with_recovery_phrase(
        &member.database,
        &member.identity,
        &member.epoch_keys,
        phrase,
        transports,
    )
    .await
}

/// After `c` recovered next to `intruder`'s forgeries: `c` holds the real
/// chain's keys and roster, its announcement leaves the intruder out, and
/// no member ever hands the intruder a key.
async fn assert_recovered_the_real_chain(
    a: &Member,
    c: &Member,
    intruder: &Intruder,
    transports: &[Arc<dyn SyncTransport>],
) {
    assert_eq!(c.active_epoch(), a.active_epoch());
    for epoch in 0..=a.active_epoch() {
        assert_eq!(
            c.epoch_keys.get(epoch),
            a.epoch_keys.get(epoch),
            "epoch {epoch}"
        );
    }
    assert!(!c.database.device_known(&intruder.device_id_hex()).unwrap());
    assert_eq!(
        c.database.recovery_public_keys().unwrap(),
        Some(recovery_keys_of(a))
    );
    let announcement = recovery_announcement_of(&transports[0], &c.identity).await;
    assert!(announcement
        .grant
        .roster
        .iter()
        .all(|entry| entry.device_id != intruder.device_id));
    assert_eq!(
        announcement.grant.recovery_x25519_public.as_slice(),
        recovery_keys_of(a).1
    );

    // The members carry on, and the intruder asks to be caught up.
    intruder.publish_lagging_head(transports).await;
    for member in [a, c] {
        member.sweep(transports).await;
        member.pull(transports).await;
        share_keys_with_lagging_peers(&member.database, &member.keys(), transports)
            .await
            .unwrap();
        assert!(!member
            .database
            .device_known(&intruder.device_id_hex())
            .unwrap());
    }
    assert_eq!(c.snippet("epoch-0").as_deref(), Some("epoch-0"));
    assert_eq!(c.snippet("epoch-2").as_deref(), Some("epoch-2"));
    assert!(!intruder.received_any_key(&transports[0]).await);
}

#[tokio::test]
async fn a_recovery_join_ignores_a_rotation_planted_after_the_newest_epoch() {
    let transports = fake_transports("shared");
    let (a, phrase) = founder_at_epoch_two(&transports).await;
    let intruder = Intruder::new();
    let (_, latest) = rotation_at(&transports[0], 2).await;
    // Sealed to the recovery key, so it opens with the phrase exactly like
    // the real ones do; before protocol 4 that was enough to be trusted.
    let forged = intruder.forge_successor(
        3,
        latest.rotation.roster.clone(),
        recovery_keys_of(&a),
        now_ms(),
    );
    publish_to_all(&transports, &encode_signed_key_rotation(&forged).unwrap()).await;

    let c = Member::new();
    recover(&c, &phrase, &transports).await.unwrap();
    assert_recovered_the_real_chain(&a, &c, &intruder, &transports).await;
    assert_eq!(c.epoch_keys.get(3), None);
}

/// A forgery at an epoch the group already has, whichever side of the real
/// rotation's content address it lands on: before protocol 4 the first one
/// scanned won.
#[tokio::test]
async fn a_recovery_join_ignores_a_rotation_competing_with_a_real_one() {
    for forgery_sorts_first in [true, false] {
        let transports = fake_transports("shared");
        let (a, phrase) = founder_at_epoch_two(&transports).await;
        let intruder = Intruder::new();
        for epoch in [1, 2] {
            let (real_cid, real) = rotation_at(&transports[0], epoch).await;
            let mut created_at_ms = real.rotation.created_at_ms;
            let forged = loop {
                let forged = intruder.forge_successor(
                    epoch,
                    real.rotation.roster.clone(),
                    recovery_keys_of(&a),
                    created_at_ms,
                );
                let cid = compute_cid(&encode_signed_key_rotation(&forged).unwrap());
                if (cid < real_cid) == forgery_sorts_first {
                    break forged;
                }
                created_at_ms += 1;
            };
            publish_to_all(&transports, &encode_signed_key_rotation(&forged).unwrap()).await;
        }

        let c = Member::new();
        recover(&c, &phrase, &transports).await.unwrap();
        assert_recovered_the_real_chain(&a, &c, &intruder, &transports).await;
    }
}

#[tokio::test]
async fn a_recovery_join_needs_a_genesis_anchored_by_the_phrase() {
    let transports = fake_transports("shared");
    let (a, phrase) = founder_at_epoch_two(&transports).await;
    let intruder = Intruder::new();
    let recovery = recovery_keys_of(&a);
    // A genesis "anchored" by the intruder's own key, sealed to the real
    // recovery key and naming the real recovery keys.
    let forged_genesis = intruder.forge(
        0,
        vec![],
        recovery,
        now_ms(),
        RotationProof::Genesis {
            recovery_signing_key: &intruder.signing_key,
        },
    );
    publish_to_all(
        &transports,
        &encode_signed_key_rotation(&forged_genesis).unwrap(),
    )
    .await;
    let c = Member::new();
    recover(&c, &phrase, &transports).await.unwrap();
    assert_recovered_the_real_chain(&a, &c, &intruder, &transports).await;

    // With the real genesis gone, nothing is anchored and nothing is joined.
    let transports = fake_transports("alone");
    let (a, phrase) = founder_at_epoch_two(&transports).await;
    let (genesis_cid, _) = rotation_at(&transports[0], 0).await;
    transports[0]
        .delete_object(&TransportCid(genesis_cid))
        .await
        .unwrap();
    let forged_genesis = intruder.forge(
        0,
        vec![],
        recovery_keys_of(&a),
        now_ms(),
        RotationProof::Genesis {
            recovery_signing_key: &intruder.signing_key,
        },
    );
    publish_to_all(
        &transports,
        &encode_signed_key_rotation(&forged_genesis).unwrap(),
    )
    .await;
    let d = Member::new();
    assert!(matches!(
        recover(&d, &phrase, &transports).await.unwrap_err(),
        EnrollmentError::NoRecoverableRotation
    ));
    assert!(
        d.epoch_keys.get(0).is_none(),
        "a refused join stores no keys"
    );
    assert!(matches!(
        d.database.enrollment_status().unwrap(),
        EnrollmentStatus::NotStarted
    ));
}

/// Two genesis rotations both anchored by the phrase can only exist if the
/// phrase itself leaked. Neither is picked.
#[tokio::test]
async fn a_recovery_join_refuses_two_genesis_rotations_anchored_by_the_phrase() {
    let transports = fake_transports("shared");
    let (a, phrase) = founder_at_epoch_two(&transports).await;
    let seed = threestrands_sync_envelope::recovery_seed_from_phrase(&phrase).unwrap();
    let recovery_signing_key = threestrands_sync_envelope::recovery_hybrid_signing_key(&seed);
    let intruder = Intruder::new();
    let second = intruder.forge(
        0,
        vec![],
        recovery_keys_of(&a),
        now_ms(),
        RotationProof::Genesis {
            recovery_signing_key: &recovery_signing_key,
        },
    );
    publish_to_all(&transports, &encode_signed_key_rotation(&second).unwrap()).await;
    let c = Member::new();
    assert!(matches!(
        recover(&c, &phrase, &transports).await.unwrap_err(),
        EnrollmentError::AmbiguousRecoveryGroup
    ));
    assert!(c.epoch_keys.get(0).is_none());
}

/// A rotation naming recovery keys other than the phrase's is ignored even
/// when it links correctly, and the recovering device keeps the phrase's
/// keys rather than any rotation's.
#[tokio::test]
async fn a_recovery_join_ignores_a_rotation_with_substituted_recovery_keys() {
    let transports = fake_transports("shared");
    let (a, phrase) = founder_at_epoch_two(&transports).await;
    let intruder = Intruder::new();
    let intruder_seed = generate_recovery_seed();
    let intruder_recovery = (
        threestrands_sync_envelope::recovery_ed25519_signing_key(&intruder_seed)
            .verifying_key()
            .to_bytes(),
        X25519PublicKey::from(&threestrands_sync_envelope::recovery_x25519_secret(
            &intruder_seed,
        ))
        .to_bytes(),
        mlkem_encapsulation_key_from_seed(&threestrands_sync_envelope::recovery_mlkem_seed(
            &intruder_seed,
        )),
        threestrands_sync_envelope::mldsa_verifying_key_from_seed(
            &threestrands_sync_envelope::recovery_mldsa_seed(&intruder_seed),
        ),
    );
    let (_, latest) = rotation_at(&transports[0], 2).await;
    // Linked with the real K_2, as if a member had made it, so only the
    // recovery-key check stands in its way.
    let substituted = intruder.forge(
        3,
        latest.rotation.roster.clone(),
        intruder_recovery,
        now_ms(),
        RotationProof::Successor {
            previous_k_epoch: &a.epoch_keys.get(2).unwrap(),
        },
    );
    publish_to_all(
        &transports,
        &encode_signed_key_rotation(&substituted).unwrap(),
    )
    .await;

    let c = Member::new();
    recover(&c, &phrase, &transports).await.unwrap();
    assert_ne!(
        Some(intruder_recovery),
        c.database.recovery_public_keys().unwrap()
    );
    assert_recovered_the_real_chain(&a, &c, &intruder, &transports).await;
}

/// The newest rotation replaced by one whose link is missing, broken, or
/// no longer covers its contents: the chain stops short of the epoch the
/// founder's head is on, so the join waits instead of trusting it.
#[tokio::test]
async fn a_recovery_join_never_follows_a_missing_or_tampered_link() {
    let intruder = Intruder::new();
    let tamperings: [(&str, fn(&mut SignedKeyRotation, &Intruder)); 3] = [
        ("missing", |signed, _| signed.epoch_link = None),
        ("broken", |signed, _| {
            let mut raw = *signed.epoch_link.as_ref().unwrap().as_bytes();
            raw[0] ^= 1;
            signed.epoch_link = Some(threestrands_sync_envelope::HybridSignature::from_bytes(raw));
        }),
        ("re-signed with the intruder added", |signed, intruder| {
            signed.rotation.roster.push(intruder.roster_entry());
            signed.rotation.initiator_device_id = intruder.device_id;
            signed.signature = sign_key_rotation(
                &intruder.signing_key,
                signed.rotation.clone(),
                RotationProof::Successor {
                    previous_k_epoch: &[0u8; 32],
                },
            )
            .unwrap()
            .signature;
        }),
    ];
    for (name, tamper) in tamperings {
        let transports = fake_transports("shared");
        let (_, phrase) = founder_at_epoch_two(&transports).await;
        let (real_cid, mut tampered) = rotation_at(&transports[0], 2).await;
        tamper(&mut tampered, &intruder);
        assert!(
            is_self_consistent_rotation(&encode_signed_key_rotation(&tampered).unwrap()),
            "{name}: still verifies against its own initiator"
        );
        transports[0]
            .delete_object(&TransportCid(real_cid))
            .await
            .unwrap();
        publish_to_all(&transports, &encode_signed_key_rotation(&tampered).unwrap()).await;

        let c = Member::new();
        assert!(
            matches!(
                recover(&c, &phrase, &transports).await.unwrap_err(),
                EnrollmentError::RecoveryIncomplete
            ),
            "{name}"
        );
        assert!(c.epoch_keys.get(0).is_none(), "{name}: no keys stored");
        assert!(!c.database.device_known(&intruder.device_id_hex()).unwrap());
    }
}

/// Two members rotated to the same epoch at once. Until the collision is
/// settled a recovering device takes the rotation with the greater content
/// address, whose initiator is the one that rotates again; once it has,
/// the device follows the chain through it.
#[tokio::test]
async fn a_recovery_join_follows_concurrent_rotations_the_way_members_settle_them() {
    let transports = fake_transports("shared");
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    let b = Member::new();
    recover(&b, &phrase, &transports).await.unwrap();
    a.sweep(&transports).await;
    a.rotate(&transports).await;
    b.rotate(&transports).await;
    let at_one: Vec<(String, SignedKeyRotation)> = rotations_on(&transports[0])
        .await
        .into_iter()
        .filter(|(_, signed)| signed.rotation.key_epoch == 1)
        .collect();
    assert_eq!(at_one.len(), 2);
    let (greater_cid, greater) = at_one.iter().max_by(|x, y| x.0.cmp(&y.0)).unwrap();
    let (resolver, other) = if greater.rotation.initiator_device_id == a.identity.device_id {
        (&a, &b)
    } else {
        (&b, &a)
    };

    let c = Member::new();
    recover(&c, &phrase, &transports).await.unwrap();
    assert_eq!(c.active_epoch(), 1);
    assert_eq!(c.epoch_keys.get(1), resolver.epoch_keys.get(1));
    assert_ne!(c.epoch_keys.get(1), other.epoch_keys.get(1));
    let source: String = c
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT source_cid FROM sync_epoch_history WHERE key_epoch=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(&source, greater_cid);

    // The resolver settles it, and a later recovery chains through it.
    assert!(run_enrollment_sweep(
        &resolver.database,
        &resolver.identity,
        &resolver.epoch_keys,
        &transports
    )
    .await
    .unwrap());
    resolver.rotate(&transports).await;
    let d = Member::new();
    recover(&d, &phrase, &transports).await.unwrap();
    assert_eq!(d.active_epoch(), 2);
    for epoch in 0..=2 {
        assert_eq!(
            d.epoch_keys.get(epoch),
            resolver.epoch_keys.get(epoch),
            "epoch {epoch}"
        );
    }
}

fn candidate(signed: SignedKeyRotation, cid: &str, k_epoch: [u8; 32]) -> RecoveryCandidate {
    RecoveryCandidate {
        signed,
        cid: cid.to_string(),
        k_epoch,
    }
}

/// A rotation the chain continues from wins over a dead end at the same
/// epoch, even when the dead end's content address is greater.
#[test]
fn a_recovery_chain_prefers_the_rotation_it_continues_from() {
    let recovery = threestrands_sync_envelope::HybridSigningKey::generate();
    let initiator = threestrands_sync_envelope::HybridSigningKey::generate();
    let rotation = |key_epoch: u32, created_at_ms: i64| KeyRotation {
        key_epoch,
        initiator_device_id: EnvelopeDeviceId::from_bytes([1u8; 16]),
        roster: vec![],
        sealed_stanzas: vec![],
        recovery_ed25519_public: ByteBuf::from(
            recovery.verifying_key().ed25519().to_bytes().to_vec(),
        ),
        recovery_x25519_public: ByteBuf::from(vec![2u8; 32]),
        recovery_mlkem_public: ByteBuf::from(valid_mlkem_public(2)),
        recovery_mldsa_public: ByteBuf::from(recovery.verifying_key().mldsa_bytes().to_vec()),
        created_at_ms,
    };
    let (k0, k1_continued, k1_dead_end, k2) = ([10u8; 32], [11u8; 32], [12u8; 32], [13u8; 32]);
    let genesis = sign_key_rotation(
        &initiator,
        rotation(0, 0),
        RotationProof::Genesis {
            recovery_signing_key: &recovery,
        },
    )
    .unwrap();
    let successor = |key_epoch: u32, created_at_ms: i64, previous: &[u8; 32]| {
        sign_key_rotation(
            &initiator,
            rotation(key_epoch, created_at_ms),
            RotationProof::Successor {
                previous_k_epoch: previous,
            },
        )
        .unwrap()
    };
    let mut candidates = std::collections::BTreeMap::new();
    candidates.insert(0, vec![candidate(genesis, "cid-0", k0)]);
    candidates.insert(
        1,
        vec![
            candidate(successor(1, 1, &k0), "cid-1-continued", k1_continued),
            candidate(successor(1, 2, &k0), "cid-1-zz-dead-end", k1_dead_end),
        ],
    );
    candidates.insert(
        2,
        vec![
            candidate(successor(2, 3, &k1_continued), "cid-2", k2),
            // Links to nothing the chain holds.
            candidate(
                successor(2, 4, &[99u8; 32]),
                "cid-2-zz-unlinked",
                [14u8; 32],
            ),
        ],
    );
    let chain = select_recovery_chain(&recovery.verifying_key(), candidates).unwrap();
    let cids: Vec<&str> = chain.iter().map(|link| link.cid.as_str()).collect();
    assert_eq!(cids, vec!["cid-0", "cid-1-continued", "cid-2"]);
}

/// A group as protocol 3 left it on `transports`: rotations without an
/// anchor or link, and the protocol 3 marker. Returns its recovery phrase.
async fn protocol_3_group(transports: &[Arc<dyn SyncTransport>]) -> String {
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, transports, false)
        .await
        .unwrap();
    a.rotate(transports).await;
    for (cid, mut signed) in rotations_on(&transports[0]).await {
        signed.recovery_anchor = None;
        signed.epoch_link = None;
        for transport in transports {
            transport
                .delete_object(&TransportCid(cid.clone()))
                .await
                .unwrap();
        }
        publish_to_all(transports, &encode_signed_key_rotation(&signed).unwrap()).await;
    }
    let protocol_3_marker: &[u8] = b"threestrands-sync protocol 3\n";
    for transport in transports {
        transport
            .delete_object(&TransportCid(protocol_marker_cid()))
            .await
            .unwrap();
        transport
            .put_object(
                &TransportCid(compute_cid(protocol_3_marker)),
                protocol_3_marker,
            )
            .await
            .unwrap();
    }
    phrase
}

#[tokio::test]
async fn a_protocol_3_group_is_reported_as_legacy_and_never_joined_or_replaced() {
    let transports = fake_transports("shared");
    let phrase = protocol_3_group(&transports).await;
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Legacy
    );
    assert_eq!(
        EnrollmentError::LegacySpace.to_string(),
        LEGACY_SPACE_REFUSAL
    );
    let b = Member::new();
    for allow_existing_space in [false, true] {
        let refused = begin_genesis(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &transports,
            allow_existing_space,
        )
        .await;
        assert!(matches!(refused.unwrap_err(), EnrollmentError::LegacySpace));
    }
    assert!(matches!(
        recover(&b, &phrase, &transports).await.unwrap_err(),
        EnrollmentError::LegacySpace
    ));
    assert!(matches!(
        publish_enrollment_request(&b.database, &b.identity, &transports)
            .await
            .unwrap_err(),
        EnrollmentError::LegacySpace
    ));
    assert!(b.epoch_keys.get(0).is_none());

    // Even with the protocol 4 marker planted beside it, the phrase finds no
    // rotation it can trust: none carries an anchor.
    publish_to_all(&transports, PROTOCOL_MARKER).await;
    assert!(matches!(
        recover(&b, &phrase, &transports).await.unwrap_err(),
        EnrollmentError::NoRecoverableRotation
    ));
}

/// Updating a device that belongs to a protocol 3 group leaves the group,
/// keeps its data, says so once, and lets it start over.
#[tokio::test]
async fn updating_leaves_a_protocol_3_group_and_keeps_local_data() {
    let transports = fake_transports("shared");
    let (a, _) = founder_at_epoch_two(&transports).await;
    a.database
        .test_connection()
        .unwrap()
        .execute_batch(
            "INSERT INTO snippets(id,name,body,created_at) VALUES ('s1','Kept','body','2026-11-01T00:00:00Z');
             INSERT INTO sync_transports(instance_id,kind,enabled) VALUES ('folder-1','folder',1);",
        )
        .unwrap();
    assert!(!a.database.protocol_reset_notice().unwrap());
    {
        let mut connection = a.database.test_connection().unwrap();
        connection.pragma_update(None, "user_version", 120).unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }

    assert!(matches!(
        a.database.enrollment_status().unwrap(),
        EnrollmentStatus::NotStarted
    ));
    assert!(a.database.protocol_reset_notice().unwrap());
    assert_eq!(a.database.pending_keychain_cleanup().unwrap(), Some(2));
    assert!(a.database.device_roster().unwrap().is_empty());
    assert!(a.database.recovery_public_keys().unwrap().is_none());
    assert!(a.database.beta_features_enabled().unwrap());
    assert_eq!(a.snippet("s1").as_deref(), Some("Kept"));
    let transports_kept: i64 = a
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sync_transports WHERE instance_id='folder-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(transports_kept, 1);

    // As a fresh identity, it starts a new group on a clean connector.
    let fresh = Member {
        identity: test_identity(&a.database),
        database: a.database,
        epoch_keys: FakeEpochKeyStore::default(),
    };
    assert_ne!(fresh.identity.device_id, a.identity.device_id);
    let clean = fake_transports("clean");
    begin_genesis(
        &fresh.database,
        &fresh.identity,
        &fresh.epoch_keys,
        &clean,
        false,
    )
    .await
    .unwrap();
    assert!(matches!(
        fresh.database.enrollment_status().unwrap(),
        EnrollmentStatus::Enrolled { .. }
    ));
}

/// A group as an earlier build left it on `transports`: a genesis
/// rotation with no protocol marker. Returns its recovery phrase.
async fn legacy_group(transports: &[Arc<dyn SyncTransport>]) -> String {
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, transports, false)
        .await
        .unwrap();
    for transport in transports {
        transport
            .delete_object(&TransportCid(protocol_marker_cid()))
            .await
            .unwrap();
    }
    phrase
}

#[tokio::test]
async fn genesis_stores_the_protocol_marker_where_every_connector_gets_it() {
    let transports: Vec<Arc<dyn SyncTransport>> = vec![
        Arc::new(FakeTransport::new("one")),
        Arc::new(FakeTransport::new("two")),
    ];
    let a = Member::new();
    begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
        .await
        .unwrap();
    for transport in &transports {
        assert_eq!(
            transport
                .get_object(&TransportCid(protocol_marker_cid()))
                .await
                .unwrap(),
            PROTOCOL_MARKER
        );
    }
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Existing
    );

    // A connector added later receives it through repair.
    let later = fake_transports("later");
    a.database
        .enqueue_repair_deliveries(&[later[0].instance_id()])
        .unwrap();
    a.push(&later).await;
    assert_eq!(
        later[0]
            .get_object(&TransportCid(protocol_marker_cid()))
            .await
            .unwrap(),
        PROTOCOL_MARKER
    );
}

#[tokio::test]
async fn a_group_from_an_earlier_build_is_reported_as_legacy_and_never_joined_or_replaced() {
    let transports = fake_transports("shared");
    let phrase = legacy_group(&transports).await;
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Legacy
    );
    let objects_before = transports[0]
        .scan(None)
        .await
        .unwrap()
        .unwrap()
        .objects
        .len();

    let b = Member::new();
    for allow_existing_space in [false, true] {
        let refused = begin_genesis(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &transports,
            allow_existing_space,
        )
        .await;
        assert!(matches!(refused.unwrap_err(), EnrollmentError::LegacySpace));
    }
    let refused = join_with_recovery_phrase(
        &b.database,
        &b.identity,
        &b.epoch_keys,
        &phrase,
        &transports,
    )
    .await;
    assert!(matches!(refused.unwrap_err(), EnrollmentError::LegacySpace));
    let refused = publish_enrollment_request(&b.database, &b.identity, &transports).await;
    assert!(matches!(refused.unwrap_err(), EnrollmentError::LegacySpace));
    // Nothing was set up or published on the way to refusing.
    assert_eq!(
        transports[0]
            .scan(None)
            .await
            .unwrap()
            .unwrap()
            .objects
            .len(),
        objects_before
    );
    assert!(b.epoch_keys.get(0).is_none());
    let recorded: i64 = b
        .database
        .test_connection()
        .unwrap()
        .query_row("SELECT (SELECT COUNT(*) FROM sync_epoch_history) + (SELECT COUNT(*) FROM replicated_sync_enrollment_requests)", [], |row| row.get(0))
        .unwrap();
    assert_eq!(recorded, 0);
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Legacy
    );
}

#[tokio::test]
async fn an_s3_group_from_an_earlier_build_is_reported_as_legacy() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let (transports, _) = shared_s3_transports(&server).await;
    legacy_group(&transports).await;
    let engine = crate::replicated_sync::ReplicatedSync::new(Arc::new(Database::open_memory()));
    let found = engine
        .probe_s3(&server.config("group"), &FakeS3Server::credentials())
        .await
        .unwrap();
    assert_eq!(found.space_presence, Some(SyncSpacePresence::Legacy));
}

#[tokio::test]
async fn inspecting_reports_no_space_until_genesis_publishes_one() {
    let database = Database::open_memory();
    let identity = test_identity(&database);
    let epoch_keys = FakeEpochKeyStore::default();
    let transports = fake_transports("shared");

    assert_eq!(inspect_sync_space(&[]).await, SyncSpacePresence::Unknown);
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::None
    );

    begin_genesis(&database, &identity, &epoch_keys, &transports, false)
        .await
        .unwrap();
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Existing
    );
}

#[tokio::test]
async fn a_pending_join_request_or_unrelated_object_is_not_a_space() {
    let database = Database::open_memory();
    let identity = test_identity(&database);
    let transports = fake_transports("shared");

    publish_enrollment_request(&database, &identity, &transports)
        .await
        .unwrap();
    publish_to_all(&transports, b"not a control object").await;
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::None
    );
}

#[tokio::test]
async fn a_rotation_that_fails_its_initiator_signature_is_not_a_space() {
    let database = Database::open_memory();
    let identity = test_identity(&database);
    let epoch_keys = FakeEpochKeyStore::default();
    let genesis_transports = fake_transports("genesis");
    begin_genesis(
        &database,
        &identity,
        &epoch_keys,
        &genesis_transports,
        false,
    )
    .await
    .unwrap();

    let page = genesis_transports[0].scan(None).await.unwrap().unwrap();
    let mut rotation = None;
    for locator in &page.objects {
        let bytes = genesis_transports[0]
            .get_object(&locator.cid)
            .await
            .unwrap();
        if let Ok(decoded) = decode_signed_key_rotation(&bytes) {
            rotation = Some(decoded);
        }
    }
    let mut tampered = rotation.expect("genesis publishes a rotation");
    tampered.rotation.created_at_ms += 1;

    let transports = fake_transports("tampered");
    publish_to_all(&transports, &encode_signed_key_rotation(&tampered).unwrap()).await;
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::None
    );
}

#[tokio::test]
async fn an_incomplete_scan_is_unknown_rather_than_empty() {
    let fake = Arc::new(FakeTransport::new("flaky"));
    fake.inject_transient_outage(1);
    let transports: Vec<Arc<dyn SyncTransport>> = vec![fake];
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Unknown
    );
}

struct InspectCountingTransport {
    inner: Arc<FakeTransport>,
    get_count: std::sync::atomic::AtomicUsize,
    scan_count: std::sync::atomic::AtomicUsize,
    transient_get_cid: std::sync::Mutex<Option<String>>,
}

impl InspectCountingTransport {
    fn new(inner: Arc<FakeTransport>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            get_count: std::sync::atomic::AtomicUsize::new(0),
            scan_count: std::sync::atomic::AtomicUsize::new(0),
            transient_get_cid: std::sync::Mutex::new(None),
        })
    }

    fn gets(&self) -> usize {
        self.get_count.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn scans(&self) -> usize {
        self.scan_count.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn fail_get_transient(&self, cid: String) {
        *self.transient_get_cid.lock().unwrap() = Some(cid);
    }
}

#[async_trait::async_trait]
impl SyncTransport for InspectCountingTransport {
    fn instance_id(&self) -> threestrands_sync_transport::TransportInstanceId {
        self.inner.instance_id()
    }

    fn capabilities(&self) -> threestrands_sync_transport::TransportCapabilities {
        self.inner.capabilities()
    }

    async fn put_object(
        &self,
        cid: &TransportCid,
        bytes: &[u8],
    ) -> Result<
        threestrands_sync_transport::ObjectLocator,
        threestrands_sync_transport::TransportError,
    > {
        self.inner.put_object(cid, bytes).await
    }

    async fn get_object(
        &self,
        cid: &TransportCid,
    ) -> Result<Vec<u8>, threestrands_sync_transport::TransportError> {
        self.get_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.transient_get_cid.lock().unwrap().as_deref() == Some(cid.0.as_str()) {
            return Err(threestrands_sync_transport::TransportError::Transient(
                "injected marker outage".to_string(),
            ));
        }
        self.inner.get_object(cid).await
    }

    async fn publish_head(
        &self,
        head: &threestrands_sync_envelope::SignedDeviceHead,
    ) -> Result<threestrands_sync_transport::HeadLocator, threestrands_sync_transport::TransportError>
    {
        self.inner.publish_head(head).await
    }

    async fn resolve_heads(
        &self,
        known: &[threestrands_sync_transport::HeadLocator],
    ) -> Result<
        Vec<threestrands_sync_envelope::SignedDeviceHead>,
        threestrands_sync_transport::TransportError,
    > {
        self.inner.resolve_heads(known).await
    }

    async fn scan(
        &self,
        cursor: Option<&str>,
    ) -> Result<
        Option<threestrands_sync_transport::ScanPage>,
        threestrands_sync_transport::TransportError,
    > {
        self.scan_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.scan(cursor).await
    }

    async fn delete_object(
        &self,
        cid: &TransportCid,
    ) -> Result<(), threestrands_sync_transport::TransportError> {
        self.inner.delete_object(cid).await
    }

    async fn health(
        &self,
    ) -> Result<
        threestrands_sync_transport::TransportHealth,
        threestrands_sync_transport::TransportError,
    > {
        self.inner.health().await
    }
}

async fn populate_dummy_objects(transport: &dyn SyncTransport, count: usize) {
    for index in 0..count {
        let bytes = format!("legacy-dummy-object-{index}");
        let cid = TransportCid(compute_cid(bytes.as_bytes()));
        transport.put_object(&cid, bytes.as_bytes()).await.unwrap();
    }
}

#[tokio::test]
async fn inspecting_an_existing_protocol_6_connector_fetches_only_the_marker() {
    let fake = Arc::new(FakeTransport::new("existing"));
    let base: Vec<Arc<dyn SyncTransport>> = vec![fake.clone()];
    let founder = Member::new();
    begin_genesis(
        &founder.database,
        &founder.identity,
        &founder.epoch_keys,
        &base,
        false,
    )
    .await
    .unwrap();
    populate_dummy_objects(fake.as_ref(), 50).await;

    let counted = InspectCountingTransport::new(fake);
    let transports: Vec<Arc<dyn SyncTransport>> = vec![counted.clone()];
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Existing
    );
    assert_eq!(counted.gets(), 1);
    assert_eq!(counted.scans(), 0);
}

#[tokio::test]
async fn inspecting_an_empty_connector_checks_marker_and_one_scan_page() {
    let counted = InspectCountingTransport::new(Arc::new(FakeTransport::new("empty")));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![counted.clone()];
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::None
    );
    assert_eq!(counted.gets(), 1);
    assert_eq!(counted.scans(), 1);
}

#[tokio::test]
async fn inspecting_legacy_protocol_markers_short_circuits_without_downloading_objects() {
    for marker in LEGACY_PROTOCOL_MARKERS {
        for paginated in [false, true] {
            let fake = Arc::new(FakeTransport::new("legacy"));
            populate_dummy_objects(fake.as_ref(), 50).await;
            fake.put_object(&TransportCid(compute_cid(marker)), marker)
                .await
                .unwrap();
            if paginated {
                fake.set_page_size(10);
            }
            let counted = InspectCountingTransport::new(fake);
            let transports: Vec<Arc<dyn SyncTransport>> = vec![counted.clone()];
            assert_eq!(
                inspect_sync_space(&transports).await,
                SyncSpacePresence::Legacy
            );
            assert!(
                counted.gets() <= 1 + LEGACY_PROTOCOL_MARKERS.len(),
                "expected O(1) marker fetches (paginated={paginated}), got {}",
                counted.gets()
            );
            assert_eq!(counted.scans(), 1);

            let newcomer = Member::new();
            let refused = begin_genesis(
                &newcomer.database,
                &newcomer.identity,
                &newcomer.epoch_keys,
                &transports,
                false,
            )
            .await;
            assert!(matches!(refused.unwrap_err(), EnrollmentError::LegacySpace));
        }
    }
}

#[tokio::test]
async fn current_protocol_marker_takes_precedence_over_a_legacy_marker() {
    let transports = fake_transports("both");
    let v5_marker = b"threestrands-sync protocol 5\n";
    publish_to_all(&transports, v5_marker).await;
    publish_to_all(&transports, PROTOCOL_MARKER).await;
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Existing
    );
}

#[tokio::test]
async fn an_s3_protocol_5_bucket_is_reported_as_legacy() {
    use crate::s3_transport::fake_server::FakeS3Server;
    let server = FakeS3Server::spawn().await;
    let (transports, _) = shared_s3_transports(&server).await;
    let v5_marker = b"threestrands-sync protocol 5\n";
    publish_to_all(&transports, v5_marker).await;
    populate_dummy_objects(transports[0].as_ref(), 20).await;

    let engine = crate::replicated_sync::ReplicatedSync::new(Arc::new(Database::open_memory()));
    let found = engine
        .probe_s3(&server.config("group"), &FakeS3Server::credentials())
        .await
        .unwrap();
    assert_eq!(found.space_presence, Some(SyncSpacePresence::Legacy));
}

#[tokio::test]
async fn transient_failure_while_probing_legacy_markers_is_unknown() {
    let fake = Arc::new(FakeTransport::new("flaky-legacy"));
    populate_dummy_objects(fake.as_ref(), 20).await;
    fake.set_page_size(10);
    let counted = InspectCountingTransport::new(fake);
    counted.fail_get_transient(compute_cid(LEGACY_PROTOCOL_MARKERS[0]));
    let transports: Vec<Arc<dyn SyncTransport>> = vec![counted];
    assert_eq!(
        inspect_sync_space(&transports).await,
        SyncSpacePresence::Unknown
    );
}

#[tokio::test]
async fn genesis_refuses_an_existing_space_without_side_effects_unless_allowed() {
    let database_a = Database::open_memory();
    let database_b = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let identity_b = test_identity(&database_b);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let epoch_keys_b = FakeEpochKeyStore::default();
    let transports = fake_transports("shared");

    begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();

    database_b.set_beta_features_enabled(false).unwrap();
    let refused = begin_genesis(&database_b, &identity_b, &epoch_keys_b, &transports, false).await;
    let refused = refused.unwrap_err();
    assert!(matches!(refused, EnrollmentError::ExistingSpace));
    assert_eq!(
        refused.to_string(),
        EXISTING_SPACE_REFUSAL,
        "the refusal Settings shows is unchanged"
    );
    assert!(matches!(
        database_b.enrollment_status().unwrap(),
        EnrollmentStatus::NotStarted
    ));
    assert!(!database_b.beta_features_enabled().unwrap());
    assert_eq!(epoch_keys_b.get(0), None);

    let phrase = begin_genesis(&database_b, &identity_b, &epoch_keys_b, &transports, true)
        .await
        .unwrap();
    assert_eq!(phrase.split_whitespace().count(), 24);
    assert!(matches!(
        database_b.enrollment_status().unwrap(),
        EnrollmentStatus::Enrolled {
            device_count: 1,
            ..
        }
    ));
}

#[tokio::test]
async fn genesis_and_recovery_join_refuse_devices_already_in_a_sync_group() {
    let existing = Member::new();
    let existing_transports = fake_transports("existing-group");
    begin_genesis(
        &existing.database,
        &existing.identity,
        &existing.epoch_keys,
        &existing_transports,
        false,
    )
    .await
    .unwrap();
    existing.database.set_beta_features_enabled(false).unwrap();
    existing
        .database
        .record_replicated_write(
            EntityType::Snippet,
            "old-group-snippet",
            &BTreeSet::from(["id".to_string(), "name".to_string(), "body".to_string()]),
            &serde_json::json!({ "id": "old-group-snippet", "name": "Private note", "body": "Keep in this group" }),
        )
        .unwrap();

    let new_group = Member::new();
    let new_group_transports = fake_transports("new-group");
    let new_group_phrase = begin_genesis(
        &new_group.database,
        &new_group.identity,
        &new_group.epoch_keys,
        &new_group_transports,
        false,
    )
    .await
    .unwrap();
    let new_group_objects_before = new_group_transports[0]
        .scan(None)
        .await
        .unwrap()
        .unwrap()
        .objects
        .len();
    let sync_values_before: i64 = existing
        .database
        .test_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM sync_values", [], |row| row.get(0))
        .unwrap();
    let sync_context_before: i64 = existing
        .database
        .test_connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM sync_context", [], |row| row.get(0))
        .unwrap();
    let active_epoch_before: i64 = existing
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT active_epoch FROM sync_spaces WHERE id=?1",
            params![SPACE_ID],
            |row| row.get(0),
        )
        .unwrap();
    let sync_local_state_before: (bool, i64, i64, Option<i64>) = existing
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT dirty, generation, state_sequence, sealed_epoch FROM sync_local_state WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    let recovery_keys_before: (Option<Vec<u8>>, Option<Vec<u8>>) = existing
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT recovery_public_key, recovery_x25519_public FROM sync_spaces WHERE id=?1",
            params![SPACE_ID],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let roster_before: Vec<String> = existing
        .database
        .test_connection()
        .unwrap()
        .prepare("SELECT device_id FROM sync_devices ORDER BY device_id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let epoch_key_before = existing.epoch_keys.get(0).unwrap();

    let refused = begin_genesis(
        &existing.database,
        &existing.identity,
        &existing.epoch_keys,
        &new_group_transports,
        true,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(refused, EnrollmentError::AlreadyEnrolled),
        "{refused}"
    );
    let refused = join_with_recovery_phrase(
        &existing.database,
        &existing.identity,
        &existing.epoch_keys,
        &new_group_phrase,
        &new_group_transports,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(refused, EnrollmentError::AlreadyEnrolled),
        "{refused}"
    );

    assert!(matches!(
        existing.database.enrollment_status().unwrap(),
        EnrollmentStatus::Enrolled { .. }
    ));
    assert!(!existing.database.beta_features_enabled().unwrap());
    assert_eq!(existing.epoch_keys.get(0), Some(epoch_key_before));
    assert_eq!(
        existing
            .database
            .resolve_field_winner(EntityType::Snippet, "old-group-snippet", "name")
            .unwrap(),
        Some(serde_json::json!("Private note"))
    );
    assert_eq!(
        new_group_transports[0]
            .scan(None)
            .await
            .unwrap()
            .unwrap()
            .objects
            .len(),
        new_group_objects_before
    );
    let connection = existing.database.test_connection().unwrap();
    let sync_values_after: i64 = connection
        .query_row("SELECT COUNT(*) FROM sync_values", [], |row| row.get(0))
        .unwrap();
    let sync_context_after: i64 = connection
        .query_row("SELECT COUNT(*) FROM sync_context", [], |row| row.get(0))
        .unwrap();
    let active_epoch_after: i64 = connection
        .query_row(
            "SELECT active_epoch FROM sync_spaces WHERE id=?1",
            params![SPACE_ID],
            |row| row.get(0),
        )
        .unwrap();
    let sync_local_state_after: (bool, i64, i64, Option<i64>) = connection
        .query_row(
            "SELECT dirty, generation, state_sequence, sealed_epoch FROM sync_local_state WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    let recovery_keys_after: (Option<Vec<u8>>, Option<Vec<u8>>) = connection
        .query_row(
            "SELECT recovery_public_key, recovery_x25519_public FROM sync_spaces WHERE id=?1",
            params![SPACE_ID],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let roster_after: Vec<String> = connection
        .prepare("SELECT device_id FROM sync_devices ORDER BY device_id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();

    assert_eq!(sync_values_after, sync_values_before);
    assert_eq!(sync_context_after, sync_context_before);
    assert_eq!(active_epoch_after, active_epoch_before);
    assert_eq!(sync_local_state_after, sync_local_state_before);
    assert_eq!(recovery_keys_after, recovery_keys_before);
    assert_eq!(roster_after, roster_before);
}

/// A and B enrolled into one space through peer approval.
async fn two_enrolled_devices() -> (
    Database,
    Database,
    DeviceIdentity,
    DeviceIdentity,
    Vec<Arc<dyn SyncTransport>>,
    String,
) {
    let database_a = Database::open_memory();
    let database_b = Database::open_memory();
    let identity_a = test_identity(&database_a);
    let identity_b = test_identity(&database_b);
    let epoch_keys_a = FakeEpochKeyStore::default();
    let epoch_keys_b = FakeEpochKeyStore::default();
    let transports = fake_transports("shared");
    let phrase = begin_genesis(&database_a, &identity_a, &epoch_keys_a, &transports, false)
        .await
        .unwrap();
    publish_enrollment_request(&database_b, &identity_b, &transports)
        .await
        .unwrap();
    run_enrollment_sweep(&database_a, &identity_a, &epoch_keys_a, &transports)
        .await
        .unwrap();
    let pending = database_a.pending_incoming_enrollment_requests().unwrap();
    assert_eq!(
        pending[0].device_id.as_deref(),
        Some(encode_id(identity_b.device_id.as_bytes()).as_str())
    );
    let keys_a = local_keys_for(&database_a, &identity_a, &epoch_keys_a);
    approve_enrollment_request(
        &database_a,
        &identity_a,
        &keys_a,
        &pending[0].request_id,
        &transports,
    )
    .await
    .unwrap();
    run_enrollment_sweep(&database_b, &identity_b, &epoch_keys_b, &transports)
        .await
        .unwrap();
    let outgoing: String = database_b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT request_id FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    confirm_and_import_grant(&database_b, &identity_b, &epoch_keys_b, &outgoing)
        .await
        .unwrap();
    (
        database_a, database_b, identity_a, identity_b, transports, phrase,
    )
}

#[tokio::test]
async fn the_roster_marks_this_device_by_its_flag_and_lists_it_first() {
    let (database_a, database_b, identity_a, identity_b, _, _) = two_enrolled_devices().await;
    for (database, identity) in [(&database_a, &identity_a), (&database_b, &identity_b)] {
        let roster = database.device_roster().unwrap();
        assert_eq!(roster.len(), 2);
        assert!(roster[0].is_self);
        assert_eq!(
            roster[0].device_id,
            encode_id(identity.device_id.as_bytes())
        );
        assert!(!roster[1].is_self);
    }
}

#[tokio::test]
async fn the_roster_reports_shared_labels_and_each_devices_latest_change() {
    let (database_a, _, identity_a, identity_b, _, _) = two_enrolled_devices().await;
    let peer = encode_id(identity_b.device_id.as_bytes());
    let own = encode_id(identity_a.device_id.as_bytes());
    database_a
        .set_device_label(&peer, "  Work laptop  ")
        .unwrap();
    database_a
        .test_connection()
        .unwrap()
        .execute(
            "INSERT INTO sync_remote_states(device_id, state_sequence, merged_at) VALUES (?1, 2, '2026-09-21T10:00:00+00:00')",
            params![peer],
        )
        .unwrap();

    let roster = database_a.device_roster().unwrap();
    let peer_entry = roster.iter().find(|entry| entry.device_id == peer).unwrap();
    assert_eq!(peer_entry.label.as_deref(), Some("Work laptop"));
    assert_eq!(
        peer_entry.last_change_at.as_deref(),
        Some("2026-09-21T10:00:00+00:00")
    );
    let own_entry = roster.iter().find(|entry| entry.device_id == own).unwrap();
    assert!(own_entry
        .label
        .as_deref()
        .is_some_and(|label| !label.is_empty()));
    assert_eq!(own_entry.last_change_at, None);

    database_a.set_device_label(&peer, "   ").unwrap();
    assert_eq!(
        database_a
            .device_roster()
            .unwrap()
            .iter()
            .find(|entry| entry.device_id == peer)
            .unwrap()
            .label,
        None
    );
}

#[test]
fn device_labels_accept_up_to_the_limit_and_reject_beyond_it() {
    let database = Database::open_memory();
    let at_limit = "x".repeat(MAX_DEVICE_LABEL_CHARS);
    database
        .set_device_label("d1", &"x".repeat(MAX_DEVICE_LABEL_CHARS - 1))
        .unwrap();
    database.set_device_label("d1", &at_limit).unwrap();
    assert!(database
        .set_device_label("d1", &"x".repeat(MAX_DEVICE_LABEL_CHARS + 1))
        .is_err());
    let stored: String = database
        .test_connection()
        .unwrap()
        .query_row("SELECT label FROM sync_device_labels", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, at_limit);
}

#[tokio::test]
async fn leaving_resets_membership_but_keeps_local_data_locations_and_the_beta() {
    let (_, database_b, _, identity_b, transports, phrase) = two_enrolled_devices().await;
    database_b
        .test_connection()
        .unwrap()
        .execute_batch(
            "INSERT INTO snippets(id,name,body,created_at) VALUES ('s1','Kept','body','2026-09-22T00:00:00Z');
             INSERT INTO sync_transports(instance_id,kind,enabled) VALUES ('folder-1','folder',1);",
        )
        .unwrap();
    database_b
        .set_device_label(&encode_id(identity_b.device_id.as_bytes()), "Old name")
        .unwrap();

    assert_eq!(database_b.leave_sync_space().unwrap(), 0);

    assert!(matches!(
        database_b.enrollment_status().unwrap(),
        EnrollmentStatus::NotStarted
    ));
    assert!(database_b.device_roster().unwrap().is_empty());
    assert!(database_b.recovery_public_keys().unwrap().is_none());
    assert!(database_b.beta_features_enabled().unwrap());
    let count = |sql: &str| -> i64 {
        database_b
            .test_connection()
            .unwrap()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    };
    for table in [
        "sync_values",
        "sync_context",
        "sync_remote_states",
        "sync_local_state",
        "sync_objects",
    ] {
        assert_eq!(
            count(&format!("SELECT COUNT(*) FROM {table}")),
            0,
            "{table} should be empty"
        );
    }
    assert_eq!(count("SELECT COUNT(*) FROM sync_epoch_history"), 0);
    assert_eq!(
        count("SELECT COUNT(*) FROM replicated_sync_enrollment_requests"),
        0
    );
    assert_eq!(count("SELECT COUNT(*) FROM sync_device_labels"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM snippets WHERE id='s1'"), 1);
    assert_eq!(
        count("SELECT COUNT(*) FROM sync_transports WHERE instance_id='folder-1'"),
        1
    );

    // A fresh identity rejoins the same space cleanly.
    let rejoined = test_identity(&database_b);
    assert_ne!(rejoined.device_id, identity_b.device_id);
    let epoch_keys = FakeEpochKeyStore::default();
    join_with_recovery_phrase(&database_b, &rejoined, &epoch_keys, &phrase, &transports)
        .await
        .unwrap();
    assert!(matches!(
        database_b.enrollment_status().unwrap(),
        EnrollmentStatus::Enrolled { .. }
    ));
}

#[tokio::test]
async fn leaving_reports_the_highest_epoch_to_forget() {
    let (database_a, ..) = two_enrolled_devices().await;
    database_a.record_epoch_activation(1, "cid-1").unwrap();
    database_a.record_epoch_activation(2, "cid-2").unwrap();
    database_a.set_active_epoch(1).unwrap();
    assert_eq!(database_a.leave_sync_space().unwrap(), 2);
}

#[test]
fn wrong_recovery_phrase_never_opens_the_genesis_rotation() {
    let seed_a = generate_recovery_seed();
    let seed_b = generate_recovery_seed();
    let secret_a = threestrands_sync_envelope::recovery_x25519_secret(&seed_a);
    let mlkem_a = threestrands_sync_envelope::recovery_mlkem_seed(&seed_a);
    let secret_b = threestrands_sync_envelope::recovery_x25519_secret(&seed_b);
    let mlkem_b = threestrands_sync_envelope::recovery_mlkem_seed(&seed_b);
    let public_a = X25519PublicKey::from(&secret_a).to_bytes();
    let mlkem_public_a = mlkem_encapsulation_key_from_seed(&mlkem_a);
    let recipient = threestrands_sync_envelope::KemRecipient::new(public_a, mlkem_public_a);
    let sealed = seal_to_recipient(&recipient, b"epoch key").expect("recovery recipient is valid");
    assert_eq!(
        try_open_sealed_box(&secret_b.to_bytes(), &mlkem_b, &sealed),
        None
    );
    assert_eq!(
        try_open_sealed_box(&secret_a.to_bytes(), &mlkem_b, &sealed),
        None,
        "a wrong ML-KEM seed must not open the box"
    );
    assert_eq!(
        try_open_sealed_box(&secret_b.to_bytes(), &mlkem_a, &sealed),
        None,
        "a wrong X25519 secret must not open the box"
    );
    assert_eq!(
        try_open_sealed_box(&secret_a.to_bytes(), &mlkem_a, &sealed),
        Some(b"epoch key".to_vec())
    );
}

/// A stanza in the pre-protocol-5 (v1) wire format: `eph_pub(32) ||
/// nonce(24) || ciphertext_and_tag`, with no leading `0x02` version byte.
/// For a 32-byte epoch key that is 104 bytes, shorter than a v2 header, so
/// `try_open_sealed_box` refuses it on length before any key math — the same
/// refusal a v1 box produced by an older build meets today. The leading
/// byte is forced to `0x01` so the "no `0x02`" condition the format check
/// looks for is always exercised, independent of random ephemeral bytes.
fn v1_format_box() -> Vec<u8> {
    let mut box_bytes = vec![0x01u8];
    let mut filler = [0u8; 103];
    rand::Rng::fill_bytes(&mut threestrands_sync_envelope::os_rng(), &mut filler);
    box_bytes.extend_from_slice(&filler);
    box_bytes
}

/// A founding device and a peer that joined it by recovery phrase, with the
/// founder already aware of the peer.
async fn founder_with_peer(transports: &[Arc<dyn SyncTransport>]) -> (Member, Member, String) {
    let a = Member::new();
    let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, transports, false)
        .await
        .unwrap();
    let b = Member::new();
    join_with_recovery_phrase(&b.database, &b.identity, &b.epoch_keys, &phrase, transports)
        .await
        .unwrap();
    a.sweep(transports).await;
    (a, b, phrase)
}

/// T4 (protocol 5): a rotation must never be published over a roster whose
/// ML-KEM key is unusable — the seal to that entry fails closed instead of
/// sealing X25519-only or dropping the device.
#[tokio::test]
async fn a_rotation_over_a_roster_with_an_invalid_mlkem_key_fails_closed() {
    for (name, bad) in [
        ("empty", Vec::new()),
        ("wrong length", vec![0u8; 100]),
        (
            "coefficients out of range",
            vec![0xffu8; MLKEM_PUBLIC_KEY_LEN],
        ),
    ] {
        let transports = fake_transports("shared");
        let (a, b, _phrase) = founder_with_peer(&transports).await;
        let peer = encode_id(b.identity.device_id.as_bytes());
        a.database
            .test_connection()
            .unwrap()
            .execute(
                "UPDATE sync_devices SET mlkem_public=?1 WHERE device_id=?2",
                params![bad, peer],
            )
            .unwrap();
        let rotations_before = rotations_on(&transports[0]).await.len();
        let epoch_before = a.active_epoch();
        let error = rotate_epoch(
            &a.database,
            &a.identity,
            &a.keys(),
            &a.epoch_keys,
            &transports,
            None,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::MalformedKey(_)),
            "{name}: {error}"
        );
        assert_eq!(a.active_epoch(), epoch_before, "{name}");
        assert!(a.epoch_keys.get(epoch_before + 1).is_none(), "{name}");
        assert_eq!(
            rotations_on(&transports[0]).await.len(),
            rotations_before,
            "{name}: nothing published"
        );
    }
}

/// T4 (protocol 5): a recovery-phrase join names recovery keys by value, all
/// three of them — a planted rotation matching the phrase's Ed25519 and
/// X25519 recovery keys but naming a different ML-KEM key is ignored.
#[tokio::test]
async fn a_recovery_join_ignores_a_planted_rotation_naming_only_different_mlkem_recovery_keys() {
    let transports = fake_transports("shared");
    let (a, phrase) = founder_at_epoch_two(&transports).await;
    let intruder = Intruder::new();
    let recovery = recovery_keys_of(&a);
    let (_, latest) = rotation_at(&transports[0], 2).await;
    // A successor that links with the real epoch-2 key and seals to the real
    // recovery hybrid — the only thing wrong with it is the ML-KEM key it
    // names in cleartext.
    let mut forged = intruder.forge(
        3,
        latest.rotation.roster.clone(),
        recovery,
        now_ms(),
        RotationProof::Successor {
            previous_k_epoch: &a.epoch_keys.get(2).unwrap(),
        },
    );
    forged.rotation.recovery_mlkem_public = ByteBuf::from(valid_mlkem_public(0x77));
    forged = sign_key_rotation(
        &intruder.signing_key,
        forged.rotation.clone(),
        RotationProof::Successor {
            previous_k_epoch: &a.epoch_keys.get(2).unwrap(),
        },
    )
    .unwrap();
    // The stanza still opens with the phrase, so only the cleartext ML-KEM
    // mismatch stands in its way.
    let seed = threestrands_sync_envelope::recovery_seed_from_phrase(&phrase).unwrap();
    let x_secret = threestrands_sync_envelope::recovery_x25519_secret(&seed);
    let mlkem_seed = threestrands_sync_envelope::recovery_mlkem_seed(&seed);
    assert!(
        forged
            .rotation
            .sealed_stanzas
            .iter()
            .any(|stanza| try_open_sealed_box(&x_secret.to_bytes(), &mlkem_seed, stanza).is_some()),
        "the planted stanza opens with the phrase"
    );
    publish_to_all(&transports, &encode_signed_key_rotation(&forged).unwrap()).await;

    let c = Member::new();
    recover(&c, &phrase, &transports).await.unwrap();
    assert_recovered_the_real_chain(&a, &c, &intruder, &transports).await;
    assert!(c.epoch_keys.get(3).is_none());
}

/// T4 (protocol 5): approving a request whose requester ML-KEM key is
/// invalid is a typed error, never a panic and never a grant.
#[tokio::test]
async fn approving_a_request_with_an_invalid_mlkem_key_errors_without_panicking() {
    for (name, bad) in [
        (
            "coefficients out of range",
            vec![0xffu8; MLKEM_PUBLIC_KEY_LEN],
        ),
        ("wrong length", vec![0u8; 100]),
        ("missing", Vec::new()),
    ] {
        let transports = fake_transports("shared");
        let a = Member::new();
        begin_genesis(&a.database, &a.identity, &a.epoch_keys, &transports, false)
            .await
            .unwrap();
        let b = Member::new();
        publish_enrollment_request(&b.database, &b.identity, &transports)
            .await
            .unwrap();
        a.sweep(&transports).await;
        let pending = a.database.pending_incoming_enrollment_requests().unwrap();
        assert_eq!(pending.len(), 1, "{name}");
        let request_id = pending[0].request_id.clone();
        a.database
            .test_connection()
            .unwrap()
            .execute(
                "UPDATE replicated_sync_enrollment_requests SET mlkem_public=?1 WHERE request_id=?2 AND direction='incoming'",
                params![bad, request_id],
            )
            .unwrap();
        let error = approve_enrollment_request(
            &a.database,
            &a.identity,
            &a.keys(),
            &request_id,
            &transports,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::MalformedKey(_)),
            "{name}: {error}"
        );
        // The request is still pending, the requester is still untrusted,
        // and no grant was published.
        assert_eq!(
            a.database
                .pending_incoming_enrollment_requests()
                .unwrap()
                .len(),
            1,
            "{name}"
        );
        assert!(!a
            .database
            .device_known(&encode_id(b.identity.device_id.as_bytes()))
            .unwrap());
        let mut grants = 0;
        let page = transports[0].scan(None).await.unwrap().unwrap();
        for locator in page.objects {
            let bytes = transports[0].get_object(&locator.cid).await.unwrap();
            if decode_signed_enrollment_grant(&bytes).is_ok() {
                grants += 1;
            }
        }
        assert_eq!(grants, 0, "{name}");
    }
}

/// T4 (protocol 5): earlier keys in a grant are hybrid boxes — `0x02`
/// prefixed, and they open only with both the recipient's halves.
#[tokio::test]
async fn earlier_epoch_keys_in_a_grant_are_hybrid_boxes_that_open_only_with_both_halves() {
    let transports = fake_transports("shared");
    let a = founder_with_history_across_rotations(&transports).await;
    let b = Member::new();
    publish_enrollment_request(&b.database, &b.identity, &transports)
        .await
        .unwrap();
    a.sweep(&transports).await;
    let pending = a.database.pending_incoming_enrollment_requests().unwrap();
    approve_enrollment_request(
        &a.database,
        &a.identity,
        &a.keys(),
        &pending[0].request_id,
        &transports,
    )
    .await
    .unwrap();
    b.sweep(&transports).await;
    let grant_cbor: Vec<u8> = b
        .database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT pending_grant_cbor FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let grant = decode_signed_enrollment_grant(&grant_cbor).unwrap().grant;
    assert_eq!(grant.sealed_epoch_key[0], 0x02);
    assert_eq!(grant.earlier_epoch_keys.len(), 2);
    let wrong_seed = generate_mlkem_seed();
    for entry in &grant.earlier_epoch_keys {
        assert_eq!(entry.sealed_key[0], 0x02, "epoch {}", entry.key_epoch);
        let opened = try_open_sealed_box(
            &b.identity.x25519_secret,
            &b.identity.mlkem_seed,
            &entry.sealed_key,
        );
        assert_eq!(
            opened,
            Some(a.epoch_keys.get(entry.key_epoch).unwrap().to_vec()),
            "epoch {}",
            entry.key_epoch
        );
        assert_eq!(
            try_open_sealed_box(&b.identity.x25519_secret, &wrong_seed, &entry.sealed_key),
            None,
            "a wrong ML-KEM seed must not open the box, epoch {}",
            entry.key_epoch
        );
        assert_eq!(
            try_open_sealed_box(&[9u8; 32], &b.identity.mlkem_seed, &entry.sealed_key),
            None,
            "a wrong X25519 secret must not open the box, epoch {}",
            entry.key_epoch
        );
    }
}

/// T4 (protocol 5): a rotation carrying only a v1-format stanza is never
/// opened — the epoch it names is not adopted.
#[tokio::test]
async fn a_v1_format_stanza_is_never_opened_by_a_rotation() {
    let transports = fake_transports("shared");
    let (a, b, _phrase) = founder_with_peer(&transports).await;
    let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) =
        a.database.recovery_public_keys().unwrap().unwrap();
    let planted = sign_key_rotation(
        &a.identity.hybrid_signing_key(),
        KeyRotation {
            key_epoch: 1,
            initiator_device_id: a.identity.device_id,
            roster: a.database.full_roster_snapshot().unwrap(),
            sealed_stanzas: vec![ByteBuf::from(v1_format_box())],
            recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
            recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
            recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
            recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
            created_at_ms: now_ms(),
        },
        RotationProof::Successor {
            previous_k_epoch: &a.epoch_keys.get(0).unwrap(),
        },
    )
    .unwrap();
    publish_to_all(&transports, &encode_signed_key_rotation(&planted).unwrap()).await;

    b.sweep(&transports).await;
    assert_eq!(b.active_epoch(), 0);
    assert!(b.epoch_keys.get(1).is_none());
}

/// T4 (protocol 5): a grant carrying a v1-format stanza is never staged as
/// importable, whether the stanza is the current key or one earlier key.
#[tokio::test]
async fn a_v1_format_stanza_is_never_opened_by_a_grant() {
    for tamper_current in [true, false] {
        let transports = fake_transports("shared");
        let a = founder_with_history_across_rotations(&transports).await;
        let b = Member::new();
        publish_enrollment_request(&b.database, &b.identity, &transports)
            .await
            .unwrap();
        a.sweep(&transports).await;
        let pending = a.database.pending_incoming_enrollment_requests().unwrap();
        approve_enrollment_request(
            &a.database,
            &a.identity,
            &a.keys(),
            &pending[0].request_id,
            &transports,
        )
        .await
        .unwrap();
        b.sweep(&transports).await;
        let (request_id, grant_cbor): (String, Vec<u8>) = b
            .database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT request_id, pending_grant_cbor FROM replicated_sync_enrollment_requests WHERE direction='outgoing'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let mut grant = decode_signed_enrollment_grant(&grant_cbor).unwrap().grant;
        if tamper_current {
            grant.sealed_epoch_key = ByteBuf::from(v1_format_box());
        } else {
            grant.earlier_epoch_keys[0].sealed_key = ByteBuf::from(v1_format_box());
        }
        let resigned = encode_signed_enrollment_grant(
            &sign_enrollment_grant(&a.identity.hybrid_signing_key(), grant).unwrap(),
        )
        .unwrap();
        b.database
            .test_connection()
            .unwrap()
            .execute(
                "UPDATE replicated_sync_enrollment_requests SET pending_grant_cbor=?1 WHERE request_id=?2",
                params![resigned, request_id],
            )
            .unwrap();
        let error = confirm_and_import_grant(&b.database, &b.identity, &b.epoch_keys, &request_id)
            .await
            .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::NotSealedToThisDevice(_)),
            "{error}"
        );
        assert!(
            (0..=a.active_epoch()).all(|epoch| b.epoch_keys.get(epoch).is_none()),
            "a refused grant stores no keys"
        );
        assert!(!matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::Enrolled { .. }
        ));
    }
}

/// T4 (protocol 5): a `sync_devices` row with a NULL ML-KEM key is skipped
/// by the roster snapshot and by key catch-up, and rotating over it never
/// produces an X25519-only box.
#[tokio::test]
async fn a_null_mlkem_row_is_skipped_by_the_roster_and_never_sealed_to() {
    let transports = fake_transports("shared");
    let (a, b, _phrase) = founder_with_peer(&transports).await;
    let peer = encode_id(b.identity.device_id.as_bytes());
    // A lagging head for the peer, so key catch-up would otherwise list it.
    a.database
        .test_connection()
        .unwrap()
        .execute(
            "INSERT INTO sync_remote_states(device_id, last_head_epoch) VALUES (?1, 0)",
            params![peer],
        )
        .unwrap();
    assert_eq!(a.database.full_roster_snapshot().unwrap().len(), 2);
    assert!(a
        .database
        .peers_behind_epoch(1)
        .unwrap()
        .iter()
        .any(|(id, _, _)| id == &peer));

    a.database
        .test_connection()
        .unwrap()
        .execute(
            "UPDATE sync_devices SET mlkem_public=NULL WHERE device_id=?1",
            params![peer],
        )
        .unwrap();
    let roster = a.database.full_roster_snapshot().unwrap();
    assert_eq!(roster.len(), 1);
    assert!(roster
        .iter()
        .all(|entry| encode_id(entry.device_id.as_bytes()) != peer));
    assert!(a
        .database
        .peers_behind_epoch(1)
        .unwrap()
        .iter()
        .all(|(id, _, _)| id != &peer));

    a.rotate(&transports).await;
    let (_, rotation) = rotation_at(&transports[0], 1).await;
    assert!(rotation
        .rotation
        .roster
        .iter()
        .all(|entry| encode_id(entry.device_id.as_bytes()) != peer));
    // The rotator itself plus the recovery stanza, and every stanza is a
    // hybrid v2 box.
    assert_eq!(rotation.rotation.sealed_stanzas.len(), 2);
    for stanza in &rotation.rotation.sealed_stanzas {
        assert_eq!(stanza[0], 0x02);
    }
    assert!(try_open_sealed_box(
        &a.identity.x25519_secret,
        &a.identity.mlkem_seed,
        &rotation.rotation.sealed_stanzas[0]
    )
    .is_some());
}

fn fields(names: &[&str]) -> std::collections::BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn snippet_payload(id: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "body": "body",
        "createdAt": "2026-01-01T00:00:00Z",
    })
}

/// Join codes end to end, over real sync folders (and S3 through the
/// fake server), with an explicit clock.
mod join_code_flows {
    use super::*;
    use crate::replicated_sync::{
        build_configured_transports, build_transport_from_row, ConfiguredTransport,
    };
    use threestrands_sync_envelope::{
        decode_join_code, decode_signed_invitation, encode_join_code, encode_signed_invitation,
        encode_signed_invitation_redemption, invite_x25519_secret, sign_invitation,
        sign_invitation_redemption, Invitation, InvitationRedemption, SignedDeviceHead,
    };

    use std::time::Duration;
    use threestrands_sync_transport::{
        HeadLocator, ObjectLocator, ScanPage, TransportCapabilities, TransportError,
        TransportHealth, TransportInstanceId,
    };
    use tokio::sync::Notify;

    /// Lets tests stop an invitation write after it has started without slowing
    /// down rotations, redemptions, or the test clock.
    struct PausedInvitationTransport {
        store: FakeTransport,
        started: Notify,
        release: Notify,
        saved: Notify,
        removed: Notify,
    }

    impl PausedInvitationTransport {
        fn new(id: &str) -> Self {
            Self {
                store: FakeTransport::new(id),
                started: Notify::new(),
                release: Notify::new(),
                saved: Notify::new(),
                removed: Notify::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl SyncTransport for PausedInvitationTransport {
        fn instance_id(&self) -> TransportInstanceId {
            self.store.instance_id()
        }

        fn capabilities(&self) -> TransportCapabilities {
            self.store.capabilities()
        }

        async fn put_object(
            &self,
            cid: &TransportCid,
            bytes: &[u8],
        ) -> Result<ObjectLocator, TransportError> {
            if decode_signed_invitation(bytes).is_err() {
                return self.store.put_object(cid, bytes).await;
            }
            self.started.notify_one();
            self.release.notified().await;
            let result = self.store.put_object(cid, bytes).await;
            if result.is_ok() {
                self.saved.notify_one();
            }
            result
        }

        async fn get_object(&self, cid: &TransportCid) -> Result<Vec<u8>, TransportError> {
            self.store.get_object(cid).await
        }

        async fn publish_head(
            &self,
            head: &SignedDeviceHead,
        ) -> Result<HeadLocator, TransportError> {
            self.store.publish_head(head).await
        }

        async fn resolve_heads(
            &self,
            known: &[HeadLocator],
        ) -> Result<Vec<SignedDeviceHead>, TransportError> {
            self.store.resolve_heads(known).await
        }

        async fn scan(&self, cursor: Option<&str>) -> Result<Option<ScanPage>, TransportError> {
            self.store.scan(cursor).await
        }

        async fn delete_object(&self, cid: &TransportCid) -> Result<(), TransportError> {
            let existed = self.store.get_object(cid).await.is_ok();
            self.store.delete_object(cid).await?;
            if existed {
                self.removed.notify_one();
            }
            Ok(())
        }

        async fn health(&self) -> Result<TransportHealth, TransportError> {
            self.store.health().await
        }
    }

    async fn within_deadline<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), future)
            .await
            .expect("invitation operation stalled")
    }

    fn folder_choice(folder: &crate::test_util::TempDir, index: usize) -> JoinFolderChoice {
        JoinFolderChoice {
            connector_index: index,
            path: folder.path().to_string_lossy().into_owned(),
        }
    }

    struct Device {
        database: Arc<Database>,
        identity: DeviceIdentity,
        epoch_keys: FakeEpochKeyStore,
    }

    impl Device {
        fn new() -> Self {
            let database = Arc::new(Database::open_memory());
            let identity = test_identity(&database);
            Self {
                database,
                identity,
                epoch_keys: FakeEpochKeyStore::default(),
            }
        }

        fn keys(&self) -> LocalKeys {
            local_keys_for(&self.database, &self.identity, &self.epoch_keys)
        }

        async fn transports(&self) -> Vec<Arc<dyn SyncTransport>> {
            build_configured_transports(&self.database).await
        }

        async fn sweep(&self) {
            run_enrollment_sweep(
                &self.database,
                &self.identity,
                &self.epoch_keys,
                &self.transports().await,
            )
            .await
            .unwrap();
        }

        async fn process(&self, now: i64) -> bool {
            process_join_codes(
                &self.database,
                &self.identity,
                &self.keys(),
                &self.epoch_keys,
                &self.transports().await,
                now,
            )
            .await
            .unwrap()
        }

        fn active_epoch(&self) -> u32 {
            self.database
                .test_connection()
                .unwrap()
                .query_row(
                    "SELECT active_epoch FROM sync_spaces WHERE id=?1",
                    params![SPACE_ID],
                    |row| row.get(0),
                )
                .unwrap()
        }

        fn trusts(&self, other: &Device) -> bool {
            self.database
                .known_device_roster()
                .unwrap()
                .iter()
                .any(|(id, _)| *id == other.identity.device_id)
        }

        fn awaiting_admission(&self) -> Option<String> {
            match self.database.enrollment_status().unwrap() {
                EnrollmentStatus::Enrolled {
                    awaiting_admission_from,
                    ..
                } => awaiting_admission_from,
                other => panic!("expected Enrolled, got {other:?}"),
            }
        }

        fn device_id_hex(&self) -> String {
            encode_id(self.identity.device_id.as_bytes())
        }
    }

    fn choice(instance_id: &str, include_credentials: bool) -> JoinCodeConnectorChoice {
        JoinCodeConnectorChoice {
            instance_id: instance_id.to_string(),
            include_credentials,
        }
    }

    /// A (genesis) and C (joined by recovery phrase) sharing `folder`.
    async fn group(folder: &crate::test_util::TempDir) -> (Device, Device) {
        let a = Device::new();
        a.database
            .add_folder_transport("folder-a", folder.path())
            .unwrap();
        let phrase = begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();
        let c = Device::new();
        c.database
            .add_folder_transport("folder-c", folder.path())
            .unwrap();
        join_with_recovery_phrase(
            &c.database,
            &c.identity,
            &c.epoch_keys,
            &phrase,
            &c.transports().await,
        )
        .await
        .unwrap();
        a.sweep().await;
        (a, c)
    }

    async fn open_transport(row: ConfiguredTransport) -> Option<Arc<dyn SyncTransport>> {
        build_transport_from_row(&row).await
    }

    async fn create(a: &Device, now: i64) -> String {
        create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("folder-a", true)],
            24,
            now,
            open_transport,
        )
        .await
        .unwrap()
    }

    async fn join(
        device: &Device,
        code: &str,
        folder: &crate::test_util::TempDir,
        now: i64,
    ) -> EnrollmentResult<()> {
        join_with_code(
            &device.database,
            &device.identity,
            &device.epoch_keys,
            code,
            &[folder_choice(&folder, 0)],
            vec![],
            now,
        )
        .await
    }

    fn snippet_name(database: &Database, id: &str) -> Option<String> {
        database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT name FROM snippets WHERE id=?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
    }

    #[tokio::test]
    async fn a_join_code_adds_a_device_that_every_member_then_trusts() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, c) = group(&folder).await;
        a.database
            .record_replicated_write(
                EntityType::Snippet,
                "a-1",
                &fields(&["id", "name", "body", "createdAt"]),
                &snippet_payload("a-1", "Before B"),
            )
            .unwrap();
        push_local_state(&a.database, &a.keys(), &a.transports().await)
            .await
            .unwrap();

        let now = now_ms();
        let code = create(&a, now).await;
        assert!(code.starts_with("TSJOIN1-"));
        let epoch_before = a.active_epoch();

        let b = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();
        // B's connector is saved, it can read at once, and it's waiting.
        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "folder");
        assert!(b.awaiting_admission().is_some());
        pull_from_transports(&b.database, &b.keys(), &b.transports().await)
            .await
            .unwrap();
        assert_eq!(
            snippet_name(&b.database, "a-1").as_deref(),
            Some("Before B")
        );
        assert!(!c.trusts(&b));

        // A admits B by rotating; C and B apply that rotation.
        a.sweep().await;
        assert!(a.process(now + 2_000).await);
        assert_eq!(a.active_epoch(), epoch_before + 1);
        assert!(a.trusts(&b));
        c.sweep().await;
        b.sweep().await;
        assert!(c.trusts(&b));
        assert_eq!(b.awaiting_admission(), None);
        assert_eq!(b.active_epoch(), epoch_before + 1);

        // Everyone can see how B joined.
        let notices = c.database.join_code_notices().unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, "joined");
        assert_eq!(notices[0].device_id, b.device_id_hex());
        assert_eq!(
            notices[0].inviter_device_id.as_deref(),
            Some(a.device_id_hex().as_str())
        );
        c.database
            .dismiss_join_code_notice(&notices[0].redemption_cid)
            .unwrap();
        assert!(c.database.join_code_notices().unwrap().is_empty());
        let roster = c.database.device_roster().unwrap();
        assert!(
            roster
                .iter()
                .find(|entry| entry.device_id == b.device_id_hex())
                .unwrap()
                .joined_with_join_code
        );
        assert!(
            !roster
                .iter()
                .find(|entry| entry.device_id == a.device_id_hex())
                .unwrap()
                .joined_with_join_code
        );
        assert!(
            b.database
                .device_roster()
                .unwrap()
                .iter()
                .find(|entry| entry.is_self)
                .unwrap()
                .joined_with_join_code
        );
        let codes = a.database.outstanding_join_codes().unwrap();
        assert_eq!(codes[0].status, "redeemed");
        assert_eq!(
            codes[0].redeemed_by_device_id.as_deref(),
            Some(b.device_id_hex().as_str())
        );

        // The redeemed invitation stays for members that sync later,
        // then goes once the code would have expired — without another
        // rotation.
        let invitation_cid = TransportCid(decode_join_code(&code).unwrap().invitation_cid);
        assert!(a.transports().await[0]
            .get_object(&invitation_cid)
            .await
            .is_ok());
        let epoch = a.active_epoch();
        assert!(!a.process(now + 25 * 3_600_000).await);
        assert_eq!(a.active_epoch(), epoch);
        assert!(a.transports().await[0]
            .get_object(&invitation_cid)
            .await
            .is_err());

        // B's writes now reach A and C.
        b.database
            .record_replicated_write(
                EntityType::Snippet,
                "b-1",
                &fields(&["id", "name", "body", "createdAt"]),
                &snippet_payload("b-1", "From B"),
            )
            .unwrap();
        push_local_state(&b.database, &b.keys(), &b.transports().await)
            .await
            .unwrap();
        pull_from_transports(&a.database, &a.keys(), &a.transports().await)
            .await
            .unwrap();
        pull_from_transports(&c.database, &c.keys(), &c.transports().await)
            .await
            .unwrap();
        assert_eq!(snippet_name(&a.database, "b-1").as_deref(), Some("From B"));
        assert_eq!(snippet_name(&c.database, "b-1").as_deref(), Some("From B"));
    }

    #[tokio::test]
    async fn joining_with_a_code_seeds_the_inviter_label_until_sync_replaces_it() {
        let folder = crate::test_util::TempDir::named("join-code-inviter-label");
        let (a, _c) = group(&folder).await;
        a.database
            .set_device_label(&a.device_id_hex(), "Joels-MacBook-Air.local")
            .unwrap();
        let now = now_ms();
        let code = create(&a, now).await;

        let b = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();
        assert_eq!(
            b.awaiting_admission().as_deref(),
            Some("Joels-MacBook-Air.local")
        );
        let roster = b.database.device_roster().unwrap();
        let inviter = roster
            .iter()
            .find(|entry| entry.device_id == a.device_id_hex())
            .unwrap();
        assert_eq!(inviter.label.as_deref(), Some("Joels-MacBook-Air.local"));
        assert_eq!(inviter.last_change_at, None);

        let field = format!("deviceName:{}", a.device_id_hex());
        let replicated_rows: i64 = b
            .database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sync_values WHERE entity_type='preferences' AND entity_id='portable' AND field=?1",
                params![field],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(replicated_rows, 0);

        a.database
            .record_replicated_write(
                EntityType::Preferences,
                "portable",
                &fields(&["id"]),
                &serde_json::json!({ "id": "portable" }),
            )
            .unwrap();
        a.database
            .set_device_label(&a.device_id_hex(), "Work MacBook Air")
            .unwrap();
        push_local_state(&a.database, &a.keys(), &a.transports().await)
            .await
            .unwrap();
        pull_from_transports(&b.database, &b.keys(), &b.transports().await)
            .await
            .unwrap();
        let updated = b.database.device_roster().unwrap();
        assert_eq!(
            updated
                .iter()
                .find(|entry| entry.device_id == a.device_id_hex())
                .unwrap()
                .label
                .as_deref(),
            Some("Work MacBook Air")
        );

        b.database
            .materialize_device_name(&a.device_id_hex(), None)
            .unwrap();
        let cleared = b.database.device_roster().unwrap();
        assert_eq!(
            cleared
                .iter()
                .find(|entry| entry.device_id == a.device_id_hex())
                .unwrap()
                .label,
            None
        );
    }

    #[tokio::test]
    async fn joining_with_a_blank_inviter_name_does_not_seed_an_empty_label() {
        let folder = crate::test_util::TempDir::named("join-code-blank-inviter");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let mut parsed = decode_join_code(&create(&a, now).await).unwrap();
        parsed.inviter_name = "   ".to_string();
        let code = encode_join_code(&parsed).unwrap();

        let b = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();
        let roster = b.database.device_roster().unwrap();
        assert_eq!(
            roster
                .iter()
                .find(|entry| entry.device_id == a.device_id_hex())
                .unwrap()
                .label,
            None
        );
    }

    #[tokio::test]
    async fn a_device_joining_by_code_after_a_rotation_reads_history_from_every_epoch() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        a.database
            .record_replicated_write(
                EntityType::Snippet,
                "old",
                &fields(&["id", "name", "body", "createdAt"]),
                &snippet_payload("old", "Old"),
            )
            .unwrap();
        push_local_state(&a.database, &a.keys(), &a.transports().await)
            .await
            .unwrap();

        // A first join code admits B, which rotates the epoch.
        let now = now_ms();
        let b = Device::new();
        join(&b, &create(&a, now).await, &folder, now + 1_000)
            .await
            .unwrap();
        a.sweep().await;
        assert!(a.process(now + 2_000).await);
        let rotated = a.active_epoch();
        a.database
            .record_replicated_write(
                EntityType::Snippet,
                "new",
                &fields(&["id", "name", "body", "createdAt"]),
                &snippet_payload("new", "New"),
            )
            .unwrap();
        push_local_state(&a.database, &a.keys(), &a.transports().await)
            .await
            .unwrap();

        // D joins with a second code, under the rotated epoch.
        let d = Device::new();
        join(&d, &create(&a, now + 3_000).await, &folder, now + 4_000)
            .await
            .unwrap();
        assert_eq!(d.active_epoch(), rotated);
        let outcome = pull_from_transports(&d.database, &d.keys(), &d.transports().await)
            .await
            .unwrap();
        assert_eq!(outcome.failed_transports, 0);
        assert_eq!(snippet_name(&d.database, "old").as_deref(), Some("Old"));
        assert_eq!(snippet_name(&d.database, "new").as_deref(), Some("New"));
    }

    #[tokio::test]
    async fn a_join_code_for_a_group_from_an_earlier_build_is_refused() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        a.transports().await[0]
            .delete_object(&TransportCid(protocol_marker_cid()))
            .await
            .unwrap();
        assert_eq!(
            inspect_sync_space(&a.transports().await).await,
            SyncSpacePresence::Legacy
        );

        let d = Device::new();
        assert!(matches!(
            join(&d, &code, &folder, now + 1_000).await.unwrap_err(),
            EnrollmentError::LegacySpace
        ));
        assert!(d.database.configured_transports().unwrap().is_empty());
        assert!(matches!(
            d.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    /// Objects are scanned in content-address order, so a redemption can
    /// come before the invitation it names. One sweep must still record
    /// it, not leave it for the next cycle.
    #[tokio::test]
    async fn one_sweep_records_a_redemption_scanned_before_its_invitation() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let b = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();
        let invitation_cid = decode_join_code(&code).unwrap().invitation_cid;
        let redemption_cid: String = b
            .database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT redemption_cid FROM replicated_sync_invitations WHERE direction='incoming'",
                [],
                |row| row.get(0),
            )
            .unwrap();

        // Just these two objects, invitation first, scanned in reverse.
        let shared = a.transports().await;
        let reordered = threestrands_sync_transport::fake::FakeTransport::new("reordered");
        for cid in [&invitation_cid, &redemption_cid] {
            let bytes = shared[0]
                .get_object(&TransportCid(cid.clone()))
                .await
                .unwrap();
            reordered
                .put_object(&TransportCid(cid.clone()), &bytes)
                .await
                .unwrap();
        }
        reordered.enable_scan_reordering();
        let transports: Vec<Arc<dyn SyncTransport>> = vec![Arc::new(reordered)];

        run_enrollment_sweep(&c.database, &c.identity, &c.epoch_keys, &transports)
            .await
            .unwrap();
        let state: String = c
            .database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT state FROM replicated_sync_invitation_redemptions WHERE redemption_cid=?1",
                params![redemption_cid],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "observed");
        assert!(c.database.seen_control_object(&redemption_cid).unwrap());
    }

    #[tokio::test]
    async fn a_code_admits_only_its_first_redemption() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let b = Device::new();
        let d = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();
        join(&d, &code, &folder, now + 1_500).await.unwrap();

        a.sweep().await;
        assert!(a.process(now + 2_000).await);
        c.sweep().await;
        d.sweep().await;
        assert!(a.trusts(&b) && c.trusts(&b));
        assert!(!a.trusts(&d) && !c.trusts(&d));
        assert!(d.awaiting_admission().is_some());

        let codes = a.database.outstanding_join_codes().unwrap();
        assert_eq!(codes[0].rejected_attempts, 1);
        let notices = a.database.join_code_notices().unwrap();
        assert!(notices.iter().any(
            |notice| notice.kind == "rejectedAttempt" && notice.device_id == d.device_id_hex()
        ));
        // D never shows as "joined" anywhere.
        assert!(!c
            .database
            .join_code_notices()
            .unwrap()
            .iter()
            .any(|notice| notice.device_id == d.device_id_hex()));
    }

    #[tokio::test]
    async fn a_redemption_arriving_after_expiry_is_rejected_and_the_old_key_stops_working() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let parsed = decode_join_code(&code).unwrap();
        let b = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();

        a.sweep().await;
        let after_expiry = now + 25 * 3_600_000;
        assert!(a.process(after_expiry).await);
        assert!(!a.trusts(&b));
        let codes = a.database.outstanding_join_codes().unwrap();
        assert_eq!(codes[0].status, "expired");
        assert_eq!(codes[0].rejected_attempts, 1);

        // The invitation object is gone, and the new epoch's stanzas
        // don't open with the invite secret.
        let transports = a.transports().await;
        assert!(transports[0]
            .get_object(&TransportCid(parsed.invitation_cid.clone()))
            .await
            .is_err());
        let invite_secret = invite_x25519_secret(&parsed.invite_secret()).to_bytes();
        let invite_mlkem = invite_mlkem_seed(&parsed.invite_secret());
        let mut rotations_checked = 0;
        let page = transports[0].scan(None).await.unwrap().unwrap();
        for locator in page.objects {
            let Ok(bytes) = transports[0].get_object(&locator.cid).await else {
                continue;
            };
            let Ok(rotation) = decode_signed_key_rotation(&bytes) else {
                continue;
            };
            if rotation.rotation.key_epoch == a.active_epoch() {
                rotations_checked += 1;
                assert!(rotation
                    .rotation
                    .sealed_stanzas
                    .iter()
                    .all(
                        |stanza| try_open_sealed_box(&invite_secret, &invite_mlkem, stanza)
                            .is_none()
                    ));
            }
        }
        assert_eq!(rotations_checked, 1);
    }

    #[tokio::test]
    async fn an_unused_code_expires_with_a_rotation_and_its_invitation_is_deleted() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let cid = decode_join_code(&code).unwrap().invitation_cid;
        assert!(
            !a.process(now + 3_600_000).await,
            "still open within its lifetime"
        );
        let epoch = a.active_epoch();
        assert!(a.process(now + 25 * 3_600_000).await);
        assert_eq!(a.active_epoch(), epoch + 1);
        assert_eq!(
            a.database.outstanding_join_codes().unwrap()[0].status,
            "expired"
        );
        assert!(a.transports().await[0]
            .get_object(&TransportCid(cid))
            .await
            .is_err());
        assert!(
            !a.process(now + 26 * 3_600_000).await,
            "an expired code rotates only once"
        );
    }

    #[tokio::test]
    async fn cancelling_a_code_rotates_and_refuses_later_joins() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let cid = decode_join_code(&code).unwrap().invitation_cid;
        let epoch = a.active_epoch();

        cancel_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &a.epoch_keys,
            &a.transports().await,
            &cid,
        )
        .await
        .unwrap();
        assert_eq!(a.active_epoch(), epoch + 1);
        assert_eq!(
            a.database.outstanding_join_codes().unwrap()[0].status,
            "cancelled"
        );
        assert!(cancel_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &a.epoch_keys,
            &a.transports().await,
            &cid
        )
        .await
        .is_err());

        let b = Device::new();
        let error = join(&b, &code, &folder, now + 1_000).await.unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationNotFound),
            "{error}"
        );
        assert!(b.database.configured_transports().unwrap().is_empty());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    #[tokio::test]
    async fn a_redemption_that_raced_a_cancellation_is_rejected() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let b = Device::new();
        join(&b, &code, &folder, now + 1_000).await.unwrap();
        let cid = decode_join_code(&code).unwrap().invitation_cid;
        cancel_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &a.epoch_keys,
            &a.transports().await,
            &cid,
        )
        .await
        .unwrap();
        a.sweep().await;
        assert!(!a.process(now + 2_000).await);
        assert!(!a.trusts(&b));
        assert_eq!(
            a.database.outstanding_join_codes().unwrap()[0].rejected_attempts,
            1
        );
    }

    #[tokio::test]
    async fn a_code_pointing_at_the_wrong_object_or_with_the_wrong_secret_saves_nothing() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = decode_join_code(&create(&a, now).await).unwrap();

        let mut missing = code.clone();
        missing.invitation_cid = compute_cid(b"no such invitation");
        let b = Device::new();
        let error = join(&b, &encode_join_code(&missing).unwrap(), &folder, now)
            .await
            .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationNotFound),
            "{error}"
        );

        let mut wrong_secret = code.clone();
        wrong_secret.invite_secret = ByteBuf::from(vec![9u8; 32]);
        let error = join(&b, &encode_join_code(&wrong_secret).unwrap(), &folder, now)
            .await
            .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationDamaged),
            "{error}"
        );

        assert!(b.database.configured_transports().unwrap().is_empty());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
        assert!(verify_fetched_invitation(b"not the invitation", &code).is_err());
    }

    #[tokio::test]
    async fn a_planted_look_alike_invitation_is_never_used() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = decode_join_code(&create(&a, now).await).unwrap();
        let secret = code.invite_secret();

        // Someone with write access to the folder publishes an
        // invitation with the same (public) invite keys but their own
        // roster and epoch key.
        let mallory_key = threestrands_sync_envelope::HybridSigningKey::generate();
        let mallory_vk = mallory_key.verifying_key();
        let mallory_id = EnvelopeDeviceId::from_bytes([0xee; 16]);
        let invite_vk =
            threestrands_sync_envelope::invite_hybrid_signing_key(&secret).verifying_key();
        let invite_x25519_public = X25519PublicKey::from(&invite_x25519_secret(&secret)).to_bytes();
        let invite_mlkem_public = mlkem_encapsulation_key_from_seed(&invite_mlkem_seed(&secret));
        let invite_recipient = threestrands_sync_envelope::KemRecipient::new(
            invite_x25519_public,
            invite_mlkem_public,
        );
        let planted = sign_invitation(
            &mallory_key,
            Invitation {
                inviter_device_id: mallory_id,
                invite_ed25519_public: ByteBuf::from(invite_vk.ed25519().to_bytes().to_vec()),
                invite_mldsa_public: ByteBuf::from(invite_vk.mldsa_bytes().to_vec()),
                invite_x25519_public: ByteBuf::from(invite_x25519_public.to_vec()),
                invite_mlkem_public: ByteBuf::from(invite_mlkem_public.to_vec()),
                key_epoch: 0,
                sealed_epoch_key: ByteBuf::from(
                    seal_to_recipient(&invite_recipient, &[0x42; 32])
                        .expect("invite recipient is valid"),
                ),
                roster: vec![RosterEntry {
                    device_id: mallory_id,
                    ed25519_public: ByteBuf::from(mallory_vk.ed25519().to_bytes().to_vec()),
                    x25519_public: ByteBuf::from(vec![1u8; 32]),
                    mlkem_public: ByteBuf::from(valid_mlkem_public(1)),
                    mldsa_public: ByteBuf::from(mallory_vk.mldsa_bytes().to_vec()),
                    status: "active".to_string(),
                }],
                recovery_ed25519_public: ByteBuf::from(vec![2u8; 32]),
                recovery_x25519_public: ByteBuf::from(vec![3u8; 32]),
                recovery_mlkem_public: ByteBuf::from(valid_mlkem_public(3)),
                recovery_mldsa_public: ByteBuf::from(valid_mldsa_public(3)),
                created_at_ms: now,
                expires_at_ms: now + 3_600_000,
                earlier_epoch_keys: vec![],
            },
        )
        .unwrap();
        let planted_bytes = encode_signed_invitation(&planted).unwrap();
        publish_to_all(&a.transports().await, &planted_bytes).await;
        assert!(verify_fetched_invitation(&planted_bytes, &code).is_err());

        let b = Device::new();
        join(&b, &encode_join_code(&code).unwrap(), &folder, now)
            .await
            .unwrap();
        assert!(b.trusts(&a));
        assert!(!b
            .database
            .known_device_roster()
            .unwrap()
            .iter()
            .any(|(id, _)| *id == mallory_id));
    }

    #[tokio::test]
    async fn a_redemption_without_the_code_or_reusing_a_device_id_is_never_admitted() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, c) = group(&folder).await;
        let now = now_ms();
        let code = decode_join_code(&create(&a, now).await).unwrap();
        let transports = a.transports().await;
        let intruder = threestrands_sync_envelope::HybridSigningKey::generate();
        let intruder_vk = intruder.verifying_key();

        // Signed with an invite key that isn't the code's.
        let forged = sign_invitation_redemption(
            &threestrands_sync_envelope::invite_hybrid_signing_key(&[7u8; 32]),
            &intruder,
            InvitationRedemption {
                invitation_cid: code.invitation_cid.clone(),
                device_id: EnvelopeDeviceId::from_bytes([0xab; 16]),
                ed25519_public: ByteBuf::from(intruder_vk.ed25519().to_bytes().to_vec()),
                x25519_public: ByteBuf::from(vec![4u8; 32]),
                mlkem_public: ByteBuf::from(valid_mlkem_public(4)),
                mldsa_public: ByteBuf::from(intruder_vk.mldsa_bytes().to_vec()),
                device_name: "Intruder".to_string(),
                created_at_ms: now,
            },
        )
        .unwrap();
        publish_to_all(
            &transports,
            &encode_signed_invitation_redemption(&forged).unwrap(),
        )
        .await;

        // Holding the code, but claiming C's device id to replace C's keys.
        let hijack = sign_invitation_redemption(
            &threestrands_sync_envelope::invite_hybrid_signing_key(&code.invite_secret()),
            &intruder,
            InvitationRedemption {
                invitation_cid: code.invitation_cid.clone(),
                device_id: c.identity.device_id,
                ed25519_public: ByteBuf::from(intruder_vk.ed25519().to_bytes().to_vec()),
                x25519_public: ByteBuf::from(vec![5u8; 32]),
                mlkem_public: ByteBuf::from(valid_mlkem_public(5)),
                mldsa_public: ByteBuf::from(intruder_vk.mldsa_bytes().to_vec()),
                device_name: "Not C".to_string(),
                created_at_ms: now + 1,
            },
        )
        .unwrap();
        publish_to_all(
            &transports,
            &encode_signed_invitation_redemption(&hijack).unwrap(),
        )
        .await;

        a.sweep().await;
        assert!(!a.process(now + 2_000).await);
        let c_key = a
            .database
            .known_device_roster()
            .unwrap()
            .into_iter()
            .find(|(id, _)| *id == c.identity.device_id)
            .unwrap()
            .1;
        assert_eq!(c_key, c.identity.hybrid_verifying_key());
        let codes = a.database.outstanding_join_codes().unwrap();
        assert_eq!(codes[0].status, "open");
        assert_eq!(
            codes[0].rejected_attempts, 1,
            "only the code-holding attempt is recorded"
        );
    }

    #[tokio::test]
    async fn an_invitation_alone_is_not_evidence_of_a_group() {
        let transports = fake_transports("empty");
        let key = threestrands_sync_envelope::HybridSigningKey::generate();
        let vk = key.verifying_key();
        let id = EnvelopeDeviceId::from_bytes([1; 16]);
        let invitation = sign_invitation(
            &key,
            Invitation {
                inviter_device_id: id,
                invite_ed25519_public: ByteBuf::from(vec![1u8; 32]),
                invite_mldsa_public: ByteBuf::from(valid_mldsa_public(1)),
                invite_x25519_public: ByteBuf::from(vec![2u8; 32]),
                invite_mlkem_public: ByteBuf::from(valid_mlkem_public(2)),
                key_epoch: 0,
                sealed_epoch_key: ByteBuf::from(vec![3u8; 72]),
                roster: vec![RosterEntry {
                    device_id: id,
                    ed25519_public: ByteBuf::from(vk.ed25519().to_bytes().to_vec()),
                    x25519_public: ByteBuf::from(vec![4u8; 32]),
                    mlkem_public: ByteBuf::from(valid_mlkem_public(4)),
                    mldsa_public: ByteBuf::from(vk.mldsa_bytes().to_vec()),
                    status: "active".to_string(),
                }],
                recovery_ed25519_public: ByteBuf::from(vec![5u8; 32]),
                recovery_x25519_public: ByteBuf::from(vec![6u8; 32]),
                recovery_mlkem_public: ByteBuf::from(valid_mlkem_public(6)),
                recovery_mldsa_public: ByteBuf::from(valid_mldsa_public(6)),
                created_at_ms: 1,
                expires_at_ms: 2,
                earlier_epoch_keys: vec![],
            },
        )
        .unwrap();
        publish_to_all(&transports, &encode_signed_invitation(&invitation).unwrap()).await;
        assert_eq!(
            inspect_sync_space(&transports).await,
            SyncSpacePresence::None
        );
    }

    #[tokio::test]
    async fn joining_is_refused_for_an_enrolled_device_or_an_expired_code() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;
        let error = join(&c, &code, &folder, now).await.unwrap_err();
        assert!(matches!(error, EnrollmentError::AlreadyEnrolled), "{error}");

        let b = Device::new();
        let error = join(&b, &code, &folder, now + 25 * 3_600_000)
            .await
            .unwrap_err();
        assert!(matches!(error, EnrollmentError::JoinCodeExpired), "{error}");
        assert!(b.database.configured_transports().unwrap().is_empty());

        let error = join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![],
            now,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&error, EnrollmentError::Invalid(message) if message.contains("Choose this device's copy")),
            "{error}"
        );
    }

    #[tokio::test]
    async fn leaving_the_group_forgets_join_codes() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        create(&a, now_ms()).await;
        let b = Device::new();
        join(&b, &create(&a, now_ms()).await, &folder, now_ms())
            .await
            .unwrap();
        a.sweep().await;
        a.database.leave_sync_space().unwrap();
        b.database.leave_sync_space().unwrap();
        for database in [&a.database, &b.database] {
            let count: i64 = database
                .test_connection()
                .unwrap()
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM replicated_sync_invitations) + (SELECT COUNT(*) FROM replicated_sync_invitation_redemptions)",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[tokio::test]
    async fn a_join_code_is_ready_while_other_connectors_are_still_writing() {
        let folder = crate::test_util::TempDir::named("join-code-concurrent");
        let (a, _c) = group(&folder).await;
        let _extra_folders: Vec<_> = ["slow-selected", "unchecked"]
            .into_iter()
            .map(|id| {
                let dir = crate::test_util::TempDir::named(&format!("join-code-concurrent-{id}"));
                a.database.add_folder_transport(id, dir.path()).unwrap();
                dir
            })
            .collect();
        let slow = Arc::new(PausedInvitationTransport::new("slow-selected"));
        let unchecked = Arc::new(PausedInvitationTransport::new("unchecked"));
        let fast = Arc::new(FakeTransport::new("folder-a"));

        let code = within_deadline(create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("slow-selected", false), choice("folder-a", false)],
            1,
            now_ms(),
            |row| {
                let slow = slow.clone();
                let unchecked = unchecked.clone();
                let fast = fast.clone();
                async move {
                    let transport: Arc<dyn SyncTransport> = match row.instance_id.as_str() {
                        "slow-selected" => slow,
                        "unchecked" => unchecked,
                        _ => {
                            // The fast connector can only open after the slow
                            // selected write has started.
                            slow.started.notified().await;
                            fast
                        }
                    };
                    Some(transport)
                }
            },
        ))
        .await
        .unwrap();
        let code = decode_join_code(&code).unwrap();
        let cid = TransportCid(code.invitation_cid.clone());
        let bytes = fast.get_object(&cid).await.unwrap();
        assert_eq!(code.connectors.len(), 2);
        assert_eq!(
            a.database.outstanding_join_codes().unwrap()[0].status,
            "open"
        );
        assert!(a.database.seen_control_object(&cid.0).unwrap());

        within_deadline(unchecked.started.notified()).await;
        for transport in [&slow, &unchecked] {
            assert_eq!(
                transport.get_object(&cid).await,
                Err(TransportError::NotFound)
            );
            transport.release.notify_one();
            within_deadline(transport.saved.notified()).await;
            assert_eq!(transport.get_object(&cid).await.unwrap(), bytes);
        }
    }

    #[tokio::test]
    async fn a_late_invitation_write_is_removed_after_cancellation_or_expiry() {
        for expire in [false, true] {
            let folder = crate::test_util::TempDir::named("join-code-late-write");
            let (a, _c) = group(&folder).await;
            let mirror_folder = crate::test_util::TempDir::named("join-code-late-write-mirror");
            a.database
                .add_folder_transport("slow-mirror", mirror_folder.path())
                .unwrap();
            let slow = Arc::new(PausedInvitationTransport::new("slow-mirror"));
            let fast = Arc::new(FakeTransport::new("folder-a"));
            let now = now_ms();
            let code = within_deadline(create_join_code(
                &a.database,
                &a.identity,
                &a.keys(),
                &[choice("folder-a", false)],
                1,
                now,
                |row| {
                    let transport: Arc<dyn SyncTransport> = if row.instance_id == "slow-mirror" {
                        slow.clone()
                    } else {
                        fast.clone()
                    };
                    std::future::ready(Some(transport))
                },
            ))
            .await
            .unwrap();
            let code = decode_join_code(&code).unwrap();
            within_deadline(slow.started.notified()).await;

            let transports: Vec<Arc<dyn SyncTransport>> = vec![fast.clone(), slow.clone()];
            if expire {
                process_join_codes(
                    &a.database,
                    &a.identity,
                    &a.keys(),
                    &a.epoch_keys,
                    &transports,
                    code.expires_at_ms + 1,
                )
                .await
                .unwrap();
            } else {
                cancel_join_code(
                    &a.database,
                    &a.identity,
                    &a.keys(),
                    &a.epoch_keys,
                    &transports,
                    &code.invitation_cid,
                )
                .await
                .unwrap();
            }

            slow.release.notify_one();
            within_deadline(slow.removed.notified()).await;
            let cid = TransportCid(code.invitation_cid);
            assert_eq!(slow.get_object(&cid).await, Err(TransportError::NotFound));
            assert_eq!(fast.get_object(&cid).await, Err(TransportError::NotFound));
        }
    }

    #[tokio::test]
    async fn a_failed_background_write_retries_while_the_code_is_open() {
        let folder = crate::test_util::TempDir::named("join-code-retry");
        let (a, _c) = group(&folder).await;
        let mirror_folder = crate::test_util::TempDir::named("join-code-retry-mirror");
        a.database
            .add_folder_transport("retry-mirror", mirror_folder.path())
            .unwrap();
        let mirror = Arc::new(PausedInvitationTransport::new("retry-mirror"));
        mirror.store.inject_transient_outage(1);
        let fast = Arc::new(FakeTransport::new("folder-a"));
        let code = within_deadline(create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("folder-a", false)],
            1,
            now_ms(),
            |row| {
                let transport: Arc<dyn SyncTransport> = if row.instance_id == "retry-mirror" {
                    mirror.clone()
                } else {
                    fast.clone()
                };
                std::future::ready(Some(transport))
            },
        ))
        .await
        .unwrap();
        within_deadline(mirror.started.notified()).await;
        tokio::time::pause();
        mirror.release.notify_one();
        let retry_delay = Duration::from_secs(crate::backoff::retry_delay_secs(1) as u64);
        tokio::time::timeout(
            retry_delay + Duration::from_secs(5),
            mirror.started.notified(),
        )
        .await
        .expect("background copy was not retried");
        mirror.release.notify_one();
        within_deadline(mirror.saved.notified()).await;
        let cid = TransportCid(decode_join_code(&code).unwrap().invitation_cid);
        assert_eq!(mirror.get_object(&cid).await, fast.get_object(&cid).await);
    }

    #[tokio::test]
    async fn failed_selected_connectors_do_not_create_an_invitation_on_unchecked_storage() {
        let folder = crate::test_util::TempDir::named("join-code-failed-selection");
        let (a, _c) = group(&folder).await;
        let unchecked_folder =
            crate::test_util::TempDir::named("join-code-failed-selection-unchecked");
        a.database
            .add_folder_transport("unchecked", unchecked_folder.path())
            .unwrap();
        let fast = Arc::new(FakeTransport::new("folder-a"));
        fast.set_authentication_failure(true);
        let error = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("folder-a", false)],
            1,
            now_ms(),
            |row| {
                let fast = fast.clone();
                async move {
                    assert_eq!(row.instance_id, "folder-a");
                    Some(fast as Arc<dyn SyncTransport>)
                }
            },
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationPublishFailed(names) if names.contains("join-code-failed-selection"))
        );
        assert!(a.database.outstanding_join_codes().unwrap().is_empty());
    }

    #[tokio::test]
    async fn creating_a_code_validates_lifetime_and_connectors() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let create_for = |hours: u32, choices: Vec<JoinCodeConnectorChoice>| {
            let a = &a;
            async move {
                create_join_code(
                    &a.database,
                    &a.identity,
                    &a.keys(),
                    &choices,
                    hours,
                    now,
                    open_transport,
                )
                .await
            }
        };
        for (hours, ok) in [
            (MIN_JOIN_CODE_HOURS - 1, false),
            (MIN_JOIN_CODE_HOURS, true),
            (MIN_JOIN_CODE_HOURS + 1, true),
            (MAX_JOIN_CODE_HOURS - 1, true),
            (MAX_JOIN_CODE_HOURS, true),
            (MAX_JOIN_CODE_HOURS + 1, false),
        ] {
            assert_eq!(
                create_for(hours, vec![choice("folder-a", true)])
                    .await
                    .is_ok(),
                ok,
                "{hours} hours"
            );
        }
        assert!(create_for(24, vec![]).await.is_err());
        assert!(create_for(24, vec![choice("missing", true)]).await.is_err());
        let too_many = vec![
            choice("folder-a", true);
            threestrands_sync_envelope::limits::MAX_JOIN_CONNECTORS + 1
        ];
        let before = a.database.outstanding_join_codes().unwrap().len();
        assert!(create_for(24, too_many).await.is_err());
        assert_eq!(
            a.database.outstanding_join_codes().unwrap().len(),
            before,
            "nothing published for a code that can't encode"
        );
    }

    /// Every text or blob value in every table, for "this secret is
    /// stored nowhere in SQLite" assertions.
    fn database_contains(database: &Database, needle: &[u8]) -> bool {
        let connection = database.test_connection().unwrap();
        let tables: Vec<String> = connection
            .prepare("SELECT name FROM sqlite_master WHERE type='table'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for table in tables {
            let mut statement = connection
                .prepare(&format!("SELECT * FROM \"{table}\""))
                .unwrap();
            let columns = statement.column_count();
            let mut rows = statement.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for index in 0..columns {
                    let bytes: &[u8] = match row.get_ref(index).unwrap() {
                        rusqlite::types::ValueRef::Text(bytes)
                        | rusqlite::types::ValueRef::Blob(bytes) => bytes,
                        _ => continue,
                    };
                    if bytes.windows(needle.len()).any(|window| window == needle) {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[tokio::test]
    async fn a_join_code_over_s3_carries_everything_and_secrets_stay_out_of_sqlite() {
        use crate::s3_transport::fake_server::FakeS3Server;
        let server = FakeS3Server::spawn().await;
        let a = Device::new();
        let a_connector = format!("s3-{}", uuid::Uuid::new_v4());
        a.database
            .add_s3_transport(
                &a_connector,
                &server.config("group"),
                &FakeS3Server::credentials(),
            )
            .unwrap();
        begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();

        let now = now_ms();
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice(&a_connector, true)],
            1,
            now,
            open_transport,
        )
        .await
        .unwrap();
        let secret = decode_join_code(&code).unwrap().invite_secret();
        assert!(!database_contains(&a.database, code.as_bytes()));
        assert!(!database_contains(&a.database, &secret));
        assert!(!database_contains(
            &a.database,
            crate::s3_transport::fake_server::SECRET_KEY.as_bytes()
        ));

        let preview = preview_join_code(&code, now).unwrap();
        assert_eq!(preview.connectors.len(), 1);
        assert!(preview.connectors[0].supported && preview.connectors[0].credentials_included);
        assert!(!preview.connectors[0].needs_credentials && !preview.connectors[0].needs_folder);

        // No input beyond the code.
        let b = Device::new();
        join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![],
            now,
        )
        .await
        .unwrap();
        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "s3");
        assert!(!database_contains(
            &b.database,
            crate::s3_transport::fake_server::SECRET_KEY.as_bytes()
        ));
        assert!(!database_contains(&b.database, &secret));
        assert_eq!(
            crate::sync_connectors::TransportSecrets::load("s3", &rows[0].instance_id).unwrap(),
            Some(crate::sync_connectors::TransportSecrets::S3(
                FakeS3Server::credentials()
            ))
        );

        a.sweep().await;
        assert!(a.process(now + 1_000).await);
        b.sweep().await;
        assert_eq!(b.awaiting_admission(), None);
    }

    #[tokio::test]
    async fn a_code_without_credentials_asks_the_joiner_for_them() {
        use crate::s3_transport::fake_server::FakeS3Server;
        let server = FakeS3Server::spawn().await;
        let a = Device::new();
        let a_connector = format!("s3-{}", uuid::Uuid::new_v4());
        a.database
            .add_s3_transport(
                &a_connector,
                &server.config("group"),
                &FakeS3Server::credentials(),
            )
            .unwrap();
        begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();
        let now = now_ms();
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice(&a_connector, false)],
            1,
            now,
            open_transport,
        )
        .await
        .unwrap();
        assert!(decode_join_code(&code).unwrap().connectors[0]
            .secrets_json
            .is_none());
        assert!(preview_join_code(&code, now).unwrap().connectors[0].needs_credentials);

        let b = Device::new();
        let error = join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![],
            now,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&error, EnrollmentError::Connector(message) if message.contains("access key")),
            "{error}"
        );
        let credentials: crate::sync_connectors::ConnectorCredentials =
            serde_json::from_value(serde_json::json!({
                "kind": "s3",
                "accessKeyId": crate::s3_transport::fake_server::ACCESS_KEY,
                "secretAccessKey": crate::s3_transport::fake_server::SECRET_KEY,
            }))
            .unwrap();
        join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![JoinCredentialsChoice {
                connector_index: 0,
                credentials,
            }],
            now,
        )
        .await
        .unwrap();
        assert!(b.awaiting_admission().is_some());
    }

    #[test]
    fn preview_describes_each_connector_without_side_effects() {
        let code = threestrands_sync_envelope::JoinCode {
            version: 1,
            invite_secret: ByteBuf::from(vec![1u8; 32]),
            invitation_cid: compute_cid(b"invitation"),
            inviter_name: "Laptop".to_string(),
            expires_at_ms: 2_000_000_000_000,
            connectors: vec![
                threestrands_sync_envelope::JoinConnector {
                    kind: "folder".to_string(),
                    config_json: r#"{"folderName":"Dropbox Sync","label":"Home"}"#.to_string(),
                    secrets_json: None,
                },
                threestrands_sync_envelope::JoinConnector {
                    kind: "ipfs_rpc".to_string(),
                    config_json: r#"{"baseUrl":"https://rpc.example.org"}"#.to_string(),
                    secrets_json: None,
                },
                threestrands_sync_envelope::JoinConnector {
                    kind: "carrier-pigeon".to_string(),
                    config_json: "{}".to_string(),
                    secrets_json: None,
                },
            ],
        };
        let text = encode_join_code(&code).unwrap();
        let preview = preview_join_code(&text, 1_000).unwrap();
        assert_eq!(preview.inviter_name, "Laptop");
        assert!(!preview.expired);
        assert!(preview_join_code(&text, 3_000_000_000_000).unwrap().expired);
        let folder = &preview.connectors[0];
        assert!(folder.supported && folder.needs_folder);
        assert_eq!(folder.folder_name.as_deref(), Some("Dropbox Sync"));
        assert_eq!(folder.label.as_deref(), Some("Home"));
        // A connector kind from an older version that this one no longer
        // knows previews as unsupported and is skipped when joining.
        let ipfs = &preview.connectors[1];
        assert_eq!(ipfs.kind, "ipfs_rpc");
        assert!(!ipfs.supported && !ipfs.needs_credentials && !ipfs.needs_folder);
        assert_eq!(ipfs.location, "");
        assert!(!preview.connectors[2].supported);

        assert!(matches!(
            preview_join_code("hello", 0).unwrap_err(),
            EnrollmentError::JoinCode(threestrands_sync_envelope::JoinCodeError::NotAJoinCode)
        ));
        assert!(matches!(
            preview_join_code("TSJOIN9-abc", 0).unwrap_err(),
            EnrollmentError::JoinCode(threestrands_sync_envelope::JoinCodeError::NewerVersion)
        ));
    }

    #[test]
    fn connectors_of_unknown_kinds_are_skipped_and_all_unknown_is_an_error() {
        let base = threestrands_sync_envelope::JoinCode {
            version: 1,
            invite_secret: ByteBuf::from(vec![1u8; 32]),
            invitation_cid: compute_cid(b"invitation"),
            inviter_name: String::new(),
            expires_at_ms: 1,
            connectors: vec![threestrands_sync_envelope::JoinConnector {
                kind: "carrier-pigeon".to_string(),
                config_json: "{}".to_string(),
                secrets_json: None,
            }],
        };
        let error = join_codes::prepare_join_connectors(&base, &[], vec![]).unwrap_err();
        assert!(
            matches!(&error, EnrollmentError::Connector(message) if message.contains("Update this app")),
            "{error}"
        );
        let mut mixed = base;
        mixed
            .connectors
            .push(threestrands_sync_envelope::JoinConnector {
                kind: "ipfs_rpc".to_string(),
                config_json: r#"{"baseUrl":"https://rpc.example.org"}"#.to_string(),
                secrets_json: Some(r#"{"token":"t"}"#.to_string()),
            });
        mixed
            .connectors
            .push(threestrands_sync_envelope::JoinConnector {
                kind: "s3".to_string(),
                config_json: r#"{"endpoint":"https://s3.us-east-1.amazonaws.com","region":"us-east-1","bucket":"sync-bucket","prefix":"","pathStyle":false}"#
                    .to_string(),
                secrets_json: Some(
                    r#"{"accessKeyId":"AKIAEXAMPLE","secretAccessKey":"s3-secret-value","sessionToken":null}"#
                        .to_string(),
                ),
            });
        let prepared = join_codes::prepare_join_connectors(&mixed, &[], vec![]).unwrap();
        assert_eq!(prepared.len(), 1);
        assert_eq!(prepared[0].0.kind(), "s3");
    }

    #[tokio::test]
    async fn find_invitation_says_why_the_invitation_could_not_be_fetched() {
        let code = threestrands_sync_envelope::JoinCode {
            version: 1,
            invite_secret: ByteBuf::from(vec![1u8; 32]),
            invitation_cid: compute_cid(b"invitation"),
            inviter_name: String::new(),
            expires_at_ms: 1,
            connectors: vec![],
        };
        let rejecting = threestrands_sync_transport::fake::FakeTransport::new("rejecting");
        rejecting.set_authentication_failure(true);
        let offline = threestrands_sync_transport::fake::FakeTransport::new("offline");
        offline.inject_transient_outage(10);
        let empty = threestrands_sync_transport::fake::FakeTransport::new("empty");
        let as_transports = |list: Vec<threestrands_sync_transport::fake::FakeTransport>| -> Vec<Arc<dyn SyncTransport>> {
            list.into_iter().map(|transport| Arc::new(transport) as Arc<dyn SyncTransport>).collect()
        };

        let error = find_invitation(&code, &as_transports(vec![rejecting]))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(error, EnrollmentError::CredentialsRejected),
            "{error}"
        );
        let error = find_invitation(&code, &as_transports(vec![offline]))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(error, EnrollmentError::StorageUnreachable),
            "{error}"
        );

        // Rejected credentials outrank an outage or an empty connector.
        let rejecting = threestrands_sync_transport::fake::FakeTransport::new("rejecting");
        rejecting.set_authentication_failure(true);
        let offline = threestrands_sync_transport::fake::FakeTransport::new("offline");
        offline.inject_transient_outage(10);
        let error = find_invitation(&code, &as_transports(vec![empty, offline, rejecting]))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(error, EnrollmentError::CredentialsRejected),
            "{error}"
        );

        // An object that doesn't match the code outranks everything.
        let wrong = threestrands_sync_transport::fake::FakeTransport::new("wrong");
        wrong
            .put_object(
                &TransportCid(code.invitation_cid.clone()),
                b"not the invitation",
            )
            .await
            .unwrap();
        let rejecting = threestrands_sync_transport::fake::FakeTransport::new("rejecting");
        rejecting.set_authentication_failure(true);
        let error = find_invitation(&code, &as_transports(vec![rejecting, wrong]))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(error, EnrollmentError::InvitationDamaged),
            "{error}"
        );
    }

    #[tokio::test]
    async fn joining_with_rejected_s3_credentials_says_so_and_saves_nothing() {
        use crate::s3_transport::fake_server::FakeS3Server;
        let server = FakeS3Server::spawn().await;
        let a = Device::new();
        let a_connector = format!("s3-{}", uuid::Uuid::new_v4());
        a.database
            .add_s3_transport(
                &a_connector,
                &server.config("group"),
                &FakeS3Server::credentials(),
            )
            .unwrap();
        begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();
        let now = now_ms();
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice(&a_connector, false)],
            1,
            now,
            open_transport,
        )
        .await
        .unwrap();

        let b = Device::new();
        let wrong: crate::sync_connectors::ConnectorCredentials =
            serde_json::from_value(serde_json::json!({
                "kind": "s3",
                "accessKeyId": crate::s3_transport::fake_server::ACCESS_KEY,
                "secretAccessKey": "a-revoked-secret",
            }))
            .unwrap();
        let error = join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![JoinCredentialsChoice {
                connector_index: 0,
                credentials: wrong,
            }],
            now,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::CredentialsRejected),
            "{error}"
        );
        assert!(b.database.configured_transports().unwrap().is_empty());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    /// T4 (protocol 5): an invitation that names an invite ML-KEM key other
    /// than the one the join-code secret derives is refused before anything
    /// is saved, even when its signature and CID are consistent.
    #[tokio::test]
    async fn an_invitation_whose_invite_mlkem_public_mismatches_the_secret_is_refused() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = decode_join_code(&create(&a, now).await).unwrap();
        let transports = a.transports().await;
        let bytes = transports[0]
            .get_object(&TransportCid(code.invitation_cid.clone()))
            .await
            .unwrap();
        assert!(verify_fetched_invitation(&bytes, &code).is_ok());

        let mut signed = decode_signed_invitation(&bytes).unwrap();
        signed.invitation.invite_mlkem_public = ByteBuf::from(valid_mlkem_public(9));
        let tampered = encode_signed_invitation(
            &sign_invitation(&a.identity.hybrid_signing_key(), signed.invitation.clone()).unwrap(),
        )
        .unwrap();
        // A malicious or buggy inviter would publish both the invitation and
        // the code, so the code names the tampered invitation's CID and only
        // the key mismatch stands in the way.
        let mut tampered_code = code.clone();
        tampered_code.invitation_cid = compute_cid(&tampered);
        publish_to_all(&transports, &tampered).await;

        let verify_error = verify_fetched_invitation(&tampered, &tampered_code)
            .err()
            .unwrap();
        assert!(matches!(verify_error, EnrollmentError::InvitationDamaged));
        let b = Device::new();
        let error = join(
            &b,
            &encode_join_code(&tampered_code).unwrap(),
            &folder,
            now + 1_000,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationDamaged),
            "{error}"
        );
        assert!(b.database.configured_transports().unwrap().is_empty());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    /// T4 (protocol 5): earlier keys in an invitation are hybrid boxes, and
    /// an invitation with one earlier key sealed to someone else is refused
    /// rather than joined with a partial history.
    #[tokio::test]
    async fn an_invitation_with_a_partially_sealed_history_is_refused() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        rotate_epoch(
            &a.database,
            &a.identity,
            &a.keys(),
            &a.epoch_keys,
            &a.transports().await,
            None,
        )
        .await
        .unwrap();
        rotate_epoch(
            &a.database,
            &a.identity,
            &a.keys(),
            &a.epoch_keys,
            &a.transports().await,
            None,
        )
        .await
        .unwrap();
        let now = now_ms();
        let code = decode_join_code(&create(&a, now).await).unwrap();
        let transports = a.transports().await;
        let bytes = transports[0]
            .get_object(&TransportCid(code.invitation_cid.clone()))
            .await
            .unwrap();
        let secret = code.invite_secret();
        let x_secret = invite_x25519_secret(&secret);
        let mlkem_seed = invite_mlkem_seed(&secret);
        let signed = decode_signed_invitation(&bytes).unwrap();
        assert_eq!(signed.invitation.earlier_epoch_keys.len(), 2);
        assert_eq!(signed.invitation.sealed_epoch_key[0], 0x02);
        for entry in &signed.invitation.earlier_epoch_keys {
            assert_eq!(entry.sealed_key[0], 0x02, "epoch {}", entry.key_epoch);
            assert!(
                try_open_sealed_box(&x_secret.to_bytes(), &mlkem_seed, &entry.sealed_key).is_some(),
                "epoch {}",
                entry.key_epoch
            );
        }

        let mut tampered = signed;
        tampered.invitation.earlier_epoch_keys[0].sealed_key = ByteBuf::from(
            seal_to_recipient(
                &threestrands_sync_envelope::KemRecipient::new(
                    [9u8; 32],
                    mlkem_encapsulation_key_from_seed(&[9u8; 64]),
                ),
                &[1u8; 32],
            )
            .expect("stranger recipient is valid"),
        );
        let tampered_bytes = encode_signed_invitation(
            &sign_invitation(
                &a.identity.hybrid_signing_key(),
                tampered.invitation.clone(),
            )
            .unwrap(),
        )
        .unwrap();
        let mut tampered_code = code.clone();
        tampered_code.invitation_cid = compute_cid(&tampered_bytes);
        publish_to_all(&transports, &tampered_bytes).await;

        let b = Device::new();
        let error = join(
            &b,
            &encode_join_code(&tampered_code).unwrap(),
            &folder,
            now + 1_000,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationDamaged),
            "{error}"
        );
        assert!(b.epoch_keys.get(0).is_none());
        assert!(b.epoch_keys.get(1).is_none());
        assert!(b.epoch_keys.get(2).is_none());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    /// T4 (protocol 5): an invitation carrying only a v1-format stanza is
    /// refused and saves nothing.
    #[tokio::test]
    async fn a_v1_format_stanza_in_an_invitation_is_refused() {
        let folder = crate::test_util::TempDir::named("join-code");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = decode_join_code(&create(&a, now).await).unwrap();
        let transports = a.transports().await;
        let bytes = transports[0]
            .get_object(&TransportCid(code.invitation_cid.clone()))
            .await
            .unwrap();
        let mut signed = decode_signed_invitation(&bytes).unwrap();
        signed.invitation.sealed_epoch_key = ByteBuf::from(v1_format_box());
        let tampered = encode_signed_invitation(
            &sign_invitation(&a.identity.hybrid_signing_key(), signed.invitation.clone()).unwrap(),
        )
        .unwrap();
        let mut tampered_code = code.clone();
        tampered_code.invitation_cid = compute_cid(&tampered);
        publish_to_all(&transports, &tampered).await;

        let b = Device::new();
        let error = join(
            &b,
            &encode_join_code(&tampered_code).unwrap(),
            &folder,
            now + 1_000,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error, EnrollmentError::InvitationDamaged),
            "{error}"
        );
        assert!(b.database.configured_transports().unwrap().is_empty());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    #[tokio::test]
    async fn find_invitation_reports_a_missing_object() {
        let code = threestrands_sync_envelope::JoinCode {
            version: 1,
            invite_secret: ByteBuf::from(vec![1u8; 32]),
            invitation_cid: compute_cid(b"invitation"),
            inviter_name: String::new(),
            expires_at_ms: 1,
            connectors: vec![],
        };
        let error = find_invitation(&code, &fake_transports("empty"))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(error, EnrollmentError::InvitationNotFound),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn join_with_code_saves_no_connectors_when_redemption_publish_fails() {
        use std::os::unix::fs::PermissionsExt;

        let folder = crate::test_util::TempDir::named("join-code-publish-fail");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;

        let objects_dir = folder.path().join("threestrands-sync").join("objects");
        let mut locked_dirs = vec![objects_dir.clone()];
        for entry in std::fs::read_dir(&objects_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                locked_dirs.push(path);
            }
        }
        for dir in &locked_dirs {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        }

        let b = Device::new();
        let result = join(&b, &code, &folder, now + 1_000).await;

        for dir in locked_dirs.iter().rev() {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        assert!(
            matches!(result, Err(EnrollmentError::PublishFailed(_))),
            "{result:?}"
        );
        assert!(b.database.configured_transports().unwrap().is_empty());
        assert!(b.epoch_keys.get(0).is_none());
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    #[tokio::test]
    async fn awaiting_admission_reports_expired_join_code_until_admitted() {
        let folder = crate::test_util::TempDir::named("join-code-expired-awaiting");
        let (a, _c) = group(&folder).await;
        let wall_now = now_ms();
        let created_at = wall_now - 2 * 3_600_000;
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("folder-a", true)],
            MIN_JOIN_CODE_HOURS,
            created_at,
            open_transport,
        )
        .await
        .unwrap();

        // Still valid at `created_at + 1_000`, so B joins, but already expired
        // by current wall-clock time while waiting for A to sync.
        let b = Device::new();
        join(&b, &code, &folder, created_at + 1_000).await.unwrap();
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::Enrolled {
                awaiting_admission_from: Some(_),
                awaiting_admission_expired: true,
                ..
            }
        ));
        assert_eq!(
            b.database.awaiting_admission(created_at + 1_000).unwrap().1,
            false
        );

        // Once admitted, both awaiting fields clear.
        b.database.mark_incoming_invitations_admitted().unwrap();
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::Enrolled {
                awaiting_admission_from: None,
                awaiting_admission_expired: false,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn rejoining_with_a_join_code_reuses_existing_folder_and_s3_connectors() {
        use crate::s3_transport::fake_server::FakeS3Server;
        use crate::sync_connectors::{FolderConfig, TransportConfig, TransportSecrets};

        let folder = crate::test_util::TempDir::named("join-code-reuse-folder");
        let server = FakeS3Server::spawn().await;
        let a = Device::new();
        let a_s3_id = format!("s3-a-{}", uuid::Uuid::new_v4());
        a.database
            .add_folder_transport("folder-a", folder.path())
            .unwrap();
        a.database
            .add_s3_transport(
                &a_s3_id,
                &server.config("group"),
                &FakeS3Server::credentials(),
            )
            .unwrap();
        begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();

        let now = now_ms();
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("folder-a", false), choice(&a_s3_id, true)],
            1,
            now,
            open_transport,
        )
        .await
        .unwrap();

        // Device B already has both connectors (with custom labels, disabled
        // folder, and stale S3 credentials) from before leaving the group.
        let b = Device::new();
        let b_folder_id = "existing-folder-b";
        let b_s3_id = format!("existing-s3-b-{}", uuid::Uuid::new_v4());
        let folder_cfg = TransportConfig::Folder(FolderConfig {
            path: folder.path().to_string_lossy().into_owned(),
            label: Some("My iCloud".to_string()),
        });
        b.database
            .add_transport(b_folder_id, &folder_cfg, None)
            .unwrap();
        b.database
            .test_connection()
            .unwrap()
            .execute(
                "UPDATE sync_transports SET enabled=0 WHERE instance_id=?1",
                params![b_folder_id],
            )
            .unwrap();
        let mut b_s3_cfg = server.config("group");
        b_s3_cfg.label = Some("My Bucket".to_string());
        let mut stale_creds = FakeS3Server::credentials();
        stale_creds.secret_access_key = "old-secret".to_string();
        b.database
            .add_s3_transport(&b_s3_id, &b_s3_cfg, &stale_creds)
            .unwrap();

        join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[JoinFolderChoice {
                connector_index: 0,
                path: format!("{}/./", folder.path().display()),
            }],
            vec![],
            now,
        )
        .await
        .unwrap();

        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 2);
        let folder_row = rows.iter().find(|r| r.kind == "folder").unwrap();
        assert_eq!(folder_row.instance_id, b_folder_id);
        assert!(folder_row.enabled);
        assert_eq!(folder_row.config().unwrap().label(), Some("My iCloud"));

        let s3_row = rows.iter().find(|r| r.kind == "s3").unwrap();
        assert_eq!(s3_row.instance_id, b_s3_id);
        assert!(s3_row.enabled);
        assert_eq!(s3_row.config().unwrap().label(), Some("My Bucket"));
        assert_eq!(
            TransportSecrets::load("s3", &b_s3_id).unwrap(),
            Some(TransportSecrets::S3(FakeS3Server::credentials()))
        );
    }

    #[tokio::test]
    async fn join_with_code_deduplicates_duplicate_targets_in_code_and_preexisting_rows() {
        let folder = crate::test_util::TempDir::named("join-code-dedup-targets");
        let (a, _c) = group(&folder).await;
        let now = now_ms();
        let code = create(&a, now).await;

        // Mutate the decoded join code to list the same folder twice, modeling
        // a code created by an older build that allowed duplicate connectors.
        let mut parsed = decode_join_code(&code).unwrap();
        let cloned = parsed.connectors[0].clone();
        parsed.connectors.push(cloned);
        let dup_code = encode_join_code(&parsed).unwrap();

        // Seed B with two pre-existing duplicate rows for the same folder.
        let b = Device::new();
        let path_json = serde_json::json!({ "path": folder.path().to_string_lossy() }).to_string();
        let conn = b.database.test_connection().unwrap();
        conn.execute(
            "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES ('dup-1','folder',?1,1,1)",
            params![path_json],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sync_transports(instance_id,kind,config_json,required,enabled) VALUES ('dup-2','folder',?1,1,1)",
            params![path_json],
        )
        .unwrap();
        drop(conn);

        join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &dup_code,
            &[
                JoinFolderChoice {
                    connector_index: 0,
                    path: folder.path().to_string_lossy().into_owned(),
                },
                JoinFolderChoice {
                    connector_index: 1,
                    path: folder.path().to_string_lossy().into_owned(),
                },
            ],
            vec![],
            now,
        )
        .await
        .unwrap();

        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].instance_id, "dup-1");
        assert!(rows[0].enabled);
    }

    #[test]
    fn join_with_code_rollback_restores_reused_connector_instead_of_deleting_it() {
        use super::super::join_codes::{rollback_join_connectors, JoinConnectorRollback};
        use crate::s3_transport::{S3Config, S3Credentials};
        use crate::sync_connectors::{TransportConfig, TransportSecrets};

        let database = Database::open_memory();
        let existing_id = format!("s3-existing-{}", uuid::Uuid::new_v4());
        let added_id = format!("s3-added-{}", uuid::Uuid::new_v4());

        let old_cfg = S3Config {
            endpoint: "https://s3.us-east-1.amazonaws.com".to_string(),
            region: "us-east-1".to_string(),
            bucket: "existing-bucket".to_string(),
            prefix: "old".to_string(),
            path_style: false,
            label: Some("Original".to_string()),
        };
        let old_json = TransportConfig::S3(old_cfg.clone())
            .to_config_json()
            .unwrap();
        let old_creds = S3Credentials {
            access_key_id: "AKIAOLD".to_string(),
            secret_access_key: "old-secret".to_string(),
            session_token: None,
        };
        let new_creds = S3Credentials {
            access_key_id: "AKIANEW".to_string(),
            secret_access_key: "new-secret".to_string(),
            session_token: None,
        };

        // Simulate existing disabled connector whose config/creds were overwritten,
        // plus a brand-new connector that was added during the join.
        database
            .add_s3_transport(&existing_id, &old_cfg, &new_creds)
            .unwrap();
        let added_cfg = S3Config {
            bucket: "added-bucket".to_string(),
            ..old_cfg
        };
        database
            .add_s3_transport(&added_id, &added_cfg, &new_creds)
            .unwrap();

        rollback_join_connectors(
            &database,
            vec![
                JoinConnectorRollback::Updated {
                    instance_id: existing_id.clone(),
                    kind: "s3".to_string(),
                    config_json: old_json.clone(),
                    enabled: false,
                    previous_secrets: Some(TransportSecrets::S3(old_creds.clone())),
                },
                JoinConnectorRollback::Added(added_id.clone()),
            ],
        )
        .unwrap();

        let rows = database.configured_transports().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].instance_id, existing_id);
        assert_eq!(rows[0].config_json, old_json);
        assert!(!rows[0].enabled);
        assert_eq!(
            TransportSecrets::load("s3", &existing_id).unwrap(),
            Some(TransportSecrets::S3(old_creds))
        );
        assert_eq!(TransportSecrets::load("s3", &added_id).unwrap(), None);
    }

    async fn s3_only_join_code(
        server: &crate::s3_transport::fake_server::FakeS3Server,
        prefix: &str,
    ) -> (Device, String, i64) {
        use crate::s3_transport::fake_server::FakeS3Server;

        let a = Device::new();
        let a_s3_id = format!("s3-a-{}", uuid::Uuid::new_v4());
        a.database
            .add_s3_transport(
                &a_s3_id,
                &server.config(prefix),
                &FakeS3Server::credentials(),
            )
            .unwrap();
        begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();
        let now = now_ms();
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice(&a_s3_id, true)],
            1,
            now,
            open_transport,
        )
        .await
        .unwrap();
        (a, code, now)
    }

    #[tokio::test]
    async fn join_with_code_aborts_reuse_when_keychain_read_fails() {
        use crate::keychain::KeychainDomain;
        use crate::s3_transport::fake_server::FakeS3Server;
        use crate::sync_connectors::{secret_store, TransportSecrets};

        let folder = crate::test_util::TempDir::named("join-code-keychain-read-folder");
        let server = FakeS3Server::spawn().await;
        let a = Device::new();
        let a_s3_id = format!("s3-a-{}", uuid::Uuid::new_v4());
        a.database
            .add_folder_transport("folder-a", folder.path())
            .unwrap();
        a.database
            .add_s3_transport(
                &a_s3_id,
                &server.config("group"),
                &FakeS3Server::credentials(),
            )
            .unwrap();
        begin_genesis(
            &a.database,
            &a.identity,
            &a.epoch_keys,
            &a.transports().await,
            false,
        )
        .await
        .unwrap();
        let now = now_ms();
        // Folder is connector 0 and S3 is connector 1, so folder reuse runs
        // before the S3 keychain read fails.
        let code = create_join_code(
            &a.database,
            &a.identity,
            &a.keys(),
            &[choice("folder-a", false), choice(&a_s3_id, true)],
            1,
            now,
            open_transport,
        )
        .await
        .unwrap();

        let b = Device::new();
        let b_folder_id = format!("existing-folder-{}", uuid::Uuid::new_v4());
        let b_s3_id = format!("existing-s3-{}", uuid::Uuid::new_v4());
        b.database
            .add_folder_transport(&b_folder_id, folder.path())
            .unwrap();
        let mut b_s3_cfg = server.config("group");
        b_s3_cfg.label = Some("My S3".to_string());
        let mut old_creds = FakeS3Server::credentials();
        old_creds.secret_access_key = "pre-existing-secret".to_string();
        b.database
            .add_s3_transport(&b_s3_id, &b_s3_cfg, &old_creds)
            .unwrap();
        {
            let conn = b.database.test_connection().unwrap();
            conn.execute(
                "UPDATE sync_transports SET enabled=0 WHERE instance_id IN (?1, ?2)",
                params![b_folder_id, b_s3_id],
            )
            .unwrap();
        }
        let old_rows = b.database.configured_transports().unwrap();
        let old_folder_json = old_rows
            .iter()
            .find(|row| row.instance_id == b_folder_id)
            .unwrap()
            .config_json
            .clone();
        let old_s3_json = old_rows
            .iter()
            .find(|row| row.instance_id == b_s3_id)
            .unwrap()
            .config_json
            .clone();

        secret_store::fail_next_get(KeychainDomain::ReplicatedSyncS3, &b_s3_id);

        let error = join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[folder_choice(&folder, 0)],
            vec![],
            now,
        )
        .await
        .unwrap_err();

        assert!(matches!(error, EnrollmentError::Keychain(_)), "{error}");
        assert!(
            error.to_string().contains("injected keychain read failure"),
            "{error}"
        );

        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 2);
        let folder_row = rows
            .iter()
            .find(|row| row.instance_id == b_folder_id)
            .unwrap();
        assert_eq!(folder_row.config_json, old_folder_json);
        assert!(
            !folder_row.enabled,
            "earlier folder reuse was not rolled back"
        );
        let s3_row = rows.iter().find(|row| row.instance_id == b_s3_id).unwrap();
        assert_eq!(s3_row.config_json, old_s3_json);
        assert!(!s3_row.enabled);
        assert_eq!(
            TransportSecrets::load("s3", &b_s3_id).unwrap(),
            Some(TransportSecrets::S3(old_creds)),
            "existing S3 secret was deleted or overwritten despite the failed read"
        );
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    #[tokio::test]
    async fn join_with_code_restores_reused_connector_when_secret_write_fails() {
        use crate::keychain::KeychainDomain;
        use crate::s3_transport::fake_server::FakeS3Server;
        use crate::sync_connectors::{secret_store, TransportSecrets};

        let server = FakeS3Server::spawn().await;
        let (_a, code, now) = s3_only_join_code(&server, "group").await;

        let b = Device::new();
        let b_s3_id = format!("existing-s3-{}", uuid::Uuid::new_v4());
        let mut b_s3_cfg = server.config("group");
        b_s3_cfg.label = Some("Existing S3".to_string());
        let mut old_creds = FakeS3Server::credentials();
        old_creds.secret_access_key = "pre-existing-secret".to_string();
        b.database
            .add_s3_transport(&b_s3_id, &b_s3_cfg, &old_creds)
            .unwrap();
        {
            let conn = b.database.test_connection().unwrap();
            conn.execute(
                "UPDATE sync_transports SET enabled=0 WHERE instance_id=?1",
                params![b_s3_id],
            )
            .unwrap();
        }
        let old_s3_json = b.database.configured_transports().unwrap()[0]
            .config_json
            .clone();

        // add_transport updates the DB row, then fails its keychain write.
        secret_store::fail_next_set(KeychainDomain::ReplicatedSyncS3, &b_s3_id);

        let error = join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![],
            now,
        )
        .await
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("injected keychain write failure"),
            "{error}"
        );
        assert!(
            !error
                .to_string()
                .contains("restoring the previous connectors also failed"),
            "{error}"
        );
        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].config_json, old_s3_json);
        assert!(!rows[0].enabled);
        assert_eq!(
            TransportSecrets::load("s3", &b_s3_id).unwrap(),
            Some(TransportSecrets::S3(old_creds))
        );
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    #[tokio::test]
    async fn join_with_code_removes_new_connector_when_secret_write_fails() {
        use crate::keychain::KeychainDomain;
        use crate::s3_transport::fake_server::FakeS3Server;
        use crate::sync_connectors::secret_store;

        let server = FakeS3Server::spawn().await;
        let (_a, code, now) = s3_only_join_code(&server, "group").await;

        let b = Device::new();
        assert!(b.database.configured_transports().unwrap().is_empty());

        // add_transport inserts the row before storing the keychain secret.
        let error = secret_store::with_next_set_failure(
            KeychainDomain::ReplicatedSyncS3,
            join_with_code(
                &b.database,
                &b.identity,
                &b.epoch_keys,
                &code,
                &[],
                vec![],
                now,
            ),
        )
        .await
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("injected keychain write failure"),
            "{error}"
        );
        assert!(
            b.database.configured_transports().unwrap().is_empty(),
            "half-added connector row was left behind after rollback"
        );
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }

    #[test]
    fn rollback_join_connectors_reports_failures_and_continues() {
        use super::super::join_codes::{rollback_join_connectors, JoinConnectorRollback};
        use crate::keychain::KeychainDomain;
        use crate::s3_transport::{S3Config, S3Credentials};
        use crate::sync_connectors::{secret_store, TransportSecrets};

        let database = Database::open_memory();
        let suffix = uuid::Uuid::new_v4().to_string();
        let ok_id = format!("ok-{suffix}");
        let row_fail_id = format!("row-fail-{suffix}");
        let del_fail_id = format!("del-fail-{suffix}");
        let added_fail_id = format!("added-fail-{suffix}");

        let base_cfg = S3Config {
            endpoint: "https://s3.us-east-1.amazonaws.com".to_string(),
            region: "us-east-1".to_string(),
            bucket: "bucket".to_string(),
            prefix: "orig".to_string(),
            path_style: false,
            label: None,
        };
        let old_creds = S3Credentials {
            access_key_id: "AKIAOLD".to_string(),
            secret_access_key: "old-secret".to_string(),
            session_token: None,
        };
        let new_creds = S3Credentials {
            access_key_id: "AKIANEW".to_string(),
            secret_access_key: "new-secret".to_string(),
            session_token: None,
        };

        // Populate every row with new_creds, then derive each one's prior row.
        let mut prior_rows = Vec::new();
        for (id, prefix, enabled) in [
            (&ok_id, "ok-old", false),
            (&row_fail_id, "row-fail-old", false),
            (&del_fail_id, "del-fail-old", false),
            (&added_fail_id, "added", true),
        ] {
            let mut cfg = base_cfg.clone();
            cfg.prefix = prefix.to_string();
            database.add_s3_transport(id, &cfg, &new_creds).unwrap();
            if !enabled {
                database
                    .test_connection()
                    .unwrap()
                    .execute(
                        "UPDATE sync_transports SET enabled=0 WHERE instance_id=?1",
                        params![id],
                    )
                    .unwrap();
            }
            let row = database
                .configured_transports()
                .unwrap()
                .into_iter()
                .find(|row| row.instance_id == *id)
                .unwrap();
            if id != &added_fail_id {
                prior_rows.push((id.clone(), row.config_json, row.enabled));
            }
        }

        // Simulate the join having overwritten ok_id's row and secret.
        let mut changed_cfg = base_cfg.clone();
        changed_cfg.prefix = "changed".to_string();
        database
            .add_s3_transport(&ok_id, &changed_cfg, &new_creds)
            .unwrap();
        database
            .test_connection()
            .unwrap()
            .execute(
                "UPDATE sync_transports SET enabled=1 WHERE instance_id=?1",
                params![ok_id],
            )
            .unwrap();

        {
            let conn = database.test_connection().unwrap();
            conn.execute_batch(&format!(
                "CREATE TRIGGER fail_restore_row BEFORE UPDATE ON sync_transports
                 WHEN OLD.instance_id = '{row_fail_id}'
                 BEGIN SELECT RAISE(ABORT, 'forced restore failure'); END;
                 CREATE TRIGGER fail_remove_row BEFORE DELETE ON sync_transports
                 WHEN OLD.instance_id = '{added_fail_id}'
                 BEGIN SELECT RAISE(ABORT, 'forced delete failure'); END;"
            ))
            .unwrap();
        }
        secret_store::fail_next_set(KeychainDomain::ReplicatedSyncS3, &row_fail_id);
        secret_store::fail_next_delete(KeychainDomain::ReplicatedSyncS3, &del_fail_id);

        let prior = |id: &str| {
            prior_rows
                .iter()
                .find(|(prior_id, _, _)| prior_id == id)
                .unwrap()
                .clone()
        };
        let (_, ok_json, ok_enabled) = prior(&ok_id);
        let (_, row_fail_json, row_fail_enabled) = prior(&row_fail_id);
        let (_, del_fail_json, del_fail_enabled) = prior(&del_fail_id);

        // Reversed by rollback_join_connectors: added_fail_id, del_fail_id,
        // row_fail_id (all failing), then ok_id last.
        let error = rollback_join_connectors(
            &database,
            vec![
                JoinConnectorRollback::Updated {
                    instance_id: ok_id.clone(),
                    kind: "s3".to_string(),
                    config_json: ok_json.clone(),
                    enabled: ok_enabled,
                    previous_secrets: Some(TransportSecrets::S3(old_creds.clone())),
                },
                JoinConnectorRollback::Updated {
                    instance_id: row_fail_id.clone(),
                    kind: "s3".to_string(),
                    config_json: row_fail_json,
                    enabled: row_fail_enabled,
                    previous_secrets: Some(TransportSecrets::S3(old_creds.clone())),
                },
                JoinConnectorRollback::Updated {
                    instance_id: del_fail_id.clone(),
                    kind: "s3".to_string(),
                    config_json: del_fail_json.clone(),
                    enabled: del_fail_enabled,
                    previous_secrets: None,
                },
                JoinConnectorRollback::Added(added_fail_id.clone()),
            ],
        )
        .unwrap_err();

        for expected in [
            &added_fail_id,
            "forced delete failure",
            &del_fail_id,
            "injected keychain delete failure",
            &row_fail_id,
            "forced restore failure",
            "injected keychain write failure",
        ] {
            assert!(error.contains(expected), "missing {expected:?} in {error}");
        }

        // The healthy entry at the end still ran after the three failures.
        let rows = database.configured_transports().unwrap();
        let ok_row = rows.iter().find(|row| row.instance_id == ok_id).unwrap();
        assert_eq!(ok_row.config_json, ok_json);
        assert!(!ok_row.enabled);
        assert_eq!(
            TransportSecrets::load("s3", &ok_id).unwrap(),
            Some(TransportSecrets::S3(old_creds))
        );

        // del_fail_id's row was restored even though its keychain delete failed.
        let del_row = rows
            .iter()
            .find(|row| row.instance_id == del_fail_id)
            .unwrap();
        assert_eq!(del_row.config_json, del_fail_json);
        assert!(!del_row.enabled);
        assert_eq!(
            TransportSecrets::load("s3", &del_fail_id).unwrap(),
            Some(TransportSecrets::S3(new_creds))
        );
    }

    #[tokio::test]
    async fn join_with_code_surfaces_rollback_failure_after_commit_failure() {
        use crate::keychain::KeychainDomain;
        use crate::s3_transport::fake_server::FakeS3Server;
        use crate::sync_connectors::{secret_store, TransportSecrets};

        let server = FakeS3Server::spawn().await;
        let (_a, code, now) = s3_only_join_code(&server, "group").await;

        let b = Device::new();
        let b_s3_id = format!("existing-s3-{}", uuid::Uuid::new_v4());
        let mut b_s3_cfg = server.config("group");
        b_s3_cfg.label = Some("Existing S3".to_string());
        let mut old_creds = FakeS3Server::credentials();
        old_creds.secret_access_key = "pre-existing-secret".to_string();
        b.database
            .add_s3_transport(&b_s3_id, &b_s3_cfg, &old_creds)
            .unwrap();
        {
            let conn = b.database.test_connection().unwrap();
            conn.execute_batch(&format!(
                "UPDATE sync_transports SET enabled=0 WHERE instance_id='{b_s3_id}';
                 CREATE TRIGGER fail_enrollment_commit BEFORE INSERT ON replicated_sync_invitations
                 BEGIN SELECT RAISE(ABORT, 'forced enrollment commit failure'); END;"
            ))
            .unwrap();
        }
        let old_s3_json = b.database.configured_transports().unwrap()[0]
            .config_json
            .clone();

        // add_transport's secret write succeeds; rollback's restore write fails.
        secret_store::fail_set_after(KeychainDomain::ReplicatedSyncS3, &b_s3_id, 1);

        let error = join_with_code(
            &b.database,
            &b.identity,
            &b.epoch_keys,
            &code,
            &[],
            vec![],
            now,
        )
        .await
        .unwrap_err();

        let message = error.to_string();
        assert!(
            message.contains("forced enrollment commit failure"),
            "{message}"
        );
        assert!(
            message.contains("restoring the previous connectors also failed"),
            "{message}"
        );
        assert!(
            message.contains("injected keychain write failure"),
            "{message}"
        );

        // Row restore still succeeded; secret restore failed and is reported.
        let rows = b.database.configured_transports().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].config_json, old_s3_json);
        assert!(!rows[0].enabled);
        assert_eq!(
            TransportSecrets::load("s3", &b_s3_id).unwrap(),
            Some(TransportSecrets::S3(FakeS3Server::credentials()))
        );
        assert!(matches!(
            b.database.enrollment_status().unwrap(),
            EnrollmentStatus::NotStarted
        ));
    }
}

/// Control objects a device can't verify must not be fetched forever, nor
/// held in memory between sweeps. Time is injected, so no test sleeps.
mod unverifiable_control_objects {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use threestrands_sync_envelope::{
        encode_signed_enrollment_rejection, encode_signed_invitation_redemption,
        sign_enrollment_rejection, sign_invitation_redemption, EnrollmentRejection,
        InvitationRedemption,
    };
    use threestrands_sync_transport::{
        HeadLocator, ObjectLocator, ScanPage, TransportCapabilities, TransportError,
        TransportHealth, TransportInstanceId,
    };

    use super::super::deferred::RetryPolicy;

    const MINUTE_MS: i64 = 60_000;
    const EIGHT_DAYS_MS: i64 = 8 * 24 * 60 * MINUTE_MS;

    /// A fake transport that counts how often each object is downloaded.
    struct Counting {
        inner: FakeTransport,
        gets: Mutex<HashMap<String, usize>>,
    }

    impl Counting {
        fn new(name: &str) -> Arc<Self> {
            Arc::new(Self {
                inner: FakeTransport::new(name),
                gets: Mutex::new(HashMap::new()),
            })
        }

        fn gets_of(&self, cid: &str) -> usize {
            self.gets.lock().unwrap().get(cid).copied().unwrap_or(0)
        }

        async fn plant(&self, bytes: &[u8]) -> String {
            let cid = compute_cid(bytes);
            self.inner
                .put_object(&TransportCid(cid.clone()), bytes)
                .await
                .unwrap();
            cid
        }
    }

    #[async_trait::async_trait]
    impl SyncTransport for Counting {
        fn instance_id(&self) -> TransportInstanceId {
            self.inner.instance_id()
        }
        fn capabilities(&self) -> TransportCapabilities {
            self.inner.capabilities()
        }
        async fn put_object(
            &self,
            cid: &TransportCid,
            bytes: &[u8],
        ) -> Result<ObjectLocator, TransportError> {
            self.inner.put_object(cid, bytes).await
        }
        async fn get_object(&self, cid: &TransportCid) -> Result<Vec<u8>, TransportError> {
            *self.gets.lock().unwrap().entry(cid.0.clone()).or_default() += 1;
            self.inner.get_object(cid).await
        }
        async fn publish_head(
            &self,
            head: &threestrands_sync_envelope::SignedDeviceHead,
        ) -> Result<HeadLocator, TransportError> {
            self.inner.publish_head(head).await
        }
        async fn resolve_heads(
            &self,
            known: &[HeadLocator],
        ) -> Result<Vec<threestrands_sync_envelope::SignedDeviceHead>, TransportError> {
            self.inner.resolve_heads(known).await
        }
        async fn scan(&self, cursor: Option<&str>) -> Result<Option<ScanPage>, TransportError> {
            self.inner.scan(cursor).await
        }
        async fn delete_object(&self, cid: &TransportCid) -> Result<(), TransportError> {
            self.inner.delete_object(cid).await
        }
        async fn health(&self) -> Result<TransportHealth, TransportError> {
            self.inner.health().await
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Kind {
        Redemption,
        Rotation,
        Grant,
        Rejection,
    }
    const KINDS: [Kind; 4] = [
        Kind::Redemption,
        Kind::Rotation,
        Kind::Grant,
        Kind::Rejection,
    ];

    /// A founder alone in its group.
    async fn enrolled() -> Member {
        let member = Member::new();
        begin_genesis(
            &member.database,
            &member.identity,
            &member.epoch_keys,
            &fake_transports("genesis"),
            false,
        )
        .await
        .unwrap();
        member
    }

    /// An object of `kind` that `victim` can't verify, claiming `created_at_ms`.
    /// A fresh random sender or invitation each call keeps CIDs distinct.
    fn forged(kind: Kind, victim: &Member, created_at_ms: i64) -> Vec<u8> {
        let stranger = Intruder::new();
        let stranger_vk = stranger.signing_key.verifying_key();
        let (recovery_ed25519, recovery_x25519, recovery_mlkem, recovery_mldsa) =
            victim.database.recovery_public_keys().unwrap().unwrap();
        match kind {
            Kind::Redemption => encode_signed_invitation_redemption(
                &sign_invitation_redemption(
                    &threestrands_sync_envelope::invite_hybrid_signing_key(
                        &random_id().repeat(2).try_into().unwrap(),
                    ),
                    &stranger.signing_key,
                    InvitationRedemption {
                        invitation_cid: compute_cid(&random_id()),
                        device_id: stranger.device_id,
                        ed25519_public: ByteBuf::from(stranger_vk.ed25519().to_bytes().to_vec()),
                        x25519_public: ByteBuf::from(vec![4u8; 32]),
                        mlkem_public: ByteBuf::from(valid_mlkem_public(4)),
                        mldsa_public: ByteBuf::from(stranger_vk.mldsa_bytes().to_vec()),
                        device_name: "Planted".to_string(),
                        created_at_ms,
                    },
                )
                .unwrap(),
            )
            .unwrap(),
            Kind::Rotation => encode_signed_key_rotation(&stranger.forge_successor(
                1,
                vec![],
                (
                    recovery_ed25519,
                    recovery_x25519,
                    recovery_mlkem,
                    recovery_mldsa,
                ),
                created_at_ms,
            ))
            .unwrap(),
            Kind::Grant => encode_signed_enrollment_grant(
                &sign_enrollment_grant(
                    &stranger.signing_key,
                    EnrollmentGrant {
                        request_id: RequestId::from_bytes(random_id()),
                        approver_device_id: stranger.device_id,
                        signed_by_recovery: false,
                        key_epoch: 7,
                        sealed_epoch_key: ByteBuf::from(
                            seal_to_recipient(
                                &threestrands_sync_envelope::KemRecipient::new(
                                    x25519_public_bytes(&victim.identity.x25519_secret),
                                    victim.identity.mlkem_public,
                                ),
                                &[0x42; 32],
                            )
                            .expect("victim recipient is valid"),
                        ),
                        roster: vec![],
                        recovery_ed25519_public: ByteBuf::from(recovery_ed25519.to_vec()),
                        recovery_x25519_public: ByteBuf::from(recovery_x25519.to_vec()),
                        recovery_mlkem_public: ByteBuf::from(recovery_mlkem.to_vec()),
                        recovery_mldsa_public: ByteBuf::from(recovery_mldsa.to_vec()),
                        created_at_ms,
                        earlier_epoch_keys: vec![],
                    },
                )
                .unwrap(),
            )
            .unwrap(),
            Kind::Rejection => encode_signed_enrollment_rejection(
                &sign_enrollment_rejection(
                    &stranger.signing_key,
                    EnrollmentRejection {
                        request_id: RequestId::from_bytes(random_id()),
                        rejector_device_id: stranger.device_id,
                        rejector_ed25519_public: ByteBuf::from(
                            stranger_vk.ed25519().to_bytes().to_vec(),
                        ),
                        rejector_mldsa_public: ByteBuf::from(stranger_vk.mldsa_bytes().to_vec()),
                        rejected_at_ms: created_at_ms,
                    },
                )
                .unwrap(),
            )
            .unwrap(),
        }
    }

    async fn sweep_at(
        member: &Member,
        transport: &Arc<Counting>,
        now_ms: i64,
        policy: &RetryPolicy,
    ) {
        let transports: Vec<Arc<dyn SyncTransport>> = vec![transport.clone()];
        run_enrollment_sweep_with(
            &member.database,
            &member.identity,
            &member.epoch_keys,
            &transports,
            now_ms,
            policy,
        )
        .await
        .unwrap();
    }

    fn tracked(member: &Member) -> usize {
        member
            .database
            .deferred_control_objects
            .lock()
            .unwrap()
            .len()
    }

    #[tokio::test]
    async fn a_planted_object_is_fetched_a_bounded_number_of_times_then_ignored_for_good() {
        let policy = RetryPolicy::DEFAULT;
        for kind in KINDS {
            let victim = enrolled().await;
            let transport = Counting::new("bucket");
            let start = now_ms();
            let cid = transport.plant(&forged(kind, &victim, start)).await;

            let mut now = start;
            let mut pending_seen = false;
            while now < start + EIGHT_DAYS_MS {
                sweep_at(&victim, &transport, now, &policy).await;
                // Only the CID and retry state are kept between sweeps.
                if !victim.database.seen_control_object(&cid).unwrap() {
                    assert_eq!(tracked(&victim), 1, "{kind:?}");
                    pending_seen = true;
                }
                now += 10 * MINUTE_MS;
            }
            assert!(pending_seen, "{kind:?} is retried at first");
            assert!(
                victim.database.seen_control_object(&cid).unwrap(),
                "{kind:?} is ignored once the horizon passes"
            );
            assert_eq!(tracked(&victim), 0, "{kind:?}");
            let fetched = transport.gets_of(&cid);
            assert!(
                (2..=40).contains(&fetched),
                "{kind:?} was fetched {fetched} times"
            );

            // Ignored for good: never fetched again, even much later.
            for step in 0..20 {
                sweep_at(&victim, &transport, now + step * 60 * MINUTE_MS, &policy).await;
            }
            assert_eq!(transport.gets_of(&cid), fetched, "{kind:?}");
        }
    }

    #[tokio::test]
    async fn a_retry_waits_out_its_backoff_before_fetching_again() {
        let victim = enrolled().await;
        let transport = Counting::new("bucket");
        let policy = RetryPolicy::DEFAULT;
        let start = now_ms();
        let cid = transport
            .plant(&forged(Kind::Rotation, &victim, start))
            .await;

        sweep_at(&victim, &transport, start, &policy).await;
        assert_eq!(transport.gets_of(&cid), 1);
        sweep_at(
            &victim,
            &transport,
            start + policy.base_backoff_ms - 1,
            &policy,
        )
        .await;
        assert_eq!(transport.gets_of(&cid), 1, "not due yet");
        sweep_at(&victim, &transport, start + policy.base_backoff_ms, &policy).await;
        assert_eq!(transport.gets_of(&cid), 2, "due");
        sweep_at(
            &victim,
            &transport,
            start + 2 * policy.base_backoff_ms,
            &policy,
        )
        .await;
        assert_eq!(transport.gets_of(&cid), 2, "the delay doubles");
        sweep_at(
            &victim,
            &transport,
            start + 3 * policy.base_backoff_ms,
            &policy,
        )
        .await;
        assert_eq!(transport.gets_of(&cid), 3);
    }

    #[tokio::test]
    async fn an_object_dated_in_the_future_is_ignored_on_first_sight() {
        let policy = RetryPolicy::DEFAULT;
        for kind in KINDS {
            for created_at_ms in [i64::MAX, now_ms() + 24 * 60 * MINUTE_MS] {
                let victim = enrolled().await;
                let transport = Counting::new("bucket");
                let cid = transport.plant(&forged(kind, &victim, created_at_ms)).await;
                sweep_at(&victim, &transport, now_ms(), &policy).await;
                assert!(
                    victim.database.seen_control_object(&cid).unwrap(),
                    "{kind:?} at {created_at_ms}"
                );
                assert_eq!(tracked(&victim), 0);
                assert_eq!(transport.gets_of(&cid), 1, "{kind:?}");
            }
        }
    }

    #[tokio::test]
    async fn the_clock_skew_allowance_is_inclusive() {
        let policy = RetryPolicy::DEFAULT;
        let victim = enrolled().await;
        let transport = Counting::new("bucket");
        let now = now_ms();
        let at_limit = transport
            .plant(&forged(
                Kind::Rotation,
                &victim,
                now + policy.future_skew_ms,
            ))
            .await;
        let past_limit = transport
            .plant(&forged(
                Kind::Rotation,
                &victim,
                now + policy.future_skew_ms + 1,
            ))
            .await;
        let below_limit = transport
            .plant(&forged(
                Kind::Rotation,
                &victim,
                now + policy.future_skew_ms - 1,
            ))
            .await;
        sweep_at(&victim, &transport, now, &policy).await;
        assert!(!victim.database.seen_control_object(&at_limit).unwrap());
        assert!(!victim.database.seen_control_object(&below_limit).unwrap());
        assert!(victim.database.seen_control_object(&past_limit).unwrap());
    }

    #[tokio::test]
    async fn the_number_of_tracked_objects_is_capped() {
        let policy = RetryPolicy {
            max_tracked: 3,
            ..RetryPolicy::DEFAULT
        };
        let victim = enrolled().await;
        let transport = Counting::new("bucket");
        let now = now_ms();
        let mut cids = Vec::new();
        for _ in 0..5 {
            cids.push(transport.plant(&forged(Kind::Rotation, &victim, now)).await);
        }
        sweep_at(&victim, &transport, now, &policy).await;
        assert_eq!(tracked(&victim), 3);
        let ignored = cids
            .iter()
            .filter(|cid| victim.database.seen_control_object(cid).unwrap())
            .count();
        assert_eq!(ignored, 2, "the overflow is ignored, not tracked");

        // More planted objects never grow the set.
        for _ in 0..10 {
            transport.plant(&forged(Kind::Grant, &victim, now)).await;
        }
        sweep_at(&victim, &transport, now + MINUTE_MS, &policy).await;
        assert_eq!(tracked(&victim), 3);
    }

    /// A member that joined while this device was away signs a rotation
    /// before this device has heard of it. The announcement arrives later,
    /// within the horizon, and the rotation then applies.
    #[tokio::test]
    async fn a_rotation_from_a_member_announced_later_still_applies_within_the_horizon() {
        let policy = RetryPolicy::DEFAULT;
        let shared = fake_transports("shared");
        let a = Member::new();
        let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &shared, false)
            .await
            .unwrap();
        let c = Member::new();
        join_with_recovery_phrase(&c.database, &c.identity, &c.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        a.sweep(&shared).await;
        let b = Member::new();
        join_with_recovery_phrase(&b.database, &b.identity, &b.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        b.sweep(&shared).await;
        b.rotate(&shared).await;

        // C is told of B's rotation first and B's announcement much later.
        let (_, rotation) = rotation_at(&shared[0], 1).await;
        assert_eq!(rotation.rotation.initiator_device_id, b.identity.device_id);
        let announcement = recovery_announcement_of(&shared[0], &b.identity).await;
        let rotation_only = Counting::new("rotation-only");
        let rotation_cid = rotation_only
            .plant(&encode_signed_key_rotation(&rotation).unwrap())
            .await;
        let announcement_only = Counting::new("announcement-only");
        announcement_only
            .plant(&encode_signed_enrollment_grant(&announcement).unwrap())
            .await;

        let start = now_ms();
        sweep_at(&c, &rotation_only, start, &policy).await;
        assert_eq!(c.active_epoch(), 0);
        assert!(!c.database.seen_control_object(&rotation_cid).unwrap());
        sweep_at(&c, &rotation_only, start + 3 * 60 * MINUTE_MS, &policy).await;
        assert_eq!(c.active_epoch(), 0, "still waiting for the announcement");

        // Two days on, the announcement shows up beside the rotation.
        let later = start + 2 * 24 * 60 * MINUTE_MS;
        let transports: Vec<Arc<dyn SyncTransport>> =
            vec![rotation_only.clone(), announcement_only.clone()];
        run_enrollment_sweep_with(
            &c.database,
            &c.identity,
            &c.epoch_keys,
            &transports,
            later,
            &policy,
        )
        .await
        .unwrap();
        assert_eq!(c.active_epoch(), 1);
        assert!(c.database.seen_control_object(&rotation_cid).unwrap());
        assert_eq!(tracked(&c), 0);
    }
    /// C, who has not heard of B; B's rotation alone on one transport; and
    /// B's announcement alone on another.
    async fn c_with_a_rotation_from_an_unannounced_member(
    ) -> (Member, Member, Arc<Counting>, Arc<Counting>, String) {
        let shared = fake_transports("shared");
        let a = Member::new();
        let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &shared, false)
            .await
            .unwrap();
        let c = Member::new();
        join_with_recovery_phrase(&c.database, &c.identity, &c.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        a.sweep(&shared).await;
        let b = Member::new();
        join_with_recovery_phrase(&b.database, &b.identity, &b.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        b.sweep(&shared).await;
        b.rotate(&shared).await;
        let (_, rotation) = rotation_at(&shared[0], 1).await;
        let announcement = recovery_announcement_of(&shared[0], &b.identity).await;
        let rotation_only = Counting::new("rotation-only");
        let rotation_cid = rotation_only
            .plant(&encode_signed_key_rotation(&rotation).unwrap())
            .await;
        let announcement_only = Counting::new("announcement-only");
        announcement_only
            .plant(&encode_signed_enrollment_grant(&announcement).unwrap())
            .await;
        (c, b, rotation_only, announcement_only, rotation_cid)
    }

    async fn sweep_all(
        member: &Member,
        transports: &[Arc<Counting>],
        now_ms: i64,
        policy: &RetryPolicy,
    ) {
        let transports: Vec<Arc<dyn SyncTransport>> = transports
            .iter()
            .map(|transport| transport.clone() as Arc<dyn SyncTransport>)
            .collect();
        run_enrollment_sweep_with(
            &member.database,
            &member.identity,
            &member.epoch_keys,
            &transports,
            now_ms,
            policy,
        )
        .await
        .unwrap();
    }

    /// Giving up is not final: a flood that fills the cap, then a rotation
    /// from a member not yet announced, must not cost this device that
    /// rotation (and its roster) for good.
    #[tokio::test]
    async fn a_rotation_ignored_while_the_cap_was_full_applies_once_its_member_is_announced() {
        let policy = RetryPolicy {
            max_tracked: 3,
            ..RetryPolicy::DEFAULT
        };
        let (c, b, rotation_only, announcement_only, rotation_cid) =
            c_with_a_rotation_from_an_unannounced_member().await;
        let junk = Counting::new("junk");
        let start = now_ms();
        let mut junk_cids = Vec::new();
        for _ in 0..5 {
            junk_cids.push(junk.plant(&forged(Kind::Rotation, &c, start)).await);
        }
        sweep_all(&c, &[junk.clone()], start, &policy).await;
        assert_eq!(tracked(&c), 3, "the cap is full of junk");
        assert_eq!(c.database.ignored_control_object_count().unwrap(), 2);

        sweep_all(
            &c,
            &[junk.clone(), rotation_only.clone()],
            start + MINUTE_MS,
            &policy,
        )
        .await;
        assert!(c.database.seen_control_object(&rotation_cid).unwrap());
        assert_eq!(c.active_epoch(), 0);

        // Nothing changes for the roster: ignored junk is never fetched again.
        let ignored_junk: Vec<_> = junk_cids
            .iter()
            .filter(|cid| c.database.seen_control_object(cid).unwrap())
            .cloned()
            .collect();
        assert_eq!(ignored_junk.len(), 2);
        let fetched: Vec<_> = ignored_junk.iter().map(|cid| junk.gets_of(cid)).collect();
        let ignored_before = c.database.ignored_control_object_count().unwrap();
        for step in 2..30 {
            sweep_all(
                &c,
                &[junk.clone(), rotation_only.clone()],
                start + step * 60 * MINUTE_MS,
                &policy,
            )
            .await;
        }
        assert_eq!(
            ignored_junk
                .iter()
                .map(|cid| junk.gets_of(cid))
                .collect::<Vec<_>>(),
            fetched
        );
        assert_eq!(
            c.database.ignored_control_object_count().unwrap(),
            ignored_before,
            "a sweep that applies nothing new clears nothing"
        );
        assert!(c.database.seen_control_object(&rotation_cid).unwrap());

        // B's announcement applies; the rotation is then looked at again.
        let later = start + 40 * 60 * MINUTE_MS;
        let all = [
            junk.clone(),
            rotation_only.clone(),
            announcement_only.clone(),
        ];
        sweep_all(&c, &all, later, &policy).await;
        assert!(!c.database.seen_control_object(&rotation_cid).unwrap());
        sweep_all(&c, &all, later + MINUTE_MS, &policy).await;
        assert_eq!(c.active_epoch(), 1);
        assert!(c.database.seen_control_object(&rotation_cid).unwrap());
        assert!(c
            .database
            .known_device_roster()
            .unwrap()
            .iter()
            .any(|(device_id, _)| *device_id == b.identity.device_id));
    }

    #[tokio::test]
    async fn a_rotation_ignored_past_the_horizon_applies_once_its_member_is_announced() {
        let policy = RetryPolicy::DEFAULT;
        let (c, _b, rotation_only, announcement_only, rotation_cid) =
            c_with_a_rotation_from_an_unannounced_member().await;
        let start = now_ms();
        sweep_all(&c, &[rotation_only.clone()], start, &policy).await;
        assert!(!c.database.seen_control_object(&rotation_cid).unwrap());
        sweep_all(&c, &[rotation_only.clone()], start + EIGHT_DAYS_MS, &policy).await;
        assert!(c.database.seen_control_object(&rotation_cid).unwrap());
        assert_eq!(c.active_epoch(), 0);

        let all = [rotation_only.clone(), announcement_only.clone()];
        let later = start + EIGHT_DAYS_MS + MINUTE_MS;
        sweep_all(&c, &all, later, &policy).await;
        sweep_all(&c, &all, later + MINUTE_MS, &policy).await;
        assert_eq!(c.active_epoch(), 1);
    }

    #[tokio::test]
    async fn re_confirming_existing_trust_does_not_revive_ignored_objects() {
        let policy = RetryPolicy::DEFAULT;
        let victim = enrolled().await;
        let transport = Counting::new("bucket");
        let now = now_ms();
        let cid = transport
            .plant(&forged(Kind::Rotation, &victim, i64::MAX))
            .await;
        sweep_at(&victim, &transport, now, &policy).await;
        assert!(victim.database.seen_control_object(&cid).unwrap());
        // Writing the same trusted device again changes nothing.
        let digest = victim.database.trust_state_digest().unwrap();
        let (device, key) = victim.database.known_device_roster().unwrap().remove(0);
        victim
            .database
            .trust_device_keys(
                device.as_bytes(),
                key.ed25519(),
                &x25519_public_bytes(&victim.identity.x25519_secret),
                &victim.identity.mlkem_public,
                key.mldsa_bytes(),
            )
            .unwrap();
        assert_eq!(victim.database.trust_state_digest().unwrap(), digest);
        sweep_at(&victim, &transport, now + MINUTE_MS, &policy).await;
        assert!(victim.database.seen_control_object(&cid).unwrap());
        assert_eq!(transport.gets_of(&cid), 1);
    }
    /// The case that motivates reviving ignored objects: with the cap full
    /// of junk, a rotation that revokes D is ignored, and once its member's
    /// announcement applies it must still take effect, so this device
    /// neither trusts D nor shares keys with it.
    #[tokio::test]
    async fn a_revoking_rotation_ignored_under_a_full_cap_still_revokes_once_revived() {
        let policy = RetryPolicy {
            max_tracked: 3,
            ..RetryPolicy::DEFAULT
        };
        let shared = fake_transports("shared");
        let a = Member::new();
        let phrase = begin_genesis(&a.database, &a.identity, &a.epoch_keys, &shared, false)
            .await
            .unwrap();
        let c = Member::new();
        join_with_recovery_phrase(&c.database, &c.identity, &c.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        let d = Member::new();
        join_with_recovery_phrase(&d.database, &d.identity, &d.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        a.sweep(&shared).await;
        c.sweep(&shared).await;
        let d_hex = encode_id(d.identity.device_id.as_bytes());
        let d_status = |member: &Member| -> String {
            member
                .database
                .test_connection()
                .unwrap()
                .query_row(
                    "SELECT status FROM sync_devices WHERE device_id=?1",
                    params![d_hex],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(d_status(&c), "active");

        // B joins after C last looked, then revokes D.
        let b = Member::new();
        join_with_recovery_phrase(&b.database, &b.identity, &b.epoch_keys, &phrase, &shared)
            .await
            .unwrap();
        b.sweep(&shared).await;
        rotate_epoch(
            &b.database,
            &b.identity,
            &b.keys(),
            &b.epoch_keys,
            &shared,
            Some(&d_hex),
        )
        .await
        .unwrap();
        let (_, rotation) = rotation_at(&shared[0], 1).await;
        let announcement = recovery_announcement_of(&shared[0], &b.identity).await;
        let rotation_only = Counting::new("rotation-only");
        let rotation_cid = rotation_only
            .plant(&encode_signed_key_rotation(&rotation).unwrap())
            .await;
        let announcement_only = Counting::new("announcement-only");
        announcement_only
            .plant(&encode_signed_enrollment_grant(&announcement).unwrap())
            .await;

        // The cap fills with junk, so the rotation is ignored.
        let junk = Counting::new("junk");
        let start = now_ms();
        for _ in 0..3 {
            junk.plant(&forged(Kind::Rotation, &c, start)).await;
        }
        sweep_all(&c, &[junk.clone()], start, &policy).await;
        assert_eq!(tracked(&c), 3);
        sweep_all(
            &c,
            &[junk.clone(), rotation_only.clone()],
            start + MINUTE_MS,
            &policy,
        )
        .await;
        assert!(c.database.seen_control_object(&rotation_cid).unwrap());
        assert_eq!(c.active_epoch(), 0);
        assert_eq!(d_status(&c), "active");

        // B's announcement applies, reviving the rotation, which applies.
        let all = [
            junk.clone(),
            rotation_only.clone(),
            announcement_only.clone(),
        ];
        sweep_all(&c, &all, start + 2 * MINUTE_MS, &policy).await;
        sweep_all(&c, &all, start + 3 * MINUTE_MS, &policy).await;
        assert_eq!(c.active_epoch(), 1);
        assert_eq!(d_status(&c), "revoked");

        // D, still on epoch 0, advertises a lagging head: no keys go to it.
        d.write_snippet("from-d");
        d.push(&shared).await;
        c.pull(&shared).await;
        assert_eq!(
            share_keys_with_lagging_peers(&c.database, &c.keys(), &shared)
                .await
                .unwrap(),
            0
        );
    }
}
