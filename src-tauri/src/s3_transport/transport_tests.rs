use super::fake_server::{FakeS3Server, ACCESS_KEY, SECRET_KEY};
use super::*;
use axum::http::StatusCode;
use threestrands_sync_envelope::{sign_device_head, DeviceHead, SigningKey};
use threestrands_sync_transport::conformance;

fn open(server: &FakeS3Server, instance_id: &str, prefix: &str) -> S3Transport {
    S3Transport::new(
        instance_id,
        &server.config(prefix),
        &FakeS3Server::credentials(),
    )
    .unwrap()
}

fn signed_head(signing_key: &SigningKey, device: [u8; 16], sequence: u64) -> SignedDeviceHead {
    let head = DeviceHead {
        sync_space_id: b"space".to_vec(),
        device_id: DeviceId::from_bytes(device),
        epoch: 1,
        state_sequence: sequence,
        state_cid: Some("bafkreifzjut3te2nhyekklss27nh3k72ysco7y32koao5eei66wof36n5e".to_string()),
        published_at_ms: 0,
    };
    sign_device_head(signing_key, head).unwrap()
}

/// Asserts nothing secret or signature-bearing leaked into `text`.
fn assert_no_secrets(text: &str, token: Option<&str>) {
    assert!(!text.contains(SECRET_KEY), "secret leaked: {text}");
    assert!(!text.contains("Signature="), "signature leaked: {text}");
    assert!(
        !text.contains("Credential="),
        "credential scope leaked: {text}"
    );
    if let Some(token) = token {
        assert!(!text.contains(token), "session token leaked: {text}");
    }
}

#[tokio::test]
async fn passes_the_shared_conformance_suite() {
    let server_a = FakeS3Server::spawn().await;
    let server_b = FakeS3Server::spawn().await;
    conformance::run_all(&open(&server_a, "a", ""), &open(&server_b, "b", "")).await;
}

#[tokio::test]
async fn passes_the_shared_conformance_suite_under_a_prefix() {
    let server = FakeS3Server::spawn().await;
    conformance::run_all(
        &open(&server, "a", "team/one"),
        &open(&server, "b", "team/two"),
    )
    .await;
    assert!(server
        .state()
        .objects
        .keys()
        .all(|key| key.starts_with("team/")));
}

#[tokio::test]
async fn a_wrong_secret_is_an_authentication_error_that_leaks_nothing() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.echo_request_in_errors = true;
    let mut credentials = FakeS3Server::credentials();
    credentials.secret_access_key = "the-wrong-secret".to_string();
    let transport = S3Transport::new("s3", &server.config(""), &credentials).unwrap();
    let error = transport
        .put_object(&Cid::for_bytes(b"x"), b"x")
        .await
        .unwrap_err();
    assert!(
        matches!(error, TransportError::Authentication(_)),
        "{error:?}"
    );
    let text = error.to_string();
    assert_no_secrets(&text, None);
    assert!(!text.contains("the-wrong-secret"));
    assert!(!text.contains(ACCESS_KEY));
}

#[tokio::test]
async fn a_session_token_is_signed_and_required_when_configured() {
    let server = FakeS3Server::spawn().await;
    server.state().session_token = Some("session-token-abc".to_string());
    let cid = Cid::for_bytes(b"with token");

    let without = open(&server, "s3", "");
    assert!(matches!(
        without.put_object(&cid, b"with token").await,
        Err(TransportError::Authentication(_))
    ));

    let mut credentials = FakeS3Server::credentials();
    credentials.session_token = Some("session-token-abc".to_string());
    let with = S3Transport::new("s3", &server.config(""), &credentials).unwrap();
    with.put_object(&cid, b"with token").await.unwrap();
    assert_eq!(with.get_object(&cid).await.unwrap(), b"with token");
}

#[tokio::test]
async fn provider_errors_echoing_the_request_never_leak_signatures_or_tokens() {
    let server = FakeS3Server::spawn().await;
    server.state().session_token = Some("session-token-abc".to_string());
    server.state().faults.echo_request_in_errors = true;
    let mut credentials = FakeS3Server::credentials();
    credentials.session_token = Some("session-token-abc".to_string());
    let transport = S3Transport::new("s3", &server.config(""), &credentials).unwrap();

    for (status, code) in [
        (StatusCode::FORBIDDEN, "AccessDenied"),
        (StatusCode::INTERNAL_SERVER_ERROR, "InternalError"),
        (StatusCode::SERVICE_UNAVAILABLE, "SlowDown"),
        (StatusCode::BAD_REQUEST, "InvalidArgument"),
    ] {
        server.state().faults.fail_next = Some((3, status, code));
        let errors = [
            transport
                .put_object(&Cid::for_bytes(b"e"), b"e")
                .await
                .unwrap_err()
                .to_string(),
            transport
                .get_object(&Cid::for_bytes(b"e"))
                .await
                .unwrap_err()
                .to_string(),
            transport.scan(None).await.unwrap_err().to_string(),
        ];
        for text in errors {
            assert_no_secrets(&text, Some("session-token-abc"));
        }
    }
    let report = {
        server.state().faults.fail_next = Some((1, StatusCode::FORBIDDEN, "AccessDenied"));
        transport.probe().await
    };
    assert_no_secrets(
        report.error.as_deref().unwrap_or_default(),
        Some("session-token-abc"),
    );
}

