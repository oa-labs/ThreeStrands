use super::*;
use axum::{
    extract::{Form, State},
    routing::post,
    Json, Router,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{json, Value};
use std::collections::HashMap;

fn google_app() -> OAuthApp {
    config().gmail_app_for(None).unwrap()
}

fn config() -> AuthConfig {
    AuthConfig::google_for_test()
}

fn gmail_credential(key: &str) -> OAuthCredential {
    google_app().mail_credential(key)
}

type CapturedForms = Arc<Mutex<Vec<HashMap<String, String>>>>;

async fn capture_token_request(
    State(requests): State<CapturedForms>,
    Form(form): Form<HashMap<String, String>>,
) -> Json<Value> {
    requests.lock().unwrap().push(form);
    Json(json!({
        "access_token": "exchanged-access",
        "refresh_token": "exchanged-refresh",
        "token_type": "Bearer",
        "expires_in": 3600
    }))
}

async fn error_token_response(
    State((status, code)): State<(axum::http::StatusCode, String)>,
) -> (axum::http::StatusCode, Json<Value>) {
    (status, Json(json!({ "error": code })))
}

async fn start_token_server(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let (base, task) = crate::test_util::serve(app).await;
    (format!("{base}/token"), task)
}

fn auth_with_token_url(token_url: &str) -> OAuthCredential {
    let mut endpoints = OAuthProvider::Google.mail_endpoints();
    endpoints.token_url = token_url.to_string();
    google_app().keyed_for("test@example.com", KeychainDomain::Mail, endpoints, None)
}

// Deliberately does not exercise the accepting path: that would rekey
// and touch the OS keychain, which isn't available in a sandboxed test
// environment. The rejection path never reaches the keychain.
#[test]
fn accept_identity_rejects_a_different_already_known_account() {
    let auth = gmail_credential("work@example.com");
    assert!(auth.accept_identity("personal@example.com").is_err());
    assert_eq!(auth.key(), "work@example.com");
}

#[test]
fn accept_identity_is_a_no_op_when_the_identity_already_matches() {
    let auth = gmail_credential("work@example.com");
    assert!(auth.accept_identity("work@example.com").is_ok());
}

#[test]
fn rekey_case_variant_updates_only_matching_case_variants() {
    let auth = OAuthCredential::in_memory_microsoft_for_test(
        "http://127.0.0.1/token",
        Tokens {
            access_token: "token".into(),
            refresh_token: None,
            expires_at: u64::MAX,
        },
    );
    assert_eq!(auth.key(), "test@example.com");
    assert!(auth.rekey_case_variant("other@example.com").is_ok());
    assert_eq!(auth.key(), "test@example.com");
    assert!(auth.rekey_case_variant("Test@Example.com").is_ok());
    assert_eq!(auth.key(), "Test@Example.com");
}

#[test]
fn authorization_request_uses_pkce_scopes_and_google_consent_parameters() {
    let auth = gmail_credential("work@example.com");
    let redirect = RedirectUrl::new("http://127.0.0.1:43210/oauth/callback".into()).unwrap();
    let (url, state, verifier) = authorization_request(
        &auth.oauth_client,
        auth.provider,
        &auth.endpoints.scopes,
        redirect,
    );
    let query = url.query_pairs().collect::<HashMap<_, _>>();

    assert_eq!(query.get("response_type").map(|v| v.as_ref()), Some("code"));
    assert_eq!(
        query.get("client_id").map(|v| v.as_ref()),
        Some("test-client-id")
    );
    assert_eq!(
        query.get("state").map(|v| v.as_ref()),
        Some(state.secret().as_str())
    );
    assert_eq!(
        query.get("code_challenge_method").map(|v| v.as_ref()),
        Some("S256")
    );
    assert!(!query.get("code_challenge").unwrap().is_empty());
    assert_eq!(
        query.get("access_type").map(|v| v.as_ref()),
        Some("offline")
    );
    assert_eq!(query.get("prompt").map(|v| v.as_ref()), Some("consent"));
    assert_eq!(
        query.get("scope").map(|v| v.as_ref()),
        Some("openid email https://www.googleapis.com/auth/gmail.modify")
    );
    assert!(verifier.secret().len() >= 43);
}

#[test]
fn callback_requires_matching_state_and_an_authorization_code() {
    let expected = CsrfToken::new("expected-state".into());
    let google = OAuthProvider::Google;
    assert_eq!(
        callback_code(
            "/oauth/callback?state=expected-state&code=abc",
            &expected,
            google
        )
        .unwrap(),
        "abc"
    );
    assert!(
        callback_code("/oauth/callback?state=wrong&code=abc", &expected, google)
            .unwrap_err()
            .contains("state did not match")
    );
    assert!(callback_code(
        "/oauth/callback?state=expected-state&error=access_denied",
        &expected,
        google
    )
    .unwrap_err()
    .contains("access_denied"));
    assert!(
        callback_code("/oauth/callback?state=expected-state", &expected, google)
            .unwrap_err()
            .contains("did not contain a code")
    );
}

#[tokio::test]
async fn oauth2_exchanges_code_with_pkce_redirect_and_parses_tokens() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/token", post(capture_token_request))
        .with_state(requests.clone());
    let (token_url, server) = start_token_server(app).await;
    let auth = auth_with_token_url(&token_url);
    let redirect = RedirectUrl::new("http://127.0.0.1:43210/oauth/callback".into()).unwrap();

    let tokens = auth
        .exchange_code(
            "authorization-code",
            PkceCodeVerifier::new("test-verifier-value".into()),
            redirect,
        )
        .await
        .unwrap();

    let requests = requests.lock().unwrap();
    let request = &requests[0];
    assert_eq!(
        request.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(
        request.get("code").map(String::as_str),
        Some("authorization-code")
    );
    assert_eq!(
        request.get("code_verifier").map(String::as_str),
        Some("test-verifier-value")
    );
    assert_eq!(
        request.get("redirect_uri").map(String::as_str),
        Some("http://127.0.0.1:43210/oauth/callback")
    );
    assert_eq!(
        request.get("client_id").map(String::as_str),
        Some("test-client-id")
    );
    assert_eq!(tokens.access_token, "exchanged-access");
    assert_eq!(tokens.refresh_token.as_deref(), Some("exchanged-refresh"));
    assert!(tokens.expires_at > unix_seconds());
    server.abort();
}

#[tokio::test]
async fn refresh_errors_preserve_reauthentication_vs_transient_classification() {
    for (status, error, expects_reauth) in [
        (axum::http::StatusCode::BAD_REQUEST, "invalid_grant", true),
        (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
            false,
        ),
    ] {
        let app = Router::new()
            .route("/token", post(error_token_response))
            .with_state((status, error.to_string()));
        let (token_url, server) = start_token_server(app).await;
        let auth = OAuthCredential::in_memory_for_test(
            &token_url,
            Tokens {
                access_token: "expired-access".into(),
                refresh_token: Some("refresh-secret".into()),
                expires_at: 0,
            },
        );

        let result = auth.access_token().await;
        if expects_reauth {
            assert!(
                matches!(result, Err(AccessTokenError::ReauthenticationRequired(_))),
                "unexpected refresh classification: {result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(AccessTokenError::Transient(_))),
                "unexpected refresh classification: {result:?}"
            );
        }
        server.abort();
    }
}

#[tokio::test]
async fn oauth_client_times_out_a_stalled_request() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (_stream, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
    });
    let client = build_http_client(Duration::from_secs(1), Duration::from_millis(25)).unwrap();

    let error = client
        .get(format!("http://{address}"))
        .send()
        .await
        .unwrap_err();

    assert!(error.is_timeout(), "unexpected request error: {error}");
    server.abort();
}

