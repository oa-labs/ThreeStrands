use super::*;

#[tokio::test]
async fn note_publishing_writes_and_replaces_one_cache_controlled_html_object() {
    let server = fake_server::FakeS3Server::spawn().await;
    let s3 = S3Transport::new(
        "published-pages",
        &server.config("public-pages"),
        &fake_server::FakeS3Server::credentials(),
    )
    .unwrap();
    let publisher = S3PublicationTransport {
        s3,
        prefix: "public-pages".into(),
    };
    let id = uuid::Uuid::new_v4();
    let key = format!("public-pages/{id}.html");
    let private_key = "public-pages/threestrands-sync/objects/private.block";
    server
        .state()
        .objects
        .insert(private_key.into(), b"private".to_vec());

    publisher.publish(id, b"<h1>March</h1>").await.unwrap();
    assert_eq!(server.state().objects.get(&key).unwrap(), b"<h1>March</h1>");
    assert_eq!(
        server.state().last_put_metadata,
        Some(("text/html; charset=utf-8".into(), "no-store".into()))
    );

    server.state().faults.deny_put = true;
    assert!(publisher.publish(id, b"<h1>April</h1>").await.is_err());
    assert_eq!(server.state().objects.get(&key).unwrap(), b"<h1>March</h1>");
    server.state().faults.deny_put = false;
    publisher.publish(id, b"<h1>April</h1>").await.unwrap();
    assert_eq!(server.state().objects.get(&key).unwrap(), b"<h1>April</h1>");

    publisher.unpublish(id).await.unwrap();
    publisher.unpublish(id).await.unwrap();
    let state = server.state();
    assert_eq!(state.objects.len(), 1);
    assert_eq!(state.objects.get(private_key).unwrap(), b"private");
}

fn publisher(server: &fake_server::FakeS3Server, prefix: &str) -> S3PublicationTransport {
    publisher_with_credentials(server, prefix, &fake_server::FakeS3Server::credentials())
}

fn publisher_with_credentials(
    server: &fake_server::FakeS3Server,
    prefix: &str,
    credentials: &S3Credentials,
) -> S3PublicationTransport {
    let s3 = S3Transport::new("published-pages", &server.config(prefix), credentials).unwrap();
    S3PublicationTransport {
        s3,
        prefix: prefix.into(),
    }
}

fn assert_no_secrets(text: &str, token: Option<&str>) {
    assert!(
        !text.contains(fake_server::SECRET_KEY),
        "secret leaked: {text}"
    );
    assert!(!text.contains("Signature="), "signature leaked: {text}");
    assert!(
        !text.contains("Credential="),
        "credential scope leaked: {text}"
    );
    if let Some(token) = token {
        assert!(!text.contains(token), "session token leaked: {text}");
    }
}