#[tokio::test]
async fn network_errors_strip_the_endpoint_url() {
    // Bind then drop a listener so the port is closed.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let mut config = FakeS3Server::spawn().await.config("");
    config.endpoint = format!("http://{addr}");
    let mut credentials = FakeS3Server::credentials();
    credentials.session_token = Some("session-token-abc".to_string());
    let transport = S3Transport::new("s3", &config, &credentials).unwrap();

    let error = transport
        .get_object(&Cid::for_bytes(b"n"))
        .await
        .unwrap_err();
    assert!(matches!(error, TransportError::Transient(_)), "{error:?}");
    assert_no_secrets(&error.to_string(), Some("session-token-abc"));
    assert!(
        !error.to_string().contains("127.0.0.1"),
        "URL leaked: {error}"
    );

    let report = transport.probe().await;
    assert!(!report.reachable);
    assert_no_secrets(report.error.as_deref().unwrap(), Some("session-token-abc"));
}

#[tokio::test]
async fn rejects_a_redirect_rather_than_following_it() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "");
    server.state().faults.redirect_next = true;
    let before = server.state().faults.requests;
    let error = transport
        .get_object(&Cid::for_bytes(b"r"))
        .await
        .unwrap_err();
    assert!(matches!(error, TransportError::Permanent(_)), "{error:?}");
    assert!(error.to_string().contains("redirect"));
    assert_eq!(
        server.state().faults.requests,
        before + 1,
        "the redirect must not be followed"
    );
}

#[tokio::test]
async fn corrupted_and_oversized_responses_are_rejected() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "");
    let cid = Cid::for_bytes(b"integrity");
    transport.put_object(&cid, b"integrity").await.unwrap();

    server.state().faults.corrupt_next_get = true;
    assert!(matches!(
        transport.get_object(&cid).await,
        Err(TransportError::Corruption(_))
    ));

    server.state().faults.oversize_next_get = true;
    assert!(matches!(
        transport.get_object(&cid).await,
        Err(TransportError::Corruption(_))
    ));

    assert_eq!(transport.get_object(&cid).await.unwrap(), b"integrity");
}

#[tokio::test]
async fn refuses_to_upload_an_object_over_the_size_limit() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "");
    let bytes = vec![0u8; (MAX_OBJECT_BYTES + 1) as usize];
    assert!(matches!(
        transport.put_object(&Cid::for_bytes(&bytes), &bytes).await,
        Err(TransportError::Permanent(_))
    ));
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn throttling_and_outages_are_retryable_not_permanent() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "");
    let cid = Cid::for_bytes(b"retry");

    server.state().faults.fail_next = Some((1, StatusCode::SERVICE_UNAVAILABLE, "SlowDown"));
    assert!(matches!(
        transport.put_object(&cid, b"retry").await,
        Err(TransportError::Quota(_))
    ));
    server.state().faults.fail_next = Some((1, StatusCode::INTERNAL_SERVER_ERROR, "InternalError"));
    assert!(matches!(
        transport.put_object(&cid, b"retry").await,
        Err(TransportError::Transient(_))
    ));
    server.state().faults.fail_next = Some((1, StatusCode::FORBIDDEN, "RequestTimeTooSkewed"));
    match transport.put_object(&cid, b"retry").await {
        Err(TransportError::Authentication(message)) => assert!(message.contains("clock")),
        other => panic!("unexpected {other:?}"),
    }
    transport.put_object(&cid, b"retry").await.unwrap();
}

#[tokio::test]
async fn heads_round_trip_and_skip_missing_or_malformed_ones() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "p");
    let signing_key = SigningKey::generate(&mut os_rng());

    let head = signed_head(&signing_key, [1; 16], 4);
    transport.publish_head(&head).await.unwrap();
    // Republishing replaces the device's head.
    let newer = signed_head(&signing_key, [1; 16], 5);
    transport.publish_head(&newer).await.unwrap();

    let malformed = DeviceId::from_bytes([2; 16]);
    server
        .state()
        .objects
        .insert(transport.head_key(&malformed), b"not a head".to_vec());

    let known = [
        HeadLocator {
            device_id: DeviceId::from_bytes([1; 16]),
            remote_id: None,
        },
        HeadLocator {
            device_id: malformed,
            remote_id: None,
        },
        HeadLocator {
            device_id: DeviceId::from_bytes([3; 16]),
            remote_id: None,
        },
    ];
    let heads = transport.resolve_heads(&known).await.unwrap();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].head.state_sequence, 5);
}