#[test]
fn expiring_a_rejected_access_token_spares_its_replacement() {
    let auth = OAuthCredential::in_memory_for_test(
        GOOGLE_TOKEN_URL,
        Tokens {
            access_token: "current".into(),
            refresh_token: Some("refresh".into()),
            expires_at: u64::MAX,
        },
    );

    auth.expire_access_token("already-replaced");
    assert_eq!(auth.load().unwrap().expires_at, u64::MAX);

    auth.expire_access_token("current");
    assert_eq!(auth.load().unwrap().expires_at, 0);
    assert_eq!(auth.load().unwrap().access_token, "current");
}

#[test]
fn only_permanent_grant_or_client_errors_require_reauthentication() {
    for err_type in [
        oauth2::basic::BasicErrorResponseType::InvalidGrant,
        oauth2::basic::BasicErrorResponseType::InvalidClient,
        oauth2::basic::BasicErrorResponseType::UnauthorizedClient,
    ] {
        let permanent = oauth2::RequestTokenError::<std::io::Error, _>::ServerResponse(
            BasicErrorResponse::new(err_type, Some("rejected".to_string()), None),
        );
        assert!(matches!(
            map_refresh_error(permanent, OAuthProvider::Google),
            AccessTokenError::ReauthenticationRequired(_)
        ));
    }

    let temporary =
        oauth2::RequestTokenError::<std::io::Error, _>::ServerResponse(BasicErrorResponse::new(
            oauth2::basic::BasicErrorResponseType::Extension("temporarily_unavailable".to_string()),
            None,
            None,
        ));
    assert!(matches!(
        map_refresh_error(temporary, OAuthProvider::Google),
        AccessTokenError::Transient(_)
    ));
}

#[test]
fn calendar_authorization_can_create_events_and_is_separate_from_mail() {
    let app = google_app();
    let mail = app.mail_credential("work@example.com");
    let calendar = app.calendar_account("work@example.com");

    assert_eq!(mail.domain, KeychainDomain::Mail);
    assert_eq!(keychain::service_name(mail.domain), "app.threestrands.mail");
    assert!(mail.endpoints.scopes.contains("gmail.modify"));
    assert_eq!(calendar.domain, KeychainDomain::Calendar);
    assert_eq!(
        keychain::service_name(calendar.domain),
        "app.threestrands.calendar"
    );
    assert!(calendar.endpoints.scopes.contains("calendar.readonly"));
    assert!(calendar.endpoints.scopes.contains("calendar.events"));
    assert!(!calendar.endpoints.scopes.contains("gmail."));
}

// `.available()`/`.authorize()`/`.disconnect()` touch the OS keychain or
// network and aren't exercised here for the same reason
// `accept_identity_rejects_a_different_already_known_account` isn't —
// see its comment. `.key()` and `.provider()` are pure, so they cover
// that `AccountAuth` actually dispatches to its wrapped credential
// rather than, say, always returning a fresh unkeyed one.
#[test]
fn account_auth_key_and_provider_delegate_to_the_wrapped_credential() {
    let auth = config()
        .mail_account(MailProviderKind::Gmail, "work@example.com")
        .unwrap();
    assert_eq!(auth.key(), "work@example.com");
    assert_eq!(auth.mail_provider(), MailProviderKind::Gmail);
    // Gmail ignores the handle but the signature now requires one.
    let database = std::sync::Arc::new(crate::db::Database::open_memory());
    assert!(
        auth.provider(&database)
            .unwrap()
            .capabilities()
            .server_search
    );
}

#[test]
fn a_pending_mail_account_signs_in_through_its_providers_mail_flow() {
    let auth = config()
        .pending_mail_account(MailProviderKind::Gmail)
        .unwrap();
    assert_eq!(auth.key(), PENDING_KEY);
    let AccountAuth::Gmail(credential) = &auth else {
        panic!("expected a Gmail account");
    };
    assert_eq!(credential.domain, KeychainDomain::Mail);
    assert_eq!(credential.endpoints.scopes, GMAIL_SCOPES);
}

#[test]
fn an_imap_account_is_representable_without_an_oauth_credential() {
    let auth = config()
        .mail_account(MailProviderKind::Imap, "person@example.com")
        .unwrap();
    assert_eq!(auth.mail_provider(), MailProviderKind::Imap);
    assert_eq!(auth.key(), "person@example.com");
    // It has no OAuth credential, and asking for one is a clear error
    // rather than a panic — the interactive browser flow is not its path.
    assert!(auth.credential().is_none());
    assert!(auth.require_oauth_credential().is_err());
    assert!(matches!(auth, AccountAuth::Imap(_)));
}

#[test]
fn a_gmail_account_still_exposes_its_oauth_credential_unchanged() {
    let auth = config()
        .mail_account(MailProviderKind::Gmail, "work@example.com")
        .unwrap();
    // Gmail's credential() is byte-for-byte the same handle as before,
    // now simply wrapped in Some.
    let credential = auth.credential().expect("Gmail always has a credential");
    assert_eq!(credential.key(), "work@example.com");
    assert_eq!(credential.domain, KeychainDomain::Mail);
    assert!(auth.require_oauth_credential().is_ok());
}

#[test]
fn an_imap_provider_has_no_oauth_app() {
    // IMAP never reaches the OAuth app resolution; asking for one is a
    // clear error, not a silent Gmail fallback.
    let config = AuthConfig::default();
    assert!(config
        .mail_account(MailProviderKind::Imap, "person@example.com")
        .is_ok());
}

#[test]
fn an_unconfigured_provider_cannot_connect_accounts() {
    let config = AuthConfig::default();
    let error = config
        .mail_account(MailProviderKind::Gmail, "work@example.com")
        .err()
        .unwrap();
    assert!(error.contains("Google OAuth is not configured"), "{error}");
    assert!(config.gmail_app_for(None).is_err());
    assert!(config.calendar_app_for(None).is_err());
}

#[test]
fn bundled_calendar_client_cannot_be_used_for_gmail() {
    let bundled = OAuthApp::google_with_credentials(
        "calendar-only.apps.googleusercontent.com".into(),
        "calendar-only-secret".into(),
    )
    .unwrap();
    let config = AuthConfig::with_clients_for_test(Some(bundled), None, Vec::new());

    assert!(config.has_bundled_calendar());
    assert!(config.has_calendar_oauth());
    assert!(!config.has_gmail_oauth());
    assert!(config.calendar_app_for(None).is_ok());
    assert_eq!(
        config.calendar_app_for(None).unwrap().client_id(),
        "calendar-only.apps.googleusercontent.com"
    );
    assert!(config.gmail_app_for(None).is_err());
    assert!(config
        .gmail_app_for(Some("calendar-only.apps.googleusercontent.com"))
        .is_err());
}

