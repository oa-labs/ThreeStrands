use super::*;

#[test]
fn a_cursor_persisted_before_paging_existed_still_parses() {
    // Databases in the field hold a bare historyId. Upgrading must not
    // read that as a paging position or force a full resynchronization.
    let position = HistoryPosition::parse(&SyncCursor::new("12345"));
    assert_eq!(position.history_id, "12345");
    assert_eq!(position.page, None);
    assert_eq!(position.encode(), SyncCursor::new("12345"));
}

#[test]
fn a_mid_round_cursor_round_trips_its_page_token() {
    let cursor = HistoryPosition {
        history_id: "12345".into(),
        page: Some("tok-2".into()),
    }
    .encode();
    assert_eq!(cursor, SyncCursor::new("12345 tok-2"));
    let parsed = HistoryPosition::parse(&cursor);
    assert_eq!(parsed.history_id, "12345");
    assert_eq!(parsed.page.as_deref(), Some("tok-2"));
}

#[test]
fn a_history_round_keeps_its_start_until_the_final_page() {
    let start = HistoryPosition::parse(&SyncCursor::new("100"));

    let second = start.after_page("250".into(), Some("tok-2".into()));
    assert_eq!(
        second,
        HistoryPosition {
            history_id: "100".into(),
            page: Some("tok-2".into()),
        },
        "a page token must be replayed with the startHistoryId that issued it"
    );

    let third = second.after_page("260".into(), Some("tok-3".into()));
    assert_eq!(third.history_id, "100");
    assert_eq!(third.page.as_deref(), Some("tok-3"));

    let done = third.after_page("261".into(), None);
    assert_eq!(done.encode(), SyncCursor::new("261"));
}

#[test]
fn capabilities_report_server_search_provided_threads_and_gmail_labels() {
    // Gmail returns conversation ids and many-to-many labels; callers
    // rely on these to skip local threading and offer label toggles.
    let client = GmailClient::new(OAuthCredential::in_memory_for_test(
        "http://127.0.0.1:9/token",
        crate::auth::Tokens {
            access_token: "access".into(),
            refresh_token: Some("refresh".into()),
            expires_at: u64::MAX,
        },
    ));
    let capabilities = client.capabilities();
    assert!(capabilities.server_search);
    assert!(capabilities.provided_threads);
    assert_eq!(capabilities.label_model, LabelModel::GmailLabels);
    // Gmail stores the sent copy server-side, so an uncertain send is
    // resolved by find_sent_copy and delivery stays verifiable — the
    // reconcile path must keep Gmail on its existing error branch, never
    // the IMAP `unverifiable` outcome.
    assert!(capabilities.verifiable_delivery);
    // Gmail saves the sent copy itself during submission, so the engine
    // must NOT create a separate Sent-copy job for it.
    assert!(!capabilities.client_saves_sent_copy);
}

#[test]
fn raw_message_decoding_accepts_padded_and_unpadded_base64url() {
    assert_eq!(decode_raw_message(Some("SGVsbG8="), 64).unwrap(), b"Hello");
    assert_eq!(decode_raw_message(Some("SGVsbG8"), 64).unwrap(), b"Hello");
    // The production call site passes IMAP's raw-size policy limit.
    assert_eq!(
        decode_raw_message(
            Some("QUJD"),
            crate::provider::imap::policy::MAX_RAW_MESSAGE_BYTES
        )
        .unwrap(),
        b"ABC"
    );
}

#[test]
fn raw_message_decoding_refuses_invalid_base64url() {
    // Whitespace and the standard-alphabet characters are not base64url;
    // padding is only legal at the end; a length of 1 mod 4 is impossible.
    for data in ["SGVs bG8", "SGVsbG8+/w==", "SGV=bG8", "SGVsb"] {
        assert!(
            matches!(
                decode_raw_message(Some(data), 64),
                Err(ProviderError::Other(_))
            ),
            "{data:?}"
        );
    }
}

#[test]
fn raw_message_decoding_refuses_oversize_before_decoding() {
    // Eight invalid characters at a four-byte limit: the oversize answer
    // proves the length was refused before any decoding was attempted.
    assert!(matches!(
        decode_raw_message(Some("!!!!!!!!"), 4),
        Err(ProviderError::PermanentClientRejection(_))
    ));
    assert!(matches!(
        decode_raw_message(Some("SGVsbG8="), 4),
        Err(ProviderError::PermanentClientRejection(_))
    ));
    // Exactly at the limit decodes.
    assert_eq!(decode_raw_message(Some("SGVsbG8="), 5).unwrap(), b"Hello");
}

#[test]
fn raw_message_decoding_refuses_missing_and_empty_raw_content() {
    assert!(matches!(
        decode_raw_message(None, 64),
        Err(ProviderError::RetryableServer(_))
    ));
    for data in ["", "===="] {
        assert!(
            matches!(
                decode_raw_message(Some(data), 64),
                Err(ProviderError::Other(_))
            ),
            "{data:?}"
        );
    }
}