#[tokio::test]
async fn scan_pages_with_start_after_skips_foreign_keys_and_rejects_unknown_cursors() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "");
    let mut expected = Vec::new();
    {
        let mut state = server.state();
        for index in 0..(SCAN_PAGE_SIZE + 17) {
            let bytes = format!("scan {index}").into_bytes();
            let cid = Cid::for_bytes(&bytes);
            state
                .objects
                .insert(transport.object_key(&cid).unwrap(), bytes);
            expected.push(cid);
        }
        // Keys that must never surface as objects.
        state.objects.insert(
            "threestrands-sync/objects/zz/not-a-cid.block".to_string(),
            vec![1],
        );
        state.objects.insert(
            "threestrands-sync/objects/ab/abcdefghij.tmp".to_string(),
            vec![1],
        );
        state
            .objects
            .insert("threestrands-sync/heads/00.head".to_string(), vec![1]);
        state.objects.insert("unrelated/file".to_string(), vec![1]);
    }

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let page = transport.scan(cursor.as_deref()).await.unwrap().unwrap();
        pages += 1;
        seen.extend(page.objects.into_iter().map(|object| object.cid));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(pages, 2);
    seen.sort();
    expected.sort();
    assert_eq!(seen, expected);

    assert_eq!(
        transport
            .scan(Some("opaque-continuation-token"))
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        transport
            .scan(Some("threestrands-sync/heads/x"))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn deleting_corpus_data_stays_inside_the_prefix() {
    let server = FakeS3Server::spawn().await;
    let transport = open(&server, "s3", "mine");
    for index in 0..3 {
        let bytes = format!("corpus {index}").into_bytes();
        transport
            .put_object(&Cid::for_bytes(&bytes), &bytes)
            .await
            .unwrap();
    }
    transport
        .publish_head(&signed_head(
            &SigningKey::generate(&mut os_rng()),
            [9; 16],
            1,
        ))
        .await
        .unwrap();
    {
        let mut state = server.state();
        state
            .objects
            .insert("mine/other-app/file".to_string(), vec![1]);
        state
            .objects
            .insert("mine-too/threestrands-sync/objects/x".to_string(), vec![1]);
        state
            .objects
            .insert("threestrands-sync/heads/root.head".to_string(), vec![1]);
    }
    let size = transport.corpus_size_bytes().await.unwrap();
    assert!(size > 0);

    transport.delete_all_corpus_data().await.unwrap();

    let remaining: Vec<String> = server.state().objects.keys().cloned().collect();
    assert_eq!(
        remaining,
        vec![
            "mine-too/threestrands-sync/objects/x".to_string(),
            "mine/other-app/file".to_string(),
            "threestrands-sync/heads/root.head".to_string(),
        ]
    );
    assert_eq!(transport.corpus_size_bytes().await.unwrap(), 0);
}

#[tokio::test]
async fn probe_reports_full_access_and_leaves_nothing_behind() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.versioning_status = Some("Suspended");
    let report = open(&server, "s3", "").probe().await;
    assert_eq!(
        report,
        S3ProbeReport {
            reachable: true,
            can_list: true,
            can_write: true,
            can_read: true,
            can_delete: true,
            versioning_enabled: Some(false),
            error: None,
        }
    );
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn probe_reports_versioning_when_enabled_and_unknown_when_denied() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.versioning_status = Some("Enabled");
    assert_eq!(
        open(&server, "s3", "").probe().await.versioning_enabled,
        Some(true)
    );
    server.state().faults.versioning_status = None;
    assert_eq!(
        open(&server, "s3", "").probe().await.versioning_enabled,
        None
    );
}

#[tokio::test]
async fn probe_explains_a_missing_permission() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.deny_delete = true;
    let report = open(&server, "s3", "").probe().await;
    assert!(report.can_list && report.can_write && report.can_read);
    assert!(!report.can_delete);
    assert!(report.error.as_deref().unwrap().contains("AccessDenied"));

    server.state().faults.deny_delete = false;
    server.state().faults.deny_put = true;
    let report = open(&server, "s3", "").probe().await;
    assert!(report.can_list);
    assert!(!report.can_write && !report.can_read);

    let mut credentials = FakeS3Server::credentials();
    credentials.secret_access_key = "wrong".to_string();
    let report = S3Transport::new("s3", &server.config(""), &credentials)
        .unwrap()
        .probe()
        .await;
    assert!(report.reachable);
    assert!(!report.can_list);
}