#[test]
fn detects_public_gmail_addresses_and_default_calendar_client_ids() {
    for address in [
        "user@gmail.com",
        "User@GMAIL.COM",
        "  user@googlemail.com  ",
        "first.last+tag@GoogleMail.Com",
    ] {
        assert!(
            is_public_gmail_address(address),
            "expected public: {address}"
        );
    }
    for address in [
        "user@openarc.net",
        "gmail.com@example.com",
        "user@gmail.com.example.com",
        "user@sub.gmail.com",
        "@gmail.com",
        "user@@gmail.com",
        "not-an-email",
        "",
    ] {
        assert!(
            !is_public_gmail_address(address),
            "expected non-public: {address}"
        );
    }

    let bundled = OAuthApp::google_with_credentials(
        "bundled-cal.apps.googleusercontent.com".into(),
        "bundled-secret".into(),
    )
    .unwrap();
    let env_app = OAuthApp::google_with_credentials(
        "env-cal.apps.googleusercontent.com".into(),
        "env-secret".into(),
    )
    .unwrap();
    let imported = OAuthApp::google_with_credentials(
        "org-cal.apps.googleusercontent.com".into(),
        "org-secret".into(),
    )
    .unwrap();
    let config = AuthConfig::with_clients_for_test(Some(bundled), Some(env_app), vec![imported]);

    assert!(config.is_default_calendar_client_id("bundled-cal.apps.googleusercontent.com"));
    assert!(config.is_default_calendar_client_id("env-cal.apps.googleusercontent.com"));
    assert!(!config.is_default_calendar_client_id("org-cal.apps.googleusercontent.com"));
    assert!(!config.is_default_calendar_client_id("unknown.apps.googleusercontent.com"));
}

#[test]
fn scoped_keychain_accounts_isolate_imported_clients_from_legacy_keys() {
    assert_eq!(
        scoped_keychain_account("alice@acme.test", None),
        "alice@acme.test"
    );
    assert_eq!(
        scoped_keychain_account("alice@acme.test", Some("client-a")),
        "alice@acme.test|client-a"
    );
    assert_eq!(
        scoped_keychain_account("alice@acme.test", Some("client-b")),
        "alice@acme.test|client-b"
    );
}

#[test]
fn revocation_decision_protects_shared_and_uncertain_grants_but_revokes_distinct_projects() {
    assert!(should_revoke_google_grant(Some("client-a"), None, false));
    assert!(!should_revoke_google_grant(
        Some("client-a"),
        Some("client-a"),
        true
    ));
    assert!(!should_revoke_google_grant(None, Some("client-a"), true));
    assert!(!should_revoke_google_grant(Some("client-a"), None, true));
    assert!(should_revoke_google_grant(
        Some("client-a"),
        Some("client-b"),
        true
    ));
}

#[tokio::test]
async fn two_imported_clients_refresh_tokens_with_their_own_credentials() {
    let requests_a = Arc::new(Mutex::new(Vec::new()));
    let requests_b = Arc::new(Mutex::new(Vec::new()));
    let (token_url_a, server_a) = start_token_server(
        Router::new()
            .route("/token", post(capture_token_request))
            .with_state(requests_a.clone()),
    )
    .await;
    let (token_url_b, server_b) = start_token_server(
        Router::new()
            .route("/token", post(capture_token_request))
            .with_state(requests_b.clone()),
    )
    .await;

    let app_a = OAuthApp::google_with_credentials("client-a".into(), "secret-a".into()).unwrap();
    let app_b = OAuthApp::google_with_credentials("client-b".into(), "secret-b".into()).unwrap();
    let config = AuthConfig::with_clients_for_test(None, None, vec![app_a, app_b]);

    let mut ep_a = OAuthProvider::Google.mail_endpoints();
    ep_a.token_url = token_url_a;
    let cred_a = config.gmail_app_for(Some("client-a")).unwrap().keyed_for(
        "alice@a.test",
        KeychainDomain::Mail,
        ep_a,
        Some("client-a".into()),
    );
    *cred_a.token_cache.lock().unwrap() = Some(Tokens {
        access_token: "old-a".into(),
        refresh_token: Some("refresh-a".into()),
        expires_at: 0,
    });

    let mut ep_b = OAuthProvider::Google.mail_endpoints();
    ep_b.token_url = token_url_b;
    let cred_b = config.gmail_app_for(Some("client-b")).unwrap().keyed_for(
        "bob@b.test",
        KeychainDomain::Mail,
        ep_b,
        Some("client-b".into()),
    );
    *cred_b.token_cache.lock().unwrap() = Some(Tokens {
        access_token: "old-b".into(),
        refresh_token: Some("refresh-b".into()),
        expires_at: 0,
    });

    // Token refresh reaches the right endpoint with the right client_id & secret.
    let _ = cred_a
        .oauth_client
        .exchange_refresh_token(&RefreshToken::new("refresh-a".into()))
        .request_async(&OAuthHttp(cred_a.client.clone()))
        .await
        .unwrap();
    let _ = cred_b
        .oauth_client
        .exchange_refresh_token(&RefreshToken::new("refresh-b".into()))
        .request_async(&OAuthHttp(cred_b.client.clone()))
        .await
        .unwrap();

    let captured_a = requests_a.lock().unwrap();
    let captured_b = requests_b.lock().unwrap();
    assert_eq!(
        captured_a[0].get("client_id").map(String::as_str),
        Some("client-a")
    );
    assert_eq!(
        captured_a[0].get("client_secret").map(String::as_str),
        Some("secret-a")
    );
    assert_eq!(
        captured_b[0].get("client_id").map(String::as_str),
        Some("client-b")
    );
    assert_eq!(
        captured_b[0].get("client_secret").map(String::as_str),
        Some("secret-b")
    );

    server_a.abort();
    server_b.abort();
}

#[test]
fn a_stored_credential_is_only_presented_to_the_service_that_minted_it() {
    let tokens = Tokens {
        access_token: "at".into(),
        refresh_token: None,
        expires_at: 1,
    };
    let stored = OAuthProvider::Google.wrap(tokens);
    let decoded = StoredCredential::decode(&stored.encode().unwrap()).unwrap();
    assert_eq!(
        OAuthProvider::Google.unwrap(decoded).unwrap().access_token,
        "at"
    );
}

type RevokeRequests = Arc<Mutex<Vec<HashMap<String, String>>>>;

async fn revoke_response(
    State((requests, status, code)): State<(RevokeRequests, axum::http::StatusCode, String)>,
    Form(form): Form<HashMap<String, String>>,
) -> (axum::http::StatusCode, Json<Value>) {
    requests.lock().unwrap().push(form);
    let body = if code.is_empty() {
        json!({})
    } else {
        json!({ "error": code })
    };
    (status, Json(body))
}

/// A revoke endpoint answering `status`/`code`, plus the form bodies it
/// received.
async fn start_revoke_server(
    status: axum::http::StatusCode,
    code: &str,
) -> (String, RevokeRequests, tokio::task::JoinHandle<()>) {
    let requests = RevokeRequests::default();
    let app = Router::new()
        .route("/revoke", post(revoke_response))
        .with_state((requests.clone(), status, code.to_string()));
    let (token_url, server) = start_token_server(app).await;
    (token_url.replace("/token", "/revoke"), requests, server)
}

/// A credential whose tokens live only in memory, revoking at
/// `revoke_url`, so tests never reach the OS keychain.
fn revocable(
    domain: KeychainDomain,
    revoke_url: &str,
    refresh_token: Option<&str>,
) -> OAuthCredential {
    let mut endpoints = OAuthProvider::Google.mail_endpoints();
    endpoints.revoke_url = Some(revoke_url.to_string());
    let auth = google_app().keyed_for("test@example.com", domain, endpoints, None);
    *auth.token_cache.lock().unwrap() = Some(Tokens {
        access_token: "access-secret".into(),
        refresh_token: refresh_token.map(str::to_owned),
        expires_at: unix_seconds() + 3600,
    });
    auth
}