fn query_value(url: &url::Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

#[test]
fn content_disposition_encodes_download_names() {
    assert_eq!(
        content_disposition("report.pdf"),
        r#"attachment; filename="report.pdf"; filename*=UTF-8''report.pdf"#
    );
    assert_eq!(
        content_disposition("café ☕.pdf"),
        "attachment; filename=\"caf_ _.pdf\"; \
             filename*=UTF-8''caf%C3%A9%20%E2%98%95.pdf"
    );
    assert_eq!(
        content_disposition("my report.pdf"),
        r#"attachment; filename="my report.pdf"; filename*=UTF-8''my%20report.pdf"#
    );
    assert_eq!(
        content_disposition("a\"b;c.txt"),
        r#"attachment; filename="a_b;c.txt"; filename*=UTF-8''a%22b%3Bc.txt"#
    );
    assert_eq!(
        content_disposition("a\\b.txt"),
        r#"attachment; filename="a_b.txt"; filename*=UTF-8''a_b.txt"#
    );
    let crlf = content_disposition("evil\r\nname.txt");
    assert_eq!(
        crlf,
        r#"attachment; filename="evil__name.txt"; filename*=UTF-8''evil__name.txt"#
    );
    assert!(!crlf.contains('\r') && !crlf.contains('\n'));
    assert_eq!(
        content_disposition(""),
        r#"attachment; filename="attachment"; filename*=UTF-8''attachment"#
    );
    let long = content_disposition(&format!("{}.txt", "a".repeat(251)));
    assert!(long.contains("%E2%80%A6"), "{long}");
    assert!(!long.contains(&"a".repeat(250)), "{long}");
}

#[test]
fn shared_keys_are_siblings_of_the_publishing_prefix() {
    let server_config = S3Config {
        endpoint: "https://s3.example.com".into(),
        region: "us-east-1".into(),
        bucket: "sync-bucket".into(),
        prefix: "notes".into(),
        path_style: false,
        label: None,
    };
    let publisher = S3PublicationTransport {
        s3: S3Transport::new(
            "published-pages",
            &server_config,
            &fake_server::FakeS3Server::credentials(),
        )
        .unwrap(),
        prefix: "team/notes".into(),
    };
    assert_eq!(publisher.shared_prefix(), "team/notes-shared-files");
    let id = uuid::Uuid::new_v4();
    let key = publisher.shared_key(id);
    assert_eq!(key, format!("team/notes-shared-files/{id}"));
    assert!(publisher.validate_shared_key(&key).is_ok());
    for foreign in [
        "team/notes/page.html",
        "team/notes-shared-files/not-a-uuid",
        &format!("{key}/extra"),
        &format!("/{key}"),
    ] {
        assert!(publisher.validate_shared_key(foreign).is_err(), "{foreign}");
    }
}

#[test]
fn derived_public_url_replaces_only_the_publishing_prefix() {
    let config = S3Config {
        endpoint: "https://s3.example.com".into(),
        region: "us-east-1".into(),
        bucket: "sync-bucket".into(),
        prefix: "notes".into(),
        path_style: false,
        label: None,
    };
    let publisher = S3PublicationTransport {
        s3: S3Transport::new(
            "published-pages",
            &config,
            &fake_server::FakeS3Server::credentials(),
        )
        .unwrap(),
        prefix: "notes".into(),
    };
    let id = uuid::Uuid::new_v4();
    let key = publisher.shared_key(id);
    assert_eq!(
        publisher
            .derived_public_shared_url("https://pub.example/notes/", &key)
            .unwrap()
            .unwrap()
            .as_str(),
        format!("https://pub.example/notes-shared-files/{id}")
    );
    assert_eq!(
        publisher
            .derived_public_shared_url("https://pub.example/other", &key)
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn upload_shared_signs_the_download_headers() {
    let server = fake_server::FakeS3Server::spawn().await;
    let publisher = publisher(&server, "notes");
    let id = uuid::Uuid::new_v4();
    let key = publisher
        .upload_shared(id, b"hello share", "café.pdf")
        .await
        .unwrap();
    assert_eq!(key, format!("notes-shared-files/{id}"));
    let state = server.state();
    assert_eq!(state.objects.get(&key).unwrap(), b"hello share");
    assert_eq!(
        state.last_put_metadata,
        Some((
            "application/octet-stream".into(),
            "private, no-store".into()
        ))
    );
    assert_eq!(
        state.last_put_content_disposition,
        Some(content_disposition("café.pdf"))
    );
}

#[tokio::test]
async fn shared_uploads_have_their_own_size_limit() {
    assert_eq!(MAX_OBJECT_BYTES, 8 * 1024 * 1024);
    assert_eq!(MAX_SHARED_OBJECT_BYTES, 25 * 1024 * 1024);
    let server = fake_server::FakeS3Server::spawn().await;
    let publisher = publisher(&server, "notes");

    // Above the sync limit, below the share limit: accepted.
    let mid = vec![7u8; (MAX_OBJECT_BYTES + 1) as usize];
    publisher
        .upload_shared(uuid::Uuid::new_v4(), &mid, "mid.bin")
        .await
        .unwrap();
    // Exactly at the share limit: accepted.
    let at = vec![9u8; MAX_SHARED_OBJECT_BYTES as usize];
    publisher
        .upload_shared(uuid::Uuid::new_v4(), &at, "at.bin")
        .await
        .unwrap();
    // One byte over: refused before anything is sent.
    let before = server.state().objects.len();
    let over = vec![11u8; (MAX_SHARED_OBJECT_BYTES + 1) as usize];
    let error = publisher
        .upload_shared(uuid::Uuid::new_v4(), &over, "over.bin")
        .await
        .unwrap_err();
    assert!(matches!(error, TransportError::Permanent(_)), "{error:?}");
    assert_eq!(server.state().objects.len(), before);
}

#[tokio::test]
async fn presigned_links_carry_expiry_and_disposition_and_download() {
    let server = fake_server::FakeS3Server::spawn().await;
    let publisher = publisher(&server, "notes");
    let key = publisher
        .upload_shared(uuid::Uuid::new_v4(), b"download me", "café.pdf")
        .await
        .unwrap();

    for expiry in [86_400_u64, 259_200, 604_800] {
        let url = publisher
            .presign_shared(&key, "café.pdf", expiry, LinkDownloadName::InLink)
            .unwrap();
        assert_eq!(
            query_value(&url, "X-Amz-Expires").as_deref(),
            Some(expiry.to_string().as_str())
        );
        assert_eq!(
            query_value(&url, "response-content-disposition").as_deref(),
            Some(content_disposition("café.pdf").as_str())
        );
        assert!(query_value(&url, "X-Amz-Signature").is_some());
        assert_eq!(query_value(&url, "X-Amz-Security-Token"), None);
    }

    assert!(publisher
        .presign_shared(
            &key,
            "café.pdf",
            MAX_PRESIGN_EXPIRY_SECONDS + 1,
            LinkDownloadName::InLink
        )
        .is_err());
    assert!(publisher
        .presign_shared(&key, "café.pdf", 0, LinkDownloadName::InLink)
        .is_err());
    assert!(publisher
        .presign_shared(
            "notes/other.html",
            "café.pdf",
            86_400,
            LinkDownloadName::InLink
        )
        .is_err());

    let url = publisher
        .presign_shared(&key, "café.pdf", 259_200, LinkDownloadName::InLink)
        .unwrap();
    let response = reqwest::get(url.clone()).await.unwrap();
    assert!(response.status().is_success());
    let disposition = response
        .headers()
        .get("content-disposition")
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_owned();
    assert!(disposition.starts_with("attachment"), "{disposition}");
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"download me");

    // A tampered expiry no longer matches the signature.
    let tampered = url::Url::parse(
        &url.as_str()
            .replace("X-Amz-Expires=259200", "X-Amz-Expires=999999"),
    )
    .unwrap();
    let refused = reqwest::get(tampered).await.unwrap();
    assert_eq!(refused.status().as_u16(), 403);
}

#[tokio::test]
async fn stored_name_links_leave_the_override_out_and_stay_signed() {
    let server = fake_server::FakeS3Server::spawn().await;
    let publisher = publisher(&server, "notes");
    let key = publisher
        .upload_shared(uuid::Uuid::new_v4(), b"download me", "café.pdf")
        .await
        .unwrap();
    let long = publisher
        .presign_shared(&key, "café.pdf", 259_200, LinkDownloadName::InLink)
        .unwrap();
    let short = publisher
        .presign_shared(&key, "café.pdf", 259_200, LinkDownloadName::Stored)
        .unwrap();
    assert_eq!(query_value(&short, "response-content-disposition"), None);
    assert_eq!(
        query_value(&short, "X-Amz-Expires").as_deref(),
        Some("259200")
    );
    assert!(short.as_str().len() < long.as_str().len());

    let response = reqwest::get(short.clone()).await.unwrap();
    assert!(response.status().is_success());
    assert_eq!(
        response
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok()),
        Some(content_disposition("café.pdf").as_str())
    );
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"download me");

    // Adding an override the link was not signed with is refused.
    let mut tampered = short.clone();
    tampered
        .query_pairs_mut()
        .append_pair("response-content-disposition", "inline");
    assert_eq!(reqwest::get(tampered).await.unwrap().status().as_u16(), 403);
}