#[tokio::test]
async fn health_reflects_whether_the_key_can_list() {
    let server = FakeS3Server::spawn().await;
    assert_eq!(
        open(&server, "s3", "").health().await.unwrap(),
        TransportHealth::Healthy
    );
    let mut credentials = FakeS3Server::credentials();
    credentials.secret_access_key = "wrong".to_string();
    let transport = S3Transport::new("s3", &server.config(""), &credentials).unwrap();
    assert!(matches!(
        transport.health().await.unwrap(),
        TransportHealth::Unavailable(_)
    ));
}

#[tokio::test]
async fn an_oversize_listing_page_is_refused_before_parsing() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.oversize_list_next = true;
    let error = open(&server, "s3", "").scan(None).await.unwrap_err();
    assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
}

#[tokio::test]
async fn a_listing_page_with_more_keys_than_requested_is_refused() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.extra_list_keys = true;
    let error = open(&server, "s3", "").scan(None).await.unwrap_err();
    assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
}

#[tokio::test]
async fn a_listing_that_does_not_advance_is_refused_instead_of_looping() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.stuck_list_page = true;
    let error = open(&server, "s3", "")
        .corpus_size_bytes()
        .await
        .unwrap_err();
    assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
    // Two pages fetch at most: the repeat is detected on the second.
    assert!(server.state().faults.requests <= 3);
}

#[tokio::test]
async fn an_infinite_listing_is_bounded_by_the_aggregate_key_cap() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.infinite_list_pages = true;
    let error = open(&server, "s3", "")
        .corpus_size_bytes()
        .await
        .unwrap_err();
    assert!(matches!(error, TransportError::Corruption(_)), "{error:?}");
    assert!(server.state().faults.list_page_count < MAX_CORPUS_LIST_PAGES);
}

#[tokio::test]
async fn an_oversize_versioning_reply_reads_as_unknown() {
    let server = FakeS3Server::spawn().await;
    server.state().faults.versioning_status = Some("Enabled");
    server.state().faults.oversize_versioning = true;
    let report = open(&server, "s3", "").probe().await;
    assert!(report.can_list && report.can_write && report.can_read && report.can_delete);
    assert_eq!(report.versioning_enabled, None);
}

#[tokio::test]
async fn one_failing_connector_never_blocks_another() {
    let healthy = FakeS3Server::spawn().await;
    let failing = FakeS3Server::spawn().await;
    failing.state().faults.fail_next = Some((
        usize::MAX,
        StatusCode::INTERNAL_SERVER_ERROR,
        "InternalError",
    ));
    let cid = Cid::for_bytes(b"independent");
    assert!(open(&failing, "bad", "")
        .put_object(&cid, b"independent")
        .await
        .is_err());
    open(&healthy, "good", "")
        .put_object(&cid, b"independent")
        .await
        .unwrap();
}

/// A corpus written by the folder adapter, copied byte for byte into a
/// bucket, reads back through the S3 adapter — the layouts match.
#[tokio::test]
async fn reads_a_corpus_copied_from_a_sync_folder() {
    let folder_dir = crate::test_util::TempDir::named("threestrands-s3-portability");
    let folder_path = folder_dir.path().to_path_buf();
    let folder = crate::sync_folder::SyncFolderTransport::open("folder", &folder_path)
        .await
        .unwrap();
    let mut cids = Vec::new();
    for index in 0..5 {
        let bytes = format!("portable {index}").into_bytes();
        let cid = Cid::for_bytes(&bytes);
        folder.put_object(&cid, &bytes).await.unwrap();
        cids.push(cid);
    }
    let signing_key = SigningKey::generate(&mut os_rng());
    folder
        .publish_head(&signed_head(&signing_key, [7; 16], 3))
        .await
        .unwrap();

    let server = FakeS3Server::spawn().await;
    fn copy_tree(
        dir: &std::path::Path,
        base: &std::path::Path,
        objects: &mut std::collections::BTreeMap<String, Vec<u8>>,
    ) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                copy_tree(&path, base, objects);
            } else {
                let key = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                objects.insert(key, std::fs::read(&path).unwrap());
            }
        }
    }
    copy_tree(&folder_path, &folder_path, &mut server.state().objects);

    let transport = open(&server, "s3", "");
    for cid in &cids {
        transport.get_object(cid).await.unwrap();
    }
    let mut scanned: Vec<Cid> = transport
        .scan(None)
        .await
        .unwrap()
        .unwrap()
        .objects
        .into_iter()
        .map(|object| object.cid)
        .collect();
    scanned.sort();
    cids.sort();
    assert_eq!(scanned, cids);
    let heads = transport
        .resolve_heads(&[HeadLocator {
            device_id: DeviceId::from_bytes([7; 16]),
            remote_id: None,
        }])
        .await
        .unwrap();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].head.state_sequence, 3);
}