/// Stands in for the keychain lookup `available()` would otherwise make.
fn with_availability(credential: OAuthCredential, available: bool) -> OAuthCredential {
    *credential.available_cache.lock().unwrap() = Some(available);
    credential
}

#[test]
fn mail_and_calendar_revoke_at_googles_revocation_endpoint() {
    let app = google_app();
    assert_eq!(
        app.mail_credential("work@example.com").endpoints.revoke_url,
        Some(GOOGLE_REVOKE_URL.to_string())
    );
    assert_eq!(
        app.calendar_account("work@example.com")
            .endpoints
            .revoke_url,
        Some(GOOGLE_REVOKE_URL.to_string())
    );
}

#[tokio::test]
async fn revoke_sends_the_refresh_token_so_its_access_tokens_die_with_it() {
    let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;

    revocable(KeychainDomain::Mail, &url, Some("refresh-secret"))
        .revoke()
        .await
        .unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].get("token").map(String::as_str),
        Some("refresh-secret")
    );
    server.abort();
}

#[tokio::test]
async fn revoke_falls_back_to_the_access_token_without_a_refresh_token() {
    let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;

    revocable(KeychainDomain::Mail, &url, None)
        .revoke()
        .await
        .unwrap();

    assert_eq!(
        requests.lock().unwrap()[0].get("token").map(String::as_str),
        Some("access-secret")
    );
    server.abort();
}

#[tokio::test]
async fn revoke_treats_an_already_invalid_token_as_revoked() {
    for code in ["invalid_token", "invalid_grant"] {
        let (url, _, server) = start_revoke_server(axum::http::StatusCode::BAD_REQUEST, code).await;
        assert!(
            revocable(KeychainDomain::Mail, &url, Some("refresh-secret"))
                .revoke()
                .await
                .is_ok(),
            "{code}"
        );
        server.abort();
    }
}

#[tokio::test]
async fn revoke_fails_without_leaking_the_token_when_the_service_cannot_confirm() {
    for (status, code) in [
        (axum::http::StatusCode::SERVICE_UNAVAILABLE, ""),
        (axum::http::StatusCode::BAD_REQUEST, "invalid_request"),
        (axum::http::StatusCode::UNAUTHORIZED, "unauthorized_client"),
    ] {
        let (url, _, server) = start_revoke_server(status, code).await;
        let error = revocable(KeychainDomain::Mail, &url, Some("refresh-secret"))
            .revoke()
            .await
            .unwrap_err();
        assert!(error.contains("sign-out failed"), "{error}");
        assert!(!error.contains("refresh-secret"), "{error}");
        server.abort();
    }
}

#[tokio::test]
async fn revoke_fails_when_the_service_is_unreachable() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}/revoke", listener.local_addr().unwrap());
    drop(listener);

    let error = revocable(KeychainDomain::Mail, &url, Some("refresh-secret"))
        .revoke()
        .await
        .unwrap_err();
    assert!(error.contains("Couldn't reach Google"), "{error}");
    assert!(!error.contains("refresh-secret"), "{error}");
}

#[tokio::test]
async fn the_grant_is_kept_while_the_sibling_connection_is_still_in_use() {
    let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;
    let mail = revocable(KeychainDomain::Mail, &url, Some("mail-refresh"));
    let calendar = revocable(KeychainDomain::Calendar, &url, Some("calendar-refresh"));

    revoke_unless_sibling_in_use(&mail, &with_availability(calendar.clone(), true))
        .await
        .unwrap();
    revoke_unless_sibling_in_use(&calendar, &with_availability(mail.clone(), true))
        .await
        .unwrap();

    assert!(requests.lock().unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn the_grant_is_revoked_when_the_last_connection_here_is_removed() {
    let (url, requests, server) = start_revoke_server(axum::http::StatusCode::OK, "").await;
    let mail = revocable(KeychainDomain::Mail, &url, Some("mail-refresh"));
    let calendar = revocable(KeychainDomain::Calendar, &url, Some("calendar-refresh"));

    revoke_unless_sibling_in_use(&calendar, &with_availability(mail, false))
        .await
        .unwrap();

    assert_eq!(
        requests.lock().unwrap()[0].get("token").map(String::as_str),
        Some("calendar-refresh")
    );
    server.abort();
}

#[tokio::test]
async fn a_public_client_omits_the_client_secret_from_token_requests() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/token", post(capture_token_request))
        .with_state(requests.clone());
    let (token_url, server) = start_token_server(app).await;
    let mut endpoints = OAuthProvider::Google.mail_endpoints();
    endpoints.token_url = token_url;
    let public = OAuthApp {
        client_secret: None,
        ..google_app()
    }
    .keyed_for("test@example.com", KeychainDomain::Mail, endpoints, None);
    let redirect = RedirectUrl::new("http://127.0.0.1:43210/oauth/callback".into()).unwrap();

    public
        .exchange_code(
            "authorization-code",
            PkceCodeVerifier::new("test-verifier-value".into()),
            redirect,
        )
        .await
        .unwrap();

    let requests = requests.lock().unwrap();
    assert_eq!(
        requests[0].get("client_id").map(String::as_str),
        Some("test-client-id")
    );
    assert!(!requests[0].contains_key("client_secret"));
    server.abort();
}

// --- Microsoft Entra ---

const MS_CLIENT_ID: &str = "test-microsoft-client-id";
const ID_TOKEN_NOW: u64 = 1_700_000_000;

fn microsoft_app() -> OAuthApp {
    OAuthApp::microsoft_for_test(MS_CLIENT_ID)
}

fn microsoft_credential(key: &str, tenant: Option<&str>) -> OAuthCredential {
    let endpoints = OAuthProvider::Microsoft
        .mail_endpoints_for_tenant(tenant)
        .unwrap();
    microsoft_app().keyed_for(
        key,
        KeychainDomain::Mail,
        endpoints,
        Some(MS_CLIENT_ID.to_string()),
    )
}

/// Builds an unsigned JWT-shaped id_token. Signature *content* is ignored
/// by the parser (trust comes from the TLS token response), so any
/// non-empty segment stands in for it.
fn make_id_token(claims: Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    format!("{header}.{payload}.signature")
}

fn id_token_with(extra: Value) -> String {
    let mut claims = json!({ "aud": MS_CLIENT_ID, "exp": ID_TOKEN_NOW + 3600 });
    claims
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default().into_iter());
    make_id_token(claims)
}

