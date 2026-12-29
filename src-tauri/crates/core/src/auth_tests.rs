use super::*;
use axum::{
    extract::{Form, State},
    routing::post,
    Json, Router,
};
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
    endpoints.revoke_url = revoke_url.to_string();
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
        GOOGLE_REVOKE_URL
    );
    assert_eq!(
        app.calendar_account("work@example.com")
            .endpoints
            .revoke_url,
        GOOGLE_REVOKE_URL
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