mod unauthorized_replay {
    use std::sync::{Arc, Mutex as StdMutex};

    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode as HttpStatus},
        routing::{get, post},
        Router,
    };

    use super::*;
    use crate::auth::Tokens;

    #[derive(Clone, Default)]
    struct Seen {
        /// Every Authorization header on each Gmail request, in order.
        api: Arc<StdMutex<Vec<Vec<String>>>>,
        token_refreshes: Arc<StdMutex<usize>>,
    }

    /// Gmail stand-in accepting only `accepted`, plus a token endpoint
    /// that answers every refresh with `invalid_grant`.
    async fn serve(accepted: Option<&'static str>) -> (String, Seen) {
        let seen = Seen::default();
        let router = Router::new()
            .route(
                "/api",
                get(
                    move |State(seen): State<Seen>, headers: HeaderMap| async move {
                        let values = headers
                            .get_all(AUTHORIZATION)
                            .iter()
                            .map(|value| value.to_str().unwrap().to_string())
                            .collect::<Vec<_>>();
                        let ok =
                            accepted.is_some_and(|token| values == [format!("Bearer {token}")]);
                        seen.api.lock().unwrap().push(values);
                        if ok {
                            (HttpStatus::OK, "{}")
                        } else {
                            (HttpStatus::UNAUTHORIZED, r#"{"error":{"code":401}}"#)
                        }
                    },
                ),
            )
            .route(
                "/token",
                post(|State(seen): State<Seen>| async move {
                    *seen.token_refreshes.lock().unwrap() += 1;
                    (HttpStatus::BAD_REQUEST, r#"{"error":"invalid_grant"}"#)
                }),
            )
            .with_state(seen.clone());
        let (origin, _) = crate::test_util::serve(router).await;
        (origin, seen)
    }

    fn client(base: &str, cached_access_token: &str) -> GmailClient {
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: cached_access_token.into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
    }

    #[tokio::test]
    async fn a_rejected_token_is_replaced_once_and_the_request_replayed() {
        let (base, seen) = serve(Some("fresh")).await;
        // Another request already refreshed past the token this one
        // carried, so the replay uses the cached replacement.
        let client = client(&base, "fresh");
        let request = client.http.get(format!("{base}/api")).bearer_auth("stale");

        client.send(request, false).await.unwrap();

        assert_eq!(
            *seen.api.lock().unwrap(),
            vec![
                vec!["Bearer stale".to_string()],
                vec!["Bearer fresh".to_string()]
            ],
            "the replay must replace, not append, the Authorization header"
        );
        assert_eq!(*seen.token_refreshes.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn a_401_refreshes_before_asking_for_reconnection() {
        let (base, seen) = serve(None).await;
        let client = client(&base, "revoked");
        let request = client
            .request(Method::GET, format!("{base}/api"))
            .await
            .unwrap();

        let error = client.send(request, false).await.unwrap_err();

        assert!(
            error.requires_reauthentication(),
            "unexpected error: {error}"
        );
        assert_eq!(*seen.token_refreshes.lock().unwrap(), 1);
        assert_eq!(seen.api.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_401_on_the_replacement_token_requires_reconnection() {
        let (base, seen) = serve(None).await;
        let client = client(&base, "fresh");
        let request = client.http.get(format!("{base}/api")).bearer_auth("stale");

        let error = client.send(request, false).await.unwrap_err();

        assert!(
            error.requires_reauthentication(),
            "unexpected error: {error}"
        );
        assert_eq!(seen.api.lock().unwrap().len(), 2, "replays at most once");
    }
}

/// Sync and label requests go to the configured API base like delivery
/// does, so a stand-in server can observe every Gmail call.
mod api_base {
    use std::sync::{Arc, Mutex as StdMutex};

    use axum::{
        extract::{RawQuery, State},
        routing::get,
        Json, Router,
    };
    use serde_json::json;

    use super::*;
    use crate::auth::Tokens;

    async fn serve() -> (String, Arc<StdMutex<Vec<String>>>) {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let router = Router::new()
                .route(
                    "/threads",
                    get(|State(seen): State<Arc<StdMutex<Vec<String>>>>, RawQuery(query): RawQuery| async move {
                        seen.lock().unwrap().push(format!("/threads?{}", query.unwrap_or_default()));
                        Json(json!({"threads": [{"id": "t1"}, {"id": "t2"}], "nextPageToken": "p2"}))
                    }),
                )
                .route(
                    "/labels",
                    get(|State(seen): State<Arc<StdMutex<Vec<String>>>>| async move {
                        seen.lock().unwrap().push("/labels".into());
                        Json(json!({"labels": [{"id": "Label_1", "name": "Receipts", "type": "user"}]}))
                    }),
                )
                .with_state(seen.clone());
        let (origin, _) = crate::test_util::serve(router).await;
        (origin, seen)
    }

    fn client(base: &str) -> GmailClient {
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "access".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(base)
    }

    #[tokio::test]
    async fn signatures_are_read_with_existing_authorization_and_keep_primary_and_alias_html() {
        use axum::http::HeaderMap;
        let router = Router::new().route("/settings/sendAs", get(|headers: HeaderMap, RawQuery(query): RawQuery| async move {
                assert_eq!(headers.get("authorization").unwrap(), "Bearer access");
                assert!(query.unwrap().contains("fields=sendAs"));
                Json(json!({"sendAs": [
                    {"sendAsEmail": "me@example.com", "signature": "<p><b>Alex</b></p>"},
                    {"sendAsEmail": "alias@example.com", "signature": "<table><tr><td>Team</td></tr></table>"},
                    {"sendAsEmail": "empty@example.com", "signature": "  "},
                    {"sendAsEmail": "unset@example.com"}
                ]}))
            }));
        let (base, _) = crate::test_util::serve(router).await;
        let signatures = client(&base).list_signatures().await.unwrap();
        assert_eq!(signatures.len(), 2);
        assert_eq!(signatures[0].address, "me@example.com");
        assert_eq!(signatures[1].html, "<table><tr><td>Team</td></tr></table>");
        assert_eq!(
            serde_json::to_value(&signatures[0]).unwrap(),
            json!({"address": "me@example.com", "html": "<p><b>Alex</b></p>"})
        );
    }

    #[tokio::test]
    async fn signatures_report_missing_permissions_instead_of_an_empty_library() {
        let router = Router::new().route(
            "/settings/sendAs",
            get(|| async {
                (
                    StatusCode::FORBIDDEN,
                    Json(json!({"error": {"message": "Insufficient permission"}})),
                )
            }),
        );
        let (base, _) = crate::test_util::serve(router).await;
        assert!(matches!(
            client(&base).list_signatures().await.unwrap_err(),
            ProviderError::PermanentClientRejection(_)
        ));
    }

    #[tokio::test]
    async fn inbox_listing_and_labels_use_the_configured_api_base() {
        let (base, seen) = serve().await;
        let client = client(&base);

        let page = client.list_inbox(None).await.unwrap();
        let labels = client.list_labels().await.unwrap();

        assert_eq!(page.thread_ids, ["t1", "t2"]);
        assert_eq!(page.next.as_deref(), Some("p2"));
        assert_eq!(labels[0].id, "Label_1");
        assert_eq!(labels[0].kind, "user");
        assert_eq!(
            *seen.lock().unwrap(),
            ["/threads?maxResults=100&labelIds=INBOX", "/labels"]
        );
    }
}

mod delivery {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex as StdMutex},
    };

    use axum::{
        extract::{Path, Query, State},
        http::StatusCode as HttpStatus,
        routing::{get, post},
        Json, Router,
    };

    use super::*;
    use crate::auth::Tokens;

    const OPERATION: &str = "op-1";
    const SENDER: &str = "me@example.com";

    #[derive(Clone, Default)]
    struct Stub {
        send_status: Arc<StdMutex<Option<(u16, String)>>>,
        send_bodies: Arc<StdMutex<Vec<serde_json::Value>>>,
        search: Arc<StdMutex<serde_json::Value>>,
        searches: Arc<StdMutex<Vec<String>>>,
        messages: Arc<StdMutex<HashMap<String, (u16, serde_json::Value)>>>,
    }

    async fn serve(stub: Stub) -> String {
        let router = Router::new()
                .route(
                    "/messages/send",
                    post(
                        |State(stub): State<Stub>, Json(body): Json<serde_json::Value>| async move {
                            stub.send_bodies.lock().unwrap().push(body);
                            let (status, body) =
                                stub.send_status.lock().unwrap().clone().unwrap();
                            (HttpStatus::from_u16(status).unwrap(), body)
                        },
                    ),
                )
                .route(
                    "/messages",
                    get(
                        |State(stub): State<Stub>,
                         Query(query): Query<HashMap<String, String>>| async move {
                            stub.searches
                                .lock()
                                .unwrap()
                                .push(query.get("q").cloned().unwrap_or_default());
                            Json(stub.search.lock().unwrap().clone())
                        },
                    ),
                )
                .route(
                    "/messages/{id}",
                    get(|State(stub): State<Stub>, Path(id): Path<String>| async move {
                        let (status, body) = stub
                            .messages
                            .lock()
                            .unwrap()
                            .get(&id)
                            .cloned()
                            .unwrap_or((404, serde_json::json!({"error": {"code": 404}})));
                        (HttpStatus::from_u16(status).unwrap(), Json(body))
                    }),
                )
                .with_state(stub);
        let (origin, _) = crate::test_util::serve(router).await;
        origin
    }

    fn client(base: &str) -> GmailClient {
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(base)
    }

    async fn send_with(status: u16, body: &str) -> Result<DeliveryReceipt, (bool, String)> {
        let stub = Stub::default();
        *stub.send_status.lock().unwrap() = Some((status, body.to_string()));
        let base = serve(stub.clone()).await;
        let delivery = client(&base).prepare_delivery().await.unwrap();
        let result = delivery.send_once(b"raw message", Some("thread-9")).await;
        assert_eq!(
            stub.send_bodies.lock().unwrap().len(),
            1,
            "send is non-idempotent and must be attempted exactly once"
        );
        result
    }

    #[tokio::test]
    async fn an_accepted_send_returns_the_gmail_receipt() {
        let stub = Stub::default();
        *stub.send_status.lock().unwrap() = Some((200, r#"{"id":"m-1","threadId":"t-1"}"#.into()));
        let base = serve(stub.clone()).await;
        let delivery = client(&base).prepare_delivery().await.unwrap();

        let receipt = delivery.send_once(b"hello", Some("t-1")).await.unwrap();

        assert_eq!(receipt.provider_message_id, "m-1");
        assert_eq!(receipt.thread_id.as_deref(), Some("t-1"));
        let bodies = stub.send_bodies.lock().unwrap();
        assert_eq!(
            bodies[0],
            serde_json::json!({"raw": "aGVsbG8", "threadId": "t-1"}),
            "raw is URL-safe base64 without padding and the thread is attached"
        );
    }

    #[tokio::test]
    async fn a_400_rejection_is_a_definite_failure() {
        let (definite, message) = send_with(400, r#"{"error":{"code":400}}"#)
            .await
            .unwrap_err();
        assert!(
            definite,
            "an explicit client rejection proves nothing was sent"
        );
        assert!(message.contains("HTTP 400"), "{message}");
        assert!(message.contains("Restore the draft"), "{message}");
    }

    #[tokio::test]
    async fn a_408_timeout_is_uncertain() {
        let (definite, message) = send_with(408, "").await.unwrap_err();
        assert!(!definite, "a request timeout may follow acceptance");
        assert!(message.contains("HTTP 408"), "{message}");
        assert!(message.contains("Delivery is uncertain"), "{message}");
    }

    #[tokio::test]
    async fn a_503_server_error_is_uncertain() {
        let (definite, message) = send_with(503, "").await.unwrap_err();
        assert!(!definite, "a server error may follow acceptance");
        assert!(message.contains("HTTP 503"), "{message}");
        assert!(message.contains("Delivery is uncertain"), "{message}");
    }

    #[tokio::test]
    async fn a_malformed_success_body_is_uncertain() {
        let (definite, message) = send_with(200, "not json").await.unwrap_err();
        assert!(
            !definite,
            "Gmail answered 2xx, so the message may have been sent"
        );
        assert!(message.contains("could not be read"), "{message}");

        let (definite, _) = send_with(200, r#"{"id":"m-1"}"#).await.unwrap_err();
        assert!(!definite, "a 2xx body missing threadId is also unreadable");
    }

    #[tokio::test]
    async fn a_transport_failure_is_uncertain() {
        // Reserve a loopback port, then close it so the connection is refused.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let delivery = client(&base).prepare_delivery().await.unwrap();

        let (definite, message) = delivery.send_once(b"raw", None).await.unwrap_err();

        assert!(
            !definite,
            "a transport failure cannot prove the send did not land"
        );
        assert!(message.contains("Check sent mail"), "{message}");
    }

    fn message(id: &str, message_id: &str, from: &str, labels: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "threadId": format!("thread-{id}"),
            "labelIds": labels,
            "payload": {
                "headers": [
                    {"name": "Message-ID", "value": message_id},
                    {"name": "From", "value": from},
                ],
            },
        })
    }

    async fn find_with(
        candidates: &[(&str, u16, serde_json::Value)],
    ) -> (ProviderResult<Option<DeliveryReceipt>>, Stub) {
        let stub = Stub::default();
        *stub.search.lock().unwrap() = if candidates.is_empty() {
            serde_json::json!({"resultSizeEstimate": 0})
        } else {
            serde_json::json!({
                "messages": candidates
                    .iter()
                    .map(|(id, _, _)| serde_json::json!({"id": id, "threadId": format!("thread-{id}")}))
                    .collect::<Vec<_>>(),
            })
        };
        for (id, status, body) in candidates {
            stub.messages
                .lock()
                .unwrap()
                .insert(id.to_string(), (*status, body.clone()));
        }
        let base = serve(stub.clone()).await;
        let result = client(&base).find_sent_copy(OPERATION, SENDER).await;
        (result, stub)
    }

    #[tokio::test]
    async fn a_verified_sent_copy_is_found() {
        let (result, stub) = find_with(&[(
            "m-1",
            200,
            message(
                "m-1",
                "<op-1@threestrands.local>",
                "Me <ME@example.com>",
                &["SENT"],
            ),
        )])
        .await;

        let receipt = result.unwrap().expect("verified copy");
        assert_eq!(receipt.provider_message_id, "m-1");
        assert_eq!(receipt.thread_id.as_deref(), Some("thread-m-1"));
        assert_eq!(
            *stub.searches.lock().unwrap(),
            vec!["in:sent rfc822msgid:op-1@threestrands.local".to_string()]
        );
    }

    #[tokio::test]
    async fn an_empty_search_finds_no_sent_copy() {
        let (result, _) = find_with(&[]).await;
        assert!(result.unwrap().is_none());
    }

    #[tokio::test]
    async fn search_hits_that_fail_verification_are_not_a_sent_copy() {
        let candidates = [
            (
                "wrong-id",
                message("wrong-id", "<op-2@threestrands.local>", SENDER, &["SENT"]),
            ),
            (
                "wrong-sender",
                message(
                    "wrong-sender",
                    "<op-1@threestrands.local>",
                    "other@example.com",
                    &["SENT"],
                ),
            ),
            (
                "two-senders",
                message(
                    "two-senders",
                    "<op-1@threestrands.local>",
                    "me@example.com, other@example.com",
                    &["SENT"],
                ),
            ),
            (
                "not-sent",
                message("not-sent", "<op-1@threestrands.local>", SENDER, &["INBOX"]),
            ),
        ];
        for (id, body) in candidates {
            let (result, _) = find_with(&[(id, 200, body)]).await;
            assert!(
                result.unwrap().is_none(),
                "candidate {id} must not verify as the sent copy"
            );
        }
    }

    #[tokio::test]
    async fn verification_skips_unverified_hits_before_a_verified_one() {
        let (result, _) = find_with(&[
            (
                "decoy",
                200,
                message("decoy", "<op-1@threestrands.local>", SENDER, &["DRAFT"]),
            ),
            (
                "real",
                200,
                message("real", "op-1@threestrands.local", SENDER, &["SENT"]),
            ),
        ])
        .await;
        assert_eq!(result.unwrap().unwrap().provider_message_id, "real");
    }

    #[tokio::test]
    async fn a_candidate_that_cannot_be_fetched_is_an_error_not_absence() {
        let (result, _) =
            find_with(&[("vanished", 404, serde_json::json!({"error": {"code": 404}}))]).await;
        assert!(
            matches!(result, Err(ProviderError::NotFound)),
            "unexpected result: {:?}",
            result.map(|found| found.map(|r| r.provider_message_id))
        );
    }
}

#[test]
fn gmail_errors_read_as_status_message_and_reason() {
    let quota = r#"{
  "error": {
    "code": 403,
    "message": "Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'.",
    "errors": [
      {
        "message": "Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'.",
        "domain": "usageLimits",
        "reason": "rateLimitExceeded"
      }
    ],
    "status": "PERMISSION_DENIED"
  }
}"#;
    assert_eq!(
            gmail_error_detail(StatusCode::FORBIDDEN, quota),
            "403 Forbidden: Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'. (rateLimitExceeded)"
        );
    // Only the item carries a message, or only a reason.
    assert_eq!(
        gmail_error_detail(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"errors":[{"message":"Invalid id value","reason":"invalidArgument"}]}}"#
        ),
        "400 Bad Request: Invalid id value (invalidArgument)"
    );
    assert_eq!(
        gmail_error_detail(
            StatusCode::FORBIDDEN,
            r#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#
        ),
        "403 Forbidden: insufficientPermissions"
    );
}

#[test]
fn a_reply_that_is_not_gmail_error_json_stays_on_one_short_line() {
    assert_eq!(
        gmail_error_detail(StatusCode::BAD_GATEWAY, ""),
        "502 Bad Gateway"
    );
    assert_eq!(
        gmail_error_detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "<html>\n  <body>Down</body>\n</html>"
        ),
        "503 Service Unavailable: <html> <body>Down</body> </html>"
    );
    let long = "é".repeat(MAX_RAW_ERROR_CHARS + 50);
    let detail = gmail_error_detail(StatusCode::INTERNAL_SERVER_ERROR, &long);
    assert!(detail.ends_with('…'));
    assert_eq!(
        detail.chars().filter(|c| *c == 'é').count(),
        MAX_RAW_ERROR_CHARS
    );
    assert!(
        !gmail_error_detail(StatusCode::FORBIDDEN, r#"{"error":{"message":"a\nb"}}"#)
            .contains('\n')
    );
}

#[test]
fn recognizes_gmail_quota_errors_returned_as_forbidden() {
    assert!(is_quota_error(
        r#"{"error":{"errors":[{"reason":"rateLimitExceeded"}]}}"#
    ));
    assert!(is_quota_error(
        r#"{"error":{"message":"Quota exceeded for quota metric 'Total Query Cost'"}}"#
    ));
    assert!(!is_quota_error(
        r#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#
    ));
}

#[test]
fn every_client_for_an_account_spends_one_quota_budget() {
    let credential = || {
        OAuthCredential::in_memory_for_test(
            "http://127.0.0.1:9/token",
            crate::auth::Tokens {
                access_token: "token".into(),
                refresh_token: None,
                expires_at: u64::MAX,
            },
        )
    };
    // Sync, message opens, attachments, and sending each build their own
    // client; they must not each get a full budget.
    assert!(Arc::ptr_eq(
        &GmailClient::new(credential()).quota,
        &GmailClient::new(credential()).quota
    ));
}

#[test]
fn quota_retries_wait_for_the_usage_window() {
    assert_eq!(retry_delay(0, true), Duration::from_secs(15));
    assert_eq!(retry_delay(2, true), Duration::from_secs(60));
    assert_eq!(retry_delay(2, false), Duration::from_secs(4));
}

#[test]
fn only_temporary_authentication_errors_retry_mutations() {
    assert!(ProviderError::TransientTransport("offline".into()).retry_mutation());
    assert!(ProviderError::RetryableServer("503".into()).retry_mutation());
    assert!(ProviderError::Authentication("token endpoint unavailable".into()).retry_mutation());
    assert!(
        ProviderError::ReauthenticationRequired("invalid_grant".into()).requires_reauthentication()
    );
    assert!(
        !ProviderError::ReauthenticationRequired("401".into()).retry_mutation(),
        "persistent authentication failures must pause instead of rescheduling"
    );
    assert!(!ProviderError::InvalidOperation("bad label".into()).retry_mutation());
    assert!(!ProviderError::PermanentClientRejection("permission denied".into()).retry_mutation());
}

#[test]
fn persistent_unauthorized_response_requires_reauthentication() {
    assert!(matches!(
        classify_client_rejection(StatusCode::UNAUTHORIZED, "401".into()),
        ProviderError::ReauthenticationRequired(_)
    ));
}

#[test]
fn spam_message_modify_payload_adds_spam_and_removes_inbox() {
    let ids = vec!["message-1".to_string(), "message-2".to_string()];
    let add = vec!["SPAM".to_string()];
    let remove = vec!["INBOX".to_string()];
    let payload = serde_json::to_value(BatchModifyRequest {
        ids: &ids,
        add_label_ids: &add,
        remove_label_ids: &remove,
    })
    .unwrap();

    assert_eq!(
        payload,
        serde_json::json!({
            "ids": ["message-1", "message-2"],
            "addLabelIds": ["SPAM"],
            "removeLabelIds": ["INBOX"],
        }),
    );
    assert!(message_modify_url(API, &ids)
        .unwrap()
        .ends_with("/messages/batchModify"));
    assert!(message_modify_url(API, &ids[..1])
        .unwrap()
        .ends_with("/messages/message-1/modify"));
}

mod full_fetch {
    use axum::{
        extract::{Path, State},
        http::StatusCode as HttpStatus,
        routing::get,
        Router,
    };
    use std::sync::{Arc, Mutex as StdMutex};

    use super::*;
    use crate::auth::Tokens;

    const INVALID_ID: &str = r#"{"error":{"code":400,"message":"Invalid id value","errors":[{"message":"Invalid id value","domain":"global","reason":"invalidArgument"}],"status":"INVALID_ARGUMENT"}}"#;
    const FAILED_PRECONDITION: &str = r#"{"error":{"code":400,"message":"Precondition check failed.","errors":[{"message":"Precondition check failed.","domain":"global","reason":"failedPrecondition"}],"status":"FAILED_PRECONDITION"}}"#;

    async fn serve(status: u16, body: &'static str) -> String {
        let reply = Arc::new(StdMutex::new((status, body)));
        let router = Router::new()
            .route(
                "/threads/{id}",
                get(
                    |State(reply): State<Arc<StdMutex<(u16, &'static str)>>>,
                     Path(_): Path<String>| async move {
                        let (status, body) = *reply.lock().unwrap();
                        (HttpStatus::from_u16(status).unwrap(), body)
                    },
                ),
            )
            .with_state(reply);
        let (origin, _) = crate::test_util::serve(router).await;
        origin
    }

    async fn fetch(status: u16, body: &'static str) -> ProviderResult<Vec<RawMessage>> {
        let base = serve(status, body).await;
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(&base)
        .fetch_thread("t-1")
        .await
    }

    #[tokio::test]
    async fn full_message_and_thread_responses_decode_body_charsets() {
        let message = serde_json::json!({
            "id": "m-1",
            "threadId": "t-1",
            "payload": {
                "mimeType": "text/plain",
                "headers": [{"name": "Content-Type", "value": "text/plain; charset=windows-1252"}],
                "body": {"data": "Y2Fm6Q=="}
            }
        });
        let thread = serde_json::json!({"messages": [message.clone()]});
        let router = Router::new()
            .route(
                "/messages/m-1",
                get(move || std::future::ready(message.to_string())),
            )
            .route(
                "/threads/t-1",
                get(move || std::future::ready(thread.to_string())),
            );
        let (base, _server) = crate::test_util::serve(router).await;
        let client = GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(&base);

        let direct = client.fetch_message("m-1").await.unwrap();
        let mut threaded = client.fetch_thread("t-1").await.unwrap();
        assert_eq!(threaded.len(), 1);
        for raw in [direct, threaded.pop().unwrap()] {
            let normalized = crate::mime::normalize(&raw).unwrap();
            assert_eq!(normalized.body_text, "café");
            let restored = serde_json::from_str(&normalized.metadata_json).unwrap();
            assert_eq!(crate::mime::normalize(&restored).unwrap().body_text, "café");

            let database = crate::db::Database::open_memory();
            database.upsert_thread("gmail", &[normalized]).unwrap();
            let matches = database
                .search_threads(
                    &crate::models::SearchThreadsRequest {
                        query: "café".into(),
                        limit: None,
                        offset: None,
                        include_archived: Some(true),
                    },
                    Some("gmail"),
                )
                .unwrap();
            assert_eq!(matches.len(), 1);
        }
    }

    #[tokio::test]
    async fn a_404_and_the_structured_invalid_id_answer_say_the_thread_is_gone() {
        assert!(matches!(
            fetch(404, "{}").await,
            Err(ProviderError::NotFound)
        ));
        assert!(matches!(
            fetch(400, INVALID_ID).await,
            Err(ProviderError::NotFound)
        ));
    }

    #[tokio::test]
    async fn other_400s_do_not_say_the_thread_is_gone() {
        for body in [FAILED_PRECONDITION, "not json", "{}"] {
            assert!(
                matches!(
                    fetch(400, body).await,
                    Err(ProviderError::InvalidOperation(_))
                ),
                "{body}"
            );
        }
        assert!(matches!(
            fetch(422, INVALID_ID).await,
            Err(ProviderError::InvalidOperation(_))
        ));
    }

    #[test]
    fn only_a_400_with_an_invalid_argument_error_names_the_identifier_invalid() {
        assert!(is_invalid_identifier(StatusCode::BAD_REQUEST, INVALID_ID));
        assert!(!is_invalid_identifier(
            StatusCode::BAD_REQUEST,
            FAILED_PRECONDITION
        ));
        assert!(!is_invalid_identifier(StatusCode::FORBIDDEN, INVALID_ID));
        // Message wording alone proves nothing without the structured reason.
        assert!(!is_invalid_identifier(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"Invalid id value"}}"#
        ));
    }
}

/// The retry loop in `send_with_retries`, driven through a scripted raw
/// HTTP server. Backoff waits are recorded, not slept (the client's
/// request timeouts make a paused tokio clock race the socket).
mod request_retries {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::auth::Tokens;

    #[derive(Clone, Copy)]
    enum Step {
        /// Close the connection without answering: a transport error.
        Drop,
        Reply {
            status: u16,
            retry_after: Option<&'static str>,
            body: &'static str,
        },
    }

    const OK: Step = Step::Reply {
        status: 200,
        retry_after: None,
        body: r#"{"messages":[]}"#,
    };

    fn failure(status: u16, retry_after: Option<&'static str>) -> Step {
        Step::Reply {
            status,
            retry_after,
            body: "{}",
        }
    }

    /// Answers each connection with the next step, repeating the last
    /// one once the script runs out. Returns the base URL and the number
    /// of requests received.
    async fn serve(script: Vec<Step>) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let index = counter.fetch_add(1, Ordering::SeqCst);
                let step = script[index.min(script.len() - 1)];
                let mut seen = Vec::new();
                let mut chunk = [0_u8; 1024];
                while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(read) => seen.extend_from_slice(&chunk[..read]),
                    }
                }
                let Step::Reply {
                    status,
                    retry_after,
                    body,
                } = step
                else {
                    continue; // dropping the stream closes it unanswered
                };
                let retry_after = retry_after
                    .map(|value| format!("Retry-After: {value}\r\n"))
                    .unwrap_or_default();
                let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{retry_after}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        (base, attempts)
    }

    fn client(base: &str) -> GmailClient {
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(base)
    }

    /// A client whose retry waits are recorded instead of slept.
    fn recording_client(base: &str) -> (GmailClient, Arc<std::sync::Mutex<Vec<Duration>>>) {
        let waits = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut client = client(base);
        client.recorded_waits = Some(waits.clone());
        (client, waits)
    }

    /// Each wait is the backoff plus under 250 ms of jitter.
    fn assert_waits(waits: &[Duration], seconds: &[u64]) {
        assert_eq!(waits.len(), seconds.len(), "{waits:?}");
        for (wait, base) in waits.iter().zip(seconds) {
            let base = Duration::from_secs(*base);
            assert!(
                *wait >= base && *wait < base + Duration::from_millis(250),
                "waited {wait:?}, expected {base:?} plus jitter"
            );
        }
    }

    /// Runs one thread fetch against `script`; returns its result, the
    /// attempts made and the waits between them.
    async fn fetch(script: Vec<Step>) -> (ProviderResult<Vec<RawMessage>>, usize, Vec<Duration>) {
        let (base, attempts) = serve(script).await;
        let (client, waits) = recording_client(&base);
        let result = client.fetch_thread("t-1").await;
        let waits = waits.lock().unwrap().clone();
        (result, attempts.load(Ordering::SeqCst), waits)
    }

    #[test]
    fn retry_after_is_whole_seconds_clamped_to_one_to_sixty() {
        let seconds = |value| parse_retry_after(Some(value)).map(|delay| delay.as_secs());
        assert_eq!(seconds("0"), Some(1)); // below the floor
        assert_eq!(seconds("1"), Some(1)); // exact lower limit
        assert_eq!(seconds("7"), Some(7)); // inside
        assert_eq!(seconds("60"), Some(60)); // exact upper limit
        assert_eq!(seconds("61"), Some(60)); // above the ceiling
        assert_eq!(seconds("999999999999"), Some(60));
        for unusable in ["soon", "-5", "1.5", "", "Wed, 21 Oct 2026 07:28:00 GMT"] {
            assert_eq!(seconds(unusable), None, "{unusable:?}");
        }
        assert_eq!(parse_retry_after(None), None);
    }

    #[tokio::test]
    async fn a_server_error_is_retried_after_the_backoff_and_then_succeeds() {
        let (result, attempts, waits) = fetch(vec![failure(503, None), OK]).await;
        assert!(result.is_ok());
        assert_eq!(attempts, 2);
        assert_waits(&waits, &[1]);
    }

    #[tokio::test]
    async fn retries_run_out_after_five_attempts_and_surface_the_last_error() {
        let (result, attempts, waits) = fetch(vec![failure(500, None)]).await;
        assert_eq!(attempts, 5, "one try plus RETRIES retries");
        match result {
            Err(ProviderError::RetryableServer(detail)) => {
                assert!(detail.contains("500"), "{detail}")
            }
            other => panic!("expected RetryableServer, got {other:?}"),
        }
        assert_waits(&waits, &[1, 2, 4, 8]);
    }

    #[tokio::test]
    async fn the_wait_follows_retry_after_clamped_to_one_to_sixty_seconds() {
        for (header, expected) in [
            ("0", 1),
            ("1", 1),
            ("7", 7),
            ("60", 60),
            ("61", 60),
            ("3600", 60),
        ] {
            let (result, attempts, waits) = fetch(vec![failure(503, Some(header)), OK]).await;
            assert!(result.is_ok(), "{header}");
            assert_eq!(attempts, 2, "{header}");
            assert_waits(&waits, &[expected]);
        }
    }

    #[tokio::test]
    async fn a_missing_or_garbage_retry_after_falls_back_to_the_doubling_backoff() {
        for header in [None, Some("soon")] {
            let (result, attempts, waits) =
                fetch(vec![failure(503, header), failure(503, header), OK]).await;
            assert!(result.is_ok(), "{header:?}");
            assert_eq!(attempts, 3, "{header:?}");
            assert_waits(&waits, &[1, 2]);
        }
    }

    #[tokio::test]
    async fn a_dropped_connection_is_retried_and_then_succeeds() {
        let (result, attempts, waits) = fetch(vec![Step::Drop, OK]).await;
        assert!(result.is_ok());
        assert_eq!(attempts, 2);
        assert_waits(&waits, &[1]);
    }

    #[tokio::test]
    async fn transport_errors_that_never_clear_surface_as_transient_after_all_retries() {
        let (result, attempts, waits) = fetch(vec![Step::Drop]).await;
        assert_eq!(attempts, 5);
        assert!(matches!(result, Err(ProviderError::TransientTransport(_))));
        assert_waits(&waits, &[1, 2, 4, 8]);
    }

    #[tokio::test]
    async fn an_unsupported_request_scheme_fails_without_retrying() {
        let (client, waits) = recording_client("ftp://example.invalid");
        let result = client.fetch_thread("t-1").await;
        assert!(matches!(result, Err(ProviderError::InvalidOperation(_))));
        assert!(waits.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_history_404_is_an_invalid_cursor_without_retrying() {
        let (base, attempts) = serve(vec![failure(404, None)]).await;
        let (client, waits) = recording_client(&base);
        let result = client.poll(&SyncCursor::new("12345")).await;
        assert!(matches!(result, Err(ProviderError::InvalidCursor)));
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(waits.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_404_outside_history_is_not_found_without_retrying() {
        let (result, attempts, waits) = fetch(vec![failure(404, None)]).await;
        assert!(matches!(result, Err(ProviderError::NotFound)));
        assert_eq!(attempts, 1);
        assert!(waits.is_empty());
    }

    #[tokio::test]
    async fn a_request_that_must_not_be_replayed_is_sent_once_whatever_the_failure() {
        for step in [failure(503, Some("1")), failure(429, None), Step::Drop] {
            let (base, attempts) = serve(vec![step, OK]).await;
            let (client, waits) = recording_client(&base);
            let request = client
                .request(Method::POST, format!("{base}/labels"))
                .await
                .unwrap();
            let result = client.send_without_replay(request).await;
            assert!(result.is_err());
            assert_eq!(attempts.load(Ordering::SeqCst), 1);
            assert!(waits.lock().unwrap().is_empty());
        }
    }
}

mod server_drafts {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex as StdMutex},
    };

    use axum::{
        extract::{Path, Query, State},
        http::{Method as HttpMethod, StatusCode as HttpStatus},
        routing::{any, get},
        Json, Router,
    };

    use super::*;
    use crate::auth::Tokens;

    #[derive(Clone, Default)]
    struct Stub {
        /// (method, path, query or JSON body) per request.
        seen: Arc<StdMutex<Vec<(String, String, serde_json::Value)>>>,
        /// Status for the next responses, in order; 200 once exhausted.
        statuses: Arc<StdMutex<Vec<u16>>>,
    }

    impl Stub {
        fn next_status(&self) -> HttpStatus {
            let mut statuses = self.statuses.lock().unwrap();
            let status = if statuses.is_empty() {
                200
            } else {
                statuses.remove(0)
            };
            HttpStatus::from_u16(status).unwrap()
        }
    }

    async fn serve(stub: Stub) -> String {
        let router = Router::new()
                .route(
                    "/drafts",
                    get(|State(stub): State<Stub>, Query(query): Query<HashMap<String, String>>| async move {
                        stub.seen.lock().unwrap().push(("GET".into(), "/drafts".into(), serde_json::json!(query)));
                        let page = if query.get("pageToken").map(String::as_str) == Some("p2") {
                            serde_json::json!({"drafts": [{"id": "d-8", "message": {"id": "m-8"}}]})
                        } else {
                            serde_json::json!({"drafts": [{"id": "d-7", "message": {"id": "m-7"}}], "nextPageToken": "p2"})
                        };
                        (stub.next_status(), Json(page))
                    })
                    .post(|State(stub): State<Stub>, Json(body): Json<serde_json::Value>| async move {
                        stub.seen.lock().unwrap().push(("POST".into(), "/drafts".into(), body));
                        (stub.next_status(), Json(serde_json::json!({"id": "d-1", "message": {"id": "m-1"}})))
                    }),
                )
                .route(
                    "/drafts/{id}",
                    any(|State(stub): State<Stub>, method: HttpMethod, Path(id): Path<String>, Query(query): Query<HashMap<String, String>>, body: String| async move {
                        let body = serde_json::from_str(&body).unwrap_or(serde_json::json!(query));
                        stub.seen.lock().unwrap().push((method.to_string(), format!("/drafts/{id}"), body));
                        use base64::Engine;
                        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"Subject: Hi\r\n\r\nBody");
                        (stub.next_status(), Json(serde_json::json!({"id": id, "message": {"id": "m-2", "threadId": "t-3", "raw": raw}})))
                    }),
                )
                .with_state(stub);
        let (origin, _) = crate::test_util::serve(router).await;
        origin
    }

    fn client(base: &str) -> GmailClient {
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(base)
    }

    fn raw_of(body: &serde_json::Value) -> Vec<u8> {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(body["message"]["raw"].as_str().unwrap())
            .unwrap()
    }

    #[tokio::test]
    async fn gmail_keeps_server_drafts() {
        assert!(client("http://127.0.0.1:9").server_drafts());
    }

    #[tokio::test]
    async fn create_and_update_send_the_raw_message_in_its_thread() {
        let stub = Stub::default();
        let gmail = client(&serve(stub.clone()).await);
        let created = gmail
            .create_server_draft(b"Subject: Hi\r\n\r\nBody", Some("t-9"))
            .await
            .unwrap();
        assert_eq!(
            created,
            ServerDraft {
                id: "d-1".into(),
                version: Some("m-1".into())
            }
        );
        let updated = gmail
            .update_server_draft("d-1", b"Subject: Hi\r\n\r\nEdited", None)
            .await
            .unwrap();
        assert_eq!(
            updated,
            ServerDraft {
                id: "d-1".into(),
                version: Some("m-2".into())
            }
        );

        let seen = stub.seen.lock().unwrap().clone();
        assert_eq!(
            (seen[0].0.as_str(), seen[0].1.as_str()),
            ("POST", "/drafts")
        );
        assert_eq!(raw_of(&seen[0].2), b"Subject: Hi\r\n\r\nBody");
        assert_eq!(seen[0].2["message"]["threadId"], "t-9");
        assert_eq!(
            (seen[1].0.as_str(), seen[1].1.as_str()),
            ("PUT", "/drafts/d-1")
        );
        assert_eq!(seen[1].2["id"], "d-1");
        assert_eq!(raw_of(&seen[1].2), b"Subject: Hi\r\n\r\nEdited");
        assert!(seen[1].2["message"].get("threadId").is_none());
    }

    #[tokio::test]
    async fn a_failed_create_is_never_replayed() {
        let stub = Stub::default();
        stub.statuses.lock().unwrap().push(503);
        let gmail = client(&serve(stub.clone()).await);
        let result = gmail.create_server_draft(b"raw", None).await;
        assert!(
            matches!(result, Err(ProviderError::RetryableServer(_))),
            "{result:?}"
        );
        assert_eq!(
            stub.seen.lock().unwrap().len(),
            1,
            "a replayed create could leave two drafts"
        );
    }

    #[tokio::test]
    async fn a_quota_rejection_holds_back_every_request_on_the_account() {
        let stub = Stub::default();
        stub.statuses.lock().unwrap().push(429);
        let gmail = client(&serve(stub.clone()).await);
        assert!(gmail.quota.paused_for().is_zero());
        let result = gmail.create_server_draft(b"raw", None).await;
        assert!(
            matches!(result, Err(ProviderError::RetryableServer(_))),
            "{result:?}"
        );
        // The create is not replayed, but the account still backs off for
        // Gmail's usage window before its next request of any kind.
        assert_eq!(stub.seen.lock().unwrap().len(), 1);
        assert!(
            gmail.quota.paused_for() >= Duration::from_secs(14),
            "{:?}",
            gmail.quota.paused_for()
        );
    }

    #[tokio::test]
    async fn other_rejections_do_not_pause_the_account() {
        let stub = Stub::default();
        stub.statuses.lock().unwrap().push(503);
        let gmail = client(&serve(stub.clone()).await);
        let _ = gmail.create_server_draft(b"raw", None).await;
        assert!(gmail.quota.paused_for().is_zero());
    }

    #[tokio::test]
    async fn updates_and_deletes_report_a_draft_deleted_on_the_server() {
        let stub = Stub::default();
        stub.statuses.lock().unwrap().extend([404, 404]);
        let gmail = client(&serve(stub.clone()).await);
        assert!(matches!(
            gmail.update_server_draft("gone", b"raw", None).await,
            Err(ProviderError::NotFound)
        ));
        assert!(matches!(
            gmail.delete_server_draft("gone").await,
            Err(ProviderError::NotFound)
        ));
        let seen = stub.seen.lock().unwrap().clone();
        assert_eq!(
            (seen[1].0.as_str(), seen[1].1.as_str()),
            ("DELETE", "/drafts/gone")
        );
    }

    #[tokio::test]
    async fn listing_follows_every_page_and_reports_versions() {
        let stub = Stub::default();
        let gmail = client(&serve(stub.clone()).await);
        let listed = gmail.list_server_drafts().await.unwrap();
        assert_eq!(
            listed,
            [
                ServerDraft {
                    id: "d-7".into(),
                    version: Some("m-7".into())
                },
                ServerDraft {
                    id: "d-8".into(),
                    version: Some("m-8".into())
                },
            ]
        );
        let seen = stub.seen.lock().unwrap().clone();
        assert_eq!(seen[1].2["pageToken"], "p2");
    }

    #[tokio::test]
    async fn a_refused_listing_is_not_replayed() {
        // The draft pull's own schedule retries, with backoff.
        let stub = Stub::default();
        stub.statuses.lock().unwrap().push(503);
        let gmail = client(&serve(stub.clone()).await);
        assert!(matches!(
            gmail.list_server_drafts().await,
            Err(ProviderError::RetryableServer(_))
        ));
        assert_eq!(stub.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_account_with_no_drafts_lists_none() {
        // Gmail sends 204 and no body when the fields mask leaves nothing.
        let stub = Stub::default();
        stub.statuses.lock().unwrap().push(204);
        let gmail = client(&serve(stub.clone()).await);
        assert_eq!(gmail.list_server_drafts().await.unwrap(), []);
        assert_eq!(stub.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_empty_reply_where_a_draft_is_required_names_what_is_missing() {
        let stub = Stub::default();
        stub.statuses.lock().unwrap().push(204);
        let gmail = client(&serve(stub.clone()).await);
        let error = gmail
            .update_server_draft("d-1", b"raw", None)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, ProviderError::RetryableServer(detail) if detail.contains("missing field `id`")),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn fetching_returns_the_raw_message_and_thread() {
        let stub = Stub::default();
        let gmail = client(&serve(stub.clone()).await);
        let fetched = gmail.fetch_server_draft("d-1").await.unwrap();
        assert_eq!(fetched.raw, b"Subject: Hi\r\n\r\nBody");
        assert_eq!(fetched.thread_id.as_deref(), Some("t-3"));
        assert_eq!(
            fetched.draft,
            ServerDraft {
                id: "d-1".into(),
                version: Some("m-2".into())
            }
        );
        assert_eq!(stub.seen.lock().unwrap()[0].2["format"], "raw");
    }

    #[tokio::test]
    async fn the_version_check_reads_no_content_and_reports_a_deleted_draft() {
        let stub = Stub::default();
        let gmail = client(&serve(stub.clone()).await);
        assert_eq!(
            gmail.server_draft_version("d-1").await.unwrap().as_deref(),
            Some("m-2")
        );
        assert_eq!(stub.seen.lock().unwrap()[0].2["format"], "minimal");
        stub.statuses.lock().unwrap().push(404);
        assert_eq!(gmail.server_draft_version("gone").await.unwrap(), None);
    }

    #[tokio::test]
    async fn find_searches_drafts_by_exact_message_id() {
        let stub = Stub::default();
        let gmail = client(&serve(stub.clone()).await);
        let found = gmail
            .find_server_draft("draft-1@threestrands.local")
            .await
            .unwrap();
        assert_eq!(
            found,
            Some(ServerDraft {
                id: "d-7".into(),
                version: Some("m-7".into())
            })
        );
        let seen = stub.seen.lock().unwrap().clone();
        assert_eq!(seen[0].2["q"], "rfc822msgid:draft-1@threestrands.local");
    }
}

mod raw_fetch {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex as StdMutex},
    };

    use axum::{
        extract::{Path, Query, State},
        http::StatusCode as HttpStatus,
        routing::get,
        Json, Router,
    };

    use super::*;
    use crate::auth::Tokens;
    use crate::provider::MailFetch;

    #[derive(Clone, Default)]
    struct Stub {
        response: Arc<StdMutex<(u16, serde_json::Value)>>,
        seen: Arc<StdMutex<Vec<(String, HashMap<String, String>)>>>,
    }

    async fn serve(stub: Stub) -> String {
        let router = Router::new()
            .route(
                "/messages/{id}",
                get(
                    |State(stub): State<Stub>,
                     Path(id): Path<String>,
                     Query(query): Query<HashMap<String, String>>| async move {
                        stub.seen.lock().unwrap().push((id, query));
                        let (status, body) = stub.response.lock().unwrap().clone();
                        (HttpStatus::from_u16(status).unwrap(), Json(body))
                    },
                ),
            )
            .with_state(stub);
        let (origin, _) = crate::test_util::serve(router).await;
        origin
    }

    fn client(base: &str) -> GmailClient {
        GmailClient::new(OAuthCredential::in_memory_for_test(
            &format!("{base}/token"),
            Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        ))
        .with_api_base(base)
    }

    #[tokio::test]
    async fn raw_message_fetches_format_raw_and_returns_the_wire_bytes() {
        use base64::Engine;

        let wire = b"From: a@b.com\r\nSubject: Hi\r\n\r\nBody\r\n";
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(wire);
        let stub = Stub::default();
        *stub.response.lock().unwrap() = (200, serde_json::json!({ "raw": encoded }));
        let gmail = client(&serve(stub.clone()).await);
        assert_eq!(gmail.raw_message("m-1").await.unwrap(), wire);
        let seen = stub.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "m-1");
        assert_eq!(seen[0].1.get("format").map(String::as_str), Some("raw"));
    }

    #[tokio::test]
    async fn raw_message_maps_a_404_to_not_found() {
        let stub = Stub::default();
        *stub.response.lock().unwrap() = (404, serde_json::json!({"error": {"code": 404}}));
        let gmail = client(&serve(stub.clone()).await);
        assert!(matches!(
            gmail.raw_message("gone").await,
            Err(ProviderError::NotFound)
        ));
    }

    #[tokio::test]
    async fn raw_message_refuses_a_response_without_raw_content() {
        let stub = Stub::default();
        *stub.response.lock().unwrap() = (200, serde_json::json!({"id": "m-1"}));
        let gmail = client(&serve(stub.clone()).await);
        assert!(matches!(
            gmail.raw_message("m-1").await,
            Err(ProviderError::RetryableServer(_))
        ));
    }
}

#[test]
fn empty_message_batch_has_no_modify_url() {
    assert_eq!(message_modify_url(API, &[]), None);
}