#[test]
fn microsoft_authorization_request_uses_pkce_entra_scopes_and_select_account() {
    let auth = microsoft_credential("work@example.com", Some("contoso.onmicrosoft.com"));
    assert_eq!(auth.provider, OAuthProvider::Microsoft);
    assert_eq!(auth.endpoints.revoke_url, None);
    assert_eq!(
        auth.endpoints.auth_url,
        "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/authorize"
    );
    assert_eq!(
        auth.endpoints.token_url,
        "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/token"
    );

    let redirect = RedirectUrl::new("http://localhost:43210/oauth/callback".into()).unwrap();
    let (url, state, verifier) = authorization_request(
        &auth.oauth_client,
        auth.provider,
        &auth.endpoints.scopes,
        redirect,
    );
    let query = url.query_pairs().collect::<HashMap<_, _>>();
    assert_eq!(query.get("response_type").map(|v| v.as_ref()), Some("code"));
    assert_eq!(
        query.get("client_id").map(|v| v.as_ref()),
        Some(MS_CLIENT_ID)
    );
    assert_eq!(
        query.get("state").map(|v| v.as_ref()),
        Some(state.secret().as_str())
    );
    assert_eq!(
        query.get("code_challenge_method").map(|v| v.as_ref()),
        Some("S256")
    );
    assert!(!query.get("code_challenge").unwrap().is_empty());
    assert_eq!(
        query.get("prompt").map(|v| v.as_ref()),
        Some("select_account")
    );
    assert!(
        query.get("access_type").is_none(),
        "Entra must not receive Google's access_type"
    );
    assert_eq!(
        query.get("scope").map(|v| v.as_ref()),
        Some("openid email profile offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send")
    );
    assert!(verifier.secret().len() >= 43);
}

#[test]
fn microsoft_id_token_email_precedence_and_normalization() {
    // preferred_username wins over email/upn; value is trimmed+lowercased.
    let token = id_token_with(json!({
        "preferred_username": "  User@Example.COM ",
        "email": "other@example.com",
        "upn": "upn@example.com",
    }));
    assert_eq!(
        microsoft_email_from_id_token(&token, MS_CLIENT_ID, ID_TOKEN_NOW).unwrap(),
        "user@example.com"
    );
    // email next when preferred_username is absent…
    let token = id_token_with(json!({ "email": "Mail@Example.com", "upn": "upn@example.com" }));
    assert_eq!(
        microsoft_email_from_id_token(&token, MS_CLIENT_ID, ID_TOKEN_NOW).unwrap(),
        "mail@example.com"
    );
    // …then upn.
    let token = id_token_with(json!({ "upn": "UPN@Example.com" }));
    assert_eq!(
        microsoft_email_from_id_token(&token, MS_CLIENT_ID, ID_TOKEN_NOW).unwrap(),
        "upn@example.com"
    );
    // An audience array containing this client also matches.
    let token = make_id_token(json!({
        "aud": ["someone-else", MS_CLIENT_ID],
        "exp": ID_TOKEN_NOW + 3600,
        "preferred_username": "array@example.com",
    }));
    assert_eq!(
        microsoft_email_from_id_token(&token, MS_CLIENT_ID, ID_TOKEN_NOW).unwrap(),
        "array@example.com"
    );
}

#[test]
fn microsoft_id_token_refuses_malformed_wrong_audience_and_expired() {
    let email = |token: &str| microsoft_email_from_id_token(token, MS_CLIENT_ID, ID_TOKEN_NOW);
    // Malformed shapes — refused, never panics.
    for bad in ["", "not-a-jwt", "a.b", "a.b.c.d", ".b.c", "a..c", "a.b."] {
        assert!(email(bad).is_err(), "expected refusal: {bad:?}");
    }
    let not_json = format!("h.{}.s", URL_SAFE_NO_PAD.encode("hello"));
    assert!(email(&not_json).is_err());
    let bad_b64 = format!("h.{}!.s", URL_SAFE_NO_PAD.encode("{}"));
    assert!(email(&bad_b64).is_err());
    // Oversize tokens are refused before decoding.
    let oversize = format!("h.{}.s", "a".repeat(MAX_ID_TOKEN_BYTES));
    assert!(email(&oversize).unwrap_err().contains("size limit"));

    // Wrong audience.
    let wrong_aud = make_id_token(json!({
        "aud": "another-client",
        "exp": ID_TOKEN_NOW + 3600,
        "preferred_username": "user@example.com",
    }));
    assert!(email(&wrong_aud).unwrap_err().contains("audience"));
    // Missing audience.
    let no_aud = make_id_token(json!({
        "exp": ID_TOKEN_NOW + 3600,
        "preferred_username": "user@example.com",
    }));
    assert!(email(&no_aud).is_err());
    // Expired well beyond the clock-skew allowance.
    let expired = make_id_token(json!({
        "aud": MS_CLIENT_ID,
        "exp": ID_TOKEN_NOW - 3600,
        "preferred_username": "user@example.com",
    }));
    assert!(email(&expired).unwrap_err().contains("expired"));
    // Within the allowance passes.
    let skewed = make_id_token(json!({
        "aud": MS_CLIENT_ID,
        "exp": ID_TOKEN_NOW - 60,
        "preferred_username": "user@example.com",
    }));
    assert_eq!(email(&skewed).unwrap(), "user@example.com");
    // Missing exp.
    let no_exp = make_id_token(json!({
        "aud": MS_CLIENT_ID,
        "preferred_username": "user@example.com",
    }));
    assert!(email(&no_exp).is_err());
    // No email-shaped claim at all.
    let no_email = id_token_with(json!({}));
    assert!(email(&no_email).unwrap_err().contains("email"));
}

#[test]
fn microsoft_reconnect_refuses_a_different_id_token_identity() {
    let auth = microsoft_credential("work@example.com", None);
    let token = id_token_with(json!({ "preferred_username": "other@example.com" }));
    let email = microsoft_email_from_id_token(&token, MS_CLIENT_ID, ID_TOKEN_NOW).unwrap();
    assert!(auth.accept_identity(&email).is_err());
    assert_eq!(auth.key(), "work@example.com");
    // The matching identity is accepted (no-op path).
    assert!(auth.accept_identity("work@example.com").is_ok());
}

#[test]
fn microsoft_tenant_validation_rejects_injection() {
    for bad in [
        "",
        "   ",
        "../evil",
        "a/b",
        "a?query",
        "a#frag",
        "a b",
        "a\tb",
        "-leading",
        "trailing-",
        ".leading",
        "trailing.",
        "double..dot",
        "under_score",
        "percent%2f",
        "colon:443",
        "at@host",
    ] {
        assert!(
            validate_microsoft_tenant_id(bad).is_err(),
            "expected refusal: {bad:?}"
        );
        assert!(
            OAuthApp::microsoft_with_credentials(MS_CLIENT_ID.into(), bad).is_err(),
            "constructor must refuse: {bad:?}"
        );
        assert!(
            OAuthProvider::Microsoft
                .mail_endpoints_for_tenant(Some(bad))
                .is_err(),
            "endpoints must refuse: {bad:?}"
        );
    }
    for good in [
        "common",
        "consumers",
        "organizations",
        "contoso.onmicrosoft.com",
    ] {
        assert_eq!(validate_microsoft_tenant_id(good).unwrap(), good);
    }
    // Surrounding whitespace is trimmed, then validated.
    assert_eq!(
        validate_microsoft_tenant_id("  common  ").unwrap(),
        "common"
    );
}