#[tokio::test]
async fn delete_shared_removes_only_shared_files() {
    let server = fake_server::FakeS3Server::spawn().await;
    let publisher = publisher(&server, "notes");
    let key = publisher
        .upload_shared(uuid::Uuid::new_v4(), b"bye", "bye.txt")
        .await
        .unwrap();
    publisher.delete_shared(&key).await.unwrap();
    assert!(!server.state().objects.contains_key(&key));
    // Deleting an absent shared file still succeeds.
    publisher.delete_shared(&key).await.unwrap();
    assert!(publisher.delete_shared("notes/page.html").await.is_err());
}

#[tokio::test]
async fn session_token_credentials_are_refused_for_sharing() {
    let server = fake_server::FakeS3Server::spawn().await;
    const TOKEN: &str = "session-token-abc";
    server.state().session_token = Some(TOKEN.to_string());
    let mut credentials = fake_server::FakeS3Server::credentials();
    credentials.session_token = Some(TOKEN.to_string());
    assert!(credentials.has_session_token());
    assert!(!fake_server::FakeS3Server::credentials().has_session_token());

    let publisher = publisher_with_credentials(&server, "notes", &credentials);
    assert!(publisher.has_session_token());

    let error = publisher
        .upload_shared(uuid::Uuid::new_v4(), b"x", "x.txt")
        .await
        .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("long-lived"), "{text}");
    assert_no_secrets(&text, Some(TOKEN));

    let key = publisher.shared_key(uuid::Uuid::new_v4());
    let error = publisher
        .presign_shared(&key, "x.txt", 86_400, LinkDownloadName::Stored)
        .unwrap_err();
    let text = error.to_string();
    assert!(text.contains("long-lived"), "{text}");
    assert_no_secrets(&text, Some(TOKEN));

    let failure = publisher.privacy_check(None).await.unwrap_err();
    assert_eq!(failure.step, PrivacyCheckStep::Upload);
    assert_no_secrets(&failure.to_string(), Some(TOKEN));
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn privacy_check_passes_a_private_bucket_and_cleans_up() {
    let server = fake_server::FakeS3Server::spawn().await;
    let publisher = publisher(&server, "notes");
    assert_eq!(
        publisher.privacy_check(None).await.unwrap(),
        LinkDownloadName::Stored
    );
    assert!(server.state().objects.is_empty());

    let public_base = format!("{}/{}/notes", server.endpoint(), fake_server::BUCKET);
    assert_eq!(
        publisher.privacy_check(Some(&public_base)).await.unwrap(),
        LinkDownloadName::Stored
    );
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn privacy_check_keeps_the_name_in_links_when_stored_headers_are_ignored() {
    let server = fake_server::FakeS3Server::spawn().await;
    server.state().faults.ignore_stored_content_disposition = true;
    let publisher = publisher(&server, "notes");
    assert_eq!(
        publisher.privacy_check(None).await.unwrap(),
        LinkDownloadName::InLink
    );
    assert!(server.state().objects.is_empty());
}

#[test]
fn link_download_name_round_trips_and_refuses_unknown_values() {
    for name in [LinkDownloadName::Stored, LinkDownloadName::InLink] {
        assert_eq!(LinkDownloadName::parse(name.as_str()), Some(name));
    }
    assert_eq!(LinkDownloadName::parse(""), None);
    assert_eq!(LinkDownloadName::parse("Stored"), None);
}

#[tokio::test]
async fn privacy_check_refuses_a_public_endpoint_and_cleans_up() {
    let server = fake_server::FakeS3Server::spawn().await;
    server.state().faults.serve_unsigned_object_gets = true;
    let publisher = publisher(&server, "notes");
    let failure = publisher.privacy_check(None).await.unwrap_err();
    assert_eq!(failure.step, PrivacyCheckStep::UnsignedEndpoint);
    assert_no_secrets(&failure.to_string(), None);
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn privacy_check_refuses_a_public_derived_address_and_cleans_up() {
    let server = fake_server::FakeS3Server::spawn().await;
    server.state().faults.serve_unsigned_object_gets = true;
    // The endpoint check passes; the derived public address serves.
    server.state().faults.unsigned_gets_to_skip = 1;
    let publisher = publisher(&server, "notes");
    let public_base = format!("{}/{}/notes", server.endpoint(), fake_server::BUCKET);
    let failure = publisher
        .privacy_check(Some(&public_base))
        .await
        .unwrap_err();
    assert_eq!(failure.step, PrivacyCheckStep::UnsignedPublicUrl);
    assert_no_secrets(&failure.to_string(), None);
    assert!(server.state().objects.is_empty());
}

#[tokio::test]
async fn privacy_check_refuses_a_missing_disposition_and_cleans_up() {
    let server = fake_server::FakeS3Server::spawn().await;
    server.state().faults.drop_content_disposition = true;
    let publisher = publisher(&server, "notes");
    let failure = publisher.privacy_check(None).await.unwrap_err();
    assert_eq!(failure.step, PrivacyCheckStep::ContentDisposition);
    assert_no_secrets(&failure.to_string(), None);
    assert!(server.state().objects.is_empty());
}