#[test]
fn microsoft_calendar_endpoints_use_graph_scopes_and_validate_tenant() {
    let endpoints = microsoft_calendar_endpoints("contoso.onmicrosoft.com").unwrap();
    assert_eq!(
        endpoints.auth_url,
        "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/authorize"
    );
    assert_eq!(
        endpoints.token_url,
        "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/token"
    );
    assert_eq!(endpoints.scopes, MICROSOFT_CALENDAR_SCOPES);
    assert!(endpoints
        .scopes
        .contains("https://graph.microsoft.com/Calendars.ReadWrite"));
    assert_eq!(endpoints.revoke_url, None);
    assert_eq!(endpoints.profile_url, "");

    for bad in ["", "   ", "../evil", "a/b", "a?query", "under_score"] {
        assert!(
            microsoft_calendar_endpoints(bad).is_err(),
            "expected refusal: {bad:?}"
        );
        assert!(
            OAuthProvider::Microsoft
                .calendar_endpoints_for_tenant(Some(bad))
                .is_err(),
            "endpoints must refuse: {bad:?}"
        );
    }

    // The infallible default uses the standing `"common"` tenant, and
    // Google ignores any tenant.
    let default = OAuthProvider::Microsoft.calendar_endpoints();
    assert_eq!(default.scopes, MICROSOFT_CALENDAR_SCOPES);
    assert_eq!(
        default.auth_url,
        "https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
    );
    assert_eq!(default.revoke_url, None);
    let google = OAuthProvider::Google
        .calendar_endpoints_for_tenant(Some("contoso.onmicrosoft.com"))
        .unwrap();
    assert_eq!(google.scopes, GOOGLE_CALENDAR_SCOPES);
}

#[test]
fn calendar_oauth_availability_matrix_splits_google_and_microsoft() {
    // Neither configured.
    let neither = AuthConfig::default();
    assert!(!neither.has_google_calendar_oauth());
    assert!(!neither.has_microsoft_calendar_oauth());
    assert!(!neither.has_calendar_oauth());
    assert!(!neither.is_default_microsoft_client_id(MS_CLIENT_ID));

    // Google only.
    let google_only = AuthConfig::google_for_test();
    assert!(google_only.has_google_calendar_oauth());
    assert!(!google_only.has_microsoft_calendar_oauth());
    assert!(google_only.has_calendar_oauth());
    assert!(!google_only.is_default_microsoft_client_id(MS_CLIENT_ID));

    // Microsoft only (the bundled Entra client serves calendar too).
    let microsoft_only = AuthConfig::microsoft_for_test();
    assert!(!microsoft_only.has_google_calendar_oauth());
    assert!(microsoft_only.has_microsoft_calendar_oauth());
    assert!(microsoft_only.has_calendar_oauth());
    assert!(microsoft_only.is_default_microsoft_client_id(MS_CLIENT_ID));
    assert!(!microsoft_only.is_default_microsoft_client_id("org-client"));

    // Both: an imported Google client plus an imported Microsoft client.
    let both = AuthConfig::default();
    both.register_imported_client_in_memory_for_test(
        "org-google.apps.googleusercontent.com".into(),
        "secret".into(),
    )
    .unwrap();
    both.register_microsoft_client("org-client".into(), "contoso.onmicrosoft.com")
        .unwrap();
    assert!(both.has_google_calendar_oauth());
    assert!(both.has_microsoft_calendar_oauth());
    assert!(both.has_calendar_oauth());
    assert!(!both.is_default_microsoft_client_id("org-client"));
}

#[test]
fn microsoft_mail_and_calendar_credentials_use_independent_keychain_domains() {
    let config = AuthConfig::microsoft_for_test();
    let email = "person@contoso.test";

    let mail = config
        .microsoft_mail_account_with_client(email, None)
        .unwrap();
    assert_eq!(mail.provider, OAuthProvider::Microsoft);
    assert_eq!(mail.domain, KeychainDomain::Mail);
    assert_eq!(mail.endpoints.scopes, MICROSOFT_SCOPES);

    let calendar = config
        .microsoft_calendar_account_with_client(email, None)
        .unwrap();
    assert_eq!(calendar.provider, OAuthProvider::Microsoft);
    assert_eq!(calendar.domain, KeychainDomain::Calendar);
    assert_eq!(calendar.endpoints.scopes, MICROSOFT_CALENDAR_SCOPES);
    assert_eq!(calendar.endpoints.revoke_url, None);
    assert_eq!(calendar.key(), email);

    let pending = config
        .pending_microsoft_calendar_account_with_client(None)
        .unwrap();
    assert_eq!(pending.domain, KeychainDomain::Calendar);
    assert_eq!(pending.key(), PENDING_KEY);

    // An imported org client's calendar credential keeps its tenant.
    let config = AuthConfig::default();
    config
        .register_microsoft_client("org-client".into(), "contoso.onmicrosoft.com")
        .unwrap();
    let org_calendar = config
        .microsoft_calendar_account_with_client(email, Some("org-client"))
        .unwrap();
    assert_eq!(
        org_calendar.endpoints.auth_url,
        "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/authorize"
    );
    assert!(config
        .microsoft_calendar_account_with_client(email, Some("unknown-client"))
        .is_err());
}

async fn microsoft_token_capture(
    State((requests, id_token)): State<(CapturedForms, String)>,
    Form(form): Form<HashMap<String, String>>,
) -> Json<Value> {
    requests.lock().unwrap().push(form);
    Json(json!({
        "access_token": "ms-access",
        "refresh_token": "ms-refresh",
        "token_type": "Bearer",
        "expires_in": 3600,
        "id_token": id_token,
    }))
}

async fn fixed_token_response(State(body): State<Value>) -> Json<Value> {
    Json(body)
}

/// A Microsoft credential whose token endpoint is the stub at `token_url`,
/// storing tokens only in memory.
fn microsoft_stub_credential(token_url: &str, tokens: Tokens) -> OAuthCredential {
    let mut endpoints = OAuthProvider::Microsoft
        .mail_endpoints_for_tenant(None)
        .unwrap();
    endpoints.token_url = token_url.to_string();
    let auth = microsoft_app().keyed_for(
        "test@example.com",
        KeychainDomain::Mail,
        endpoints,
        Some(MS_CLIENT_ID.to_string()),
    );
    *auth.token_cache.lock().unwrap() = Some(tokens);
    *auth.available_cache.lock().unwrap() = Some(true);
    auth
}

#[tokio::test]
async fn microsoft_code_exchange_sends_pkce_and_extracts_id_token_email() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    // The stub's id_token must be valid at real "now" (the exchange reads
    // the system clock), so build it around unix_seconds().
    let id_token = make_id_token(json!({
        "aud": MS_CLIENT_ID,
        "exp": unix_seconds() + 3600,
        "preferred_username": "User@Example.COM",
        "email": "ignored@example.com",
    }));
    let app = Router::new()
        .route("/token", post(microsoft_token_capture))
        .with_state((requests.clone(), id_token));
    let (token_url, server) = start_token_server(app).await;
    let auth = microsoft_stub_credential(
        &token_url,
        Tokens {
            access_token: "stale".into(),
            refresh_token: None,
            expires_at: 0,
        },
    );
    let redirect = RedirectUrl::new("http://localhost:43210/oauth/callback".into()).unwrap();
    let verifier = PkceCodeVerifier::new("test-verifier-value".into());

    let (tokens, email) = auth
        .exchange_code_microsoft("authorization-code", &verifier, &redirect)
        .await
        .unwrap();

    assert_eq!(email, "user@example.com");
    assert_eq!(tokens.access_token, "ms-access");
    assert_eq!(tokens.refresh_token.as_deref(), Some("ms-refresh"));
    assert!(tokens.expires_at > unix_seconds());
    let requests = requests.lock().unwrap();
    let request = &requests[0];
    assert_eq!(
        request.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(
        request.get("code").map(String::as_str),
        Some("authorization-code")
    );
    assert_eq!(
        request.get("code_verifier").map(String::as_str),
        Some("test-verifier-value")
    );
    assert_eq!(
        request.get("redirect_uri").map(String::as_str),
        Some("http://localhost:43210/oauth/callback")
    );
    assert_eq!(
        request.get("client_id").map(String::as_str),
        Some(MS_CLIENT_ID)
    );
    assert_eq!(
        request.get("scope").map(String::as_str),
        Some(MICROSOFT_SCOPES)
    );
    assert!(!request.contains_key("client_secret"));
    server.abort();
}

#[tokio::test]
async fn microsoft_refresh_rotates_and_keeps_an_unrotated_refresh_token() {
    // Rotation: the endpoint issues a new refresh token, and the request
    // explicitly includes the Outlook resource scopes.
    let requests = Arc::new(Mutex::new(Vec::new()));
    let id_token = make_id_token(json!({
        "aud": MS_CLIENT_ID,
        "exp": unix_seconds() + 3600,
        "preferred_username": "test@example.com",
    }));
    let app = Router::new()
        .route("/token", post(microsoft_token_capture))
        .with_state((requests.clone(), id_token));
    let (token_url, server) = start_token_server(app).await;
    let auth = microsoft_stub_credential(
        &token_url,
        Tokens {
            access_token: "old-access".into(),
            refresh_token: Some("old-refresh".into()),
            expires_at: 0,
        },
    );
    assert_eq!(auth.access_token().await.unwrap(), "ms-access");
    let stored = auth.load().unwrap();
    assert_eq!(stored.access_token, "ms-access");
    assert_eq!(stored.refresh_token.as_deref(), Some("ms-refresh"));
    let captured = requests.lock().unwrap();
    assert_eq!(
        captured[0].get("grant_type").map(String::as_str),
        Some("refresh_token")
    );
    let scope = captured[0]
        .get("scope")
        .map(String::as_str)
        .unwrap_or_default();
    assert!(
        scope.contains("https://outlook.office.com/IMAP.AccessAsUser.All"),
        "expected IMAP scope in refresh request, got: {scope}"
    );
    assert!(
        scope.contains("https://outlook.office.com/SMTP.Send"),
        "expected SMTP scope in refresh request, got: {scope}"
    );
    server.abort();

    // No replacement issued: the stored refresh token is kept.
    let app = Router::new()
        .route("/token", post(fixed_token_response))
        .with_state(json!({
            "access_token": "kept-access",
            "token_type": "Bearer",
            "expires_in": 3600,
        }));
    let (token_url, server) = start_token_server(app).await;
    let auth = microsoft_stub_credential(
        &token_url,
        Tokens {
            access_token: "old-access".into(),
            refresh_token: Some("kept-refresh".into()),
            expires_at: 0,
        },
    );
    assert_eq!(auth.access_token().await.unwrap(), "kept-access");
    assert_eq!(
        auth.load().unwrap().refresh_token.as_deref(),
        Some("kept-refresh")
    );
    server.abort();
}

#[tokio::test]
async fn microsoft_refresh_maps_permanent_entra_errors_to_reauthentication_and_outages_to_transient(
) {
    for (status, code, expects_reauth) in [
        (
            axum::http::StatusCode::BAD_REQUEST,
            "interaction_required",
            true,
        ),
        (
            axum::http::StatusCode::BAD_REQUEST,
            "consent_required",
            true,
        ),
        (axum::http::StatusCode::BAD_REQUEST, "login_required", true),
        (axum::http::StatusCode::BAD_REQUEST, "invalid_grant", true),
        (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
            false,
        ),
        (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            false,
        ),
    ] {
        let app = Router::new()
            .route("/token", post(error_token_response))
            .with_state((status, code.to_string()));
        let (token_url, server) = start_token_server(app).await;
        let auth = microsoft_stub_credential(
            &token_url,
            Tokens {
                access_token: "expired-access".into(),
                refresh_token: Some("refresh-secret".into()),
                expires_at: 0,
            },
        );
        let result = auth.access_token().await;
        if expects_reauth {
            assert!(
                matches!(result, Err(AccessTokenError::ReauthenticationRequired(_))),
                "{code}: {result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(AccessTokenError::Transient(_))),
                "{code}: {result:?}"
            );
        }
        server.abort();
    }
}

#[test]
fn microsoft_permanent_refresh_errors_require_reauthentication() {
    for code in ["interaction_required", "consent_required", "login_required"] {
        let permanent = oauth2::RequestTokenError::<std::io::Error, _>::ServerResponse(
            BasicErrorResponse::new(
                oauth2::basic::BasicErrorResponseType::Extension(code.to_string()),
                Some("rejected".to_string()),
                None,
            ),
        );
        assert!(
            matches!(
                map_refresh_error(permanent, OAuthProvider::Microsoft),
                AccessTokenError::ReauthenticationRequired(_)
            ),
            "{code}"
        );
    }
}

#[tokio::test]
async fn microsoft_revoke_is_a_noop_without_a_revocation_endpoint() {
    // Port 1 is closed: any network attempt would fail, so Ok proves the
    // revoke made no call at all.
    let auth = OAuthCredential::in_memory_microsoft_for_test(
        "http://127.0.0.1:1/token",
        Tokens {
            access_token: "access-secret".into(),
            refresh_token: Some("refresh-secret".into()),
            expires_at: unix_seconds() + 3600,
        },
    );
    assert_eq!(auth.endpoints.revoke_url, None);
    auth.revoke().await.unwrap();
}

#[test]
fn stored_credentials_never_unwrap_across_providers() {
    let tokens = Tokens {
        access_token: "at".into(),
        refresh_token: Some("rt".into()),
        expires_at: 1234,
    };
    let google = OAuthProvider::Google.wrap(tokens.clone());
    let microsoft = OAuthProvider::Microsoft.wrap(tokens.clone());
    let decode =
        |stored: StoredCredential| StoredCredential::decode(&stored.encode().unwrap()).unwrap();

    // Each service unwraps only its own tokens…
    assert_eq!(
        OAuthProvider::Google
            .unwrap(decode(google.clone()))
            .unwrap()
            .access_token,
        "at"
    );
    assert_eq!(
        OAuthProvider::Microsoft
            .unwrap(decode(microsoft.clone()))
            .unwrap()
            .access_token,
        "at"
    );
    // …and refuses the other's, an IMAP password, and a client secret.
    assert!(OAuthProvider::Google.unwrap(decode(microsoft)).is_err());
    assert!(OAuthProvider::Microsoft.unwrap(decode(google)).is_err());
    let password = StoredCredential::ImapPassword(crate::credentials::ImapPassword {
        imap: "pw".into(),
        smtp: None,
    });
    assert!(OAuthProvider::Google
        .unwrap(decode(password.clone()))
        .is_err());
    assert!(OAuthProvider::Microsoft.unwrap(decode(password)).is_err());
    let secret = StoredCredential::GoogleOAuthClientSecret {
        client_secret: "s3cret".into(),
    };
    assert!(OAuthProvider::Google
        .unwrap(decode(secret.clone()))
        .is_err());
    assert!(OAuthProvider::Microsoft.unwrap(decode(secret)).is_err());
}

#[test]
fn microsoft_catalog_resolves_bundled_and_imported_clients() {
    let config = AuthConfig::microsoft_for_test();
    assert!(config.has_microsoft_oauth());
    assert_eq!(
        config.microsoft_app_for(None).unwrap().client_id(),
        MS_CLIENT_ID
    );
    assert!(config.microsoft_app_for(Some("unknown-client")).is_err());

    let cred = config
        .microsoft_mail_account_with_client("a@b.test", None)
        .unwrap();
    assert_eq!(cred.key(), "a@b.test");
    assert_eq!(cred.provider, OAuthProvider::Microsoft);
    assert_eq!(cred.domain, KeychainDomain::Mail);
    let pending = config
        .pending_microsoft_mail_account_with_client(None)
        .unwrap();
    assert_eq!(pending.key(), PENDING_KEY);

    // Imported registration validates the tenant and resolves endpoints.
    let config = AuthConfig::default();
    assert!(!config.has_microsoft_oauth());
    assert!(config
        .register_microsoft_client("org-client".into(), "../evil")
        .is_err());
    config
        .register_microsoft_client("org-client".into(), "contoso.onmicrosoft.com")
        .unwrap();
    assert!(config.has_microsoft_oauth());
    let app = config.microsoft_app_for(Some("org-client")).unwrap();
    assert_eq!(
        app.mail_endpoints().unwrap().auth_url,
        "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/authorize"
    );
    config.remove_microsoft_client("org-client").unwrap();
    assert!(!config.has_microsoft_oauth());
    assert!(config.microsoft_app_for(Some("org-client")).is_err());
}

#[tokio::test]
async fn callback_accepts_connections_on_either_loopback() {
    let ipv4 = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = ipv4.local_addr().unwrap().port();
    // IPv6 loopback may be unavailable in some sandboxes; the dual-stack
    // path is then best-effort by design and there is nothing to prove.
    let Ok(ipv6) = TcpListener::bind(("::1", port)).await else {
        return;
    };
    let connect = tokio::spawn(async move {
        let _ = tokio::net::TcpStream::connect(("::1", port)).await;
    });
    let listeners = vec![ipv4, ipv6];
    let accepted = accept_one(
        &listeners,
        &CancellationToken::new(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(accepted.1.is_ipv6());
    connect.abort();
}

// --- OAuth-backed IMAP credential (s2s.3) ---

fn oauth_backed_imap_account() -> AccountAuth {
    AccountAuth::Imap(ImapCredential::for_oauth(
        OAuthCredential::in_memory_microsoft_for_test(
            "http://127.0.0.1:1/token",
            Tokens {
                access_token: "access-secret".into(),
                refresh_token: Some("refresh-secret".into()),
                expires_at: 4_000_000_000,
            },
        ),
    ))
}

#[test]
fn oauth_backed_imap_account_auth_delegates_to_its_credential() {
    let account = oauth_backed_imap_account();
    // credential() surfaces the Microsoft credential, keyed to the account.
    let credential = account.credential().expect("OAuth-backed IMAP has one");
    assert_eq!(credential.key(), "test@example.com");
    assert_eq!(account.key(), "test@example.com");
    assert!(account.available());
    // accept_identity: the matching identity is a no-op success, a
    // different signed-in identity is refused (never silently adopted).
    assert!(account.accept_identity("test@example.com").is_ok());
    assert!(account.accept_identity("other@example.com").is_err());
    assert_eq!(account.key(), "test@example.com");
    // A password-backed IMAP account has no OAuth credential and its
    // accept_identity stays the setup-time no-op it always was.
    let password = AccountAuth::Imap(ImapCredential::for_account("me@example.com"));
    assert!(password.credential().is_none());
    assert!(password.accept_identity("anyone@example.com").is_ok());
}

#[tokio::test]
async fn oauth_backed_imap_disconnect_delegates_and_reports_unavailable() {
    let account = oauth_backed_imap_account();
    assert!(account.available());
    account.disconnect().unwrap();
    assert!(!account.available());
    assert!(!account
        .credential()
        .expect("still OAuth-backed")
        .available());
}

#[test]
fn imap_account_for_backs_password_and_microsoft_oauth() {
    let config = AuthConfig::microsoft_for_test();
    let password = config
        .imap_account_for("me@example.com", ImapAuthMethod::Password, None)
        .unwrap();
    assert!(password.credential().is_none());
    assert_eq!(password.key(), "me@example.com");

    let oauth = config
        .imap_account_for("me@example.com", ImapAuthMethod::MicrosoftOAuth, None)
        .unwrap();
    assert!(oauth.credential().is_some());
    assert_eq!(oauth.key(), "me@example.com");

    let pending = config
        .pending_microsoft_imap_account_with_client(None)
        .unwrap();
    assert_eq!(pending.key(), "pending");
    assert!(pending.credential().is_some());
}

/// A database holding `account` with IMAP settings whose auth method is
/// `auth_method` (every other field the shared fixture's).
fn database_with_auth_method(
    account: &str,
    auth_method: ImapAuthMethod,
) -> Arc<crate::db::Database> {
    let database = Arc::new(crate::db::Database::open_memory());
    database
        .adopt_mail_account(account, MailProviderKind::Imap)
        .unwrap();
    database
        .save_imap_account_settings(
            account,
            &crate::provider::imap::ImapAccountSettings {
                auth_method,
                ..crate::test_util::fixtures::imap_settings()
            },
        )
        .unwrap();
    database
}

#[test]
fn build_imap_provider_rejects_auth_method_mismatches() {
    use crate::provider::ProviderError;

    // Settings say MicrosoftOAuth, the credential is a password handle.
    let account = "oauth-settings@example.com";
    let database = database_with_auth_method(account, ImapAuthMethod::MicrosoftOAuth);
    let credential = ImapCredential::for_account(account);
    match build_imap_provider(&database, &credential) {
        Err(ProviderError::InvalidOperation(message)) => {
            assert!(message.contains("Microsoft OAuth"), "{message}");
        }
        other => panic!("expected InvalidOperation, got {:?}", other.map(|_| "Ok")),
    }

    // Settings say Password, the credential is OAuth-backed (its key is
    // the in-memory credential's test@example.com).
    let database = database_with_auth_method("test@example.com", ImapAuthMethod::Password);
    let oauth = OAuthCredential::in_memory_microsoft_for_test(
        "http://127.0.0.1:1/token",
        Tokens {
            access_token: "access-secret".into(),
            refresh_token: Some("refresh-secret".into()),
            expires_at: 4_000_000_000,
        },
    );
    let credential = ImapCredential::for_oauth(oauth);
    match build_imap_provider(&database, &credential) {
        Err(ProviderError::InvalidOperation(message)) => {
            assert!(message.contains("password"), "{message}");
        }
        other => panic!("expected InvalidOperation, got {:?}", other.map(|_| "Ok")),
    }
}

#[test]
fn build_imap_provider_builds_for_oauth_backed_microsoft_account() {
    // Settings say MicrosoftOAuth and the credential is OAuth-backed: the
    // provider builds with NO password load (the token endpoint is a
    // closed port, so any load/refresh attempt would fail construction).
    let database = database_with_auth_method("test@example.com", ImapAuthMethod::MicrosoftOAuth);
    let oauth = OAuthCredential::in_memory_microsoft_for_test(
        "http://127.0.0.1:1/token",
        Tokens {
            access_token: "access-secret".into(),
            refresh_token: Some("refresh-secret".into()),
            expires_at: 4_000_000_000,
        },
    );
    let credential = ImapCredential::for_oauth(oauth);
    assert!(build_imap_provider(&database, &credential).is_ok());
}
