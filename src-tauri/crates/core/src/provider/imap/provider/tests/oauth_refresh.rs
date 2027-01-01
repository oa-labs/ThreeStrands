//! Dynamic Microsoft OAuth token refresh for IMAP/SMTP (s2s.3): an expired
//! access token refreshes transparently, a server-rejected token is
//! expired and retried exactly once, a second rejection (or a permanent
//! Entra grant error) is final, and a transient Entra outage stays
//! transient — exercised end to end over a stub Entra token endpoint, a
//! scripted implicit-TLS IMAP server, and a scripted STARTTLS SMTP server.
//! Every test asserts the outcome class AND the exact tokens that reached
//! each server plus the refresh-request count, so no test can pass
//! vacuously.

use super::super::super::connection::{ConnectionConfig, ImapConnectionManager, TlsMode};
use super::super::super::session::ImapSession;
use super::super::super::settings::{ImapAccountSettings, SecurityMode};
use super::super::*;
use crate::auth::{OAuthCredential, Tokens};
use crate::db::Database;
use crate::provider::imap::tls::Sha256Fingerprint;
use crate::provider::MailSend;
use axum::{
    extract::{Form, State},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const USER: &str = "test@example.com";
const STALE: &str = "stale-token";
const FRESH: &str = "fresh-token";
/// An `expires_at` safely in the future for the in-memory credential.
const VALID_EXPIRY: u64 = 4_000_000_000;

// ---------------------------------------------------------------------------
// Stub Microsoft token endpoint.
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum TokenReply {
    Access(String),
    Error(u16, &'static str),
}

struct TokenStub {
    requests: Arc<Mutex<Vec<HashMap<String, String>>>>,
    task: tokio::task::JoinHandle<()>,
    url: String,
}

impl TokenStub {
    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl Drop for TokenStub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type TokenState = (
    Arc<Mutex<VecDeque<TokenReply>>>,
    Arc<Mutex<Vec<HashMap<String, String>>>>,
);

async fn token_handler(
    State((stub, requests)): State<TokenState>,
    Form(form): Form<HashMap<String, String>>,
) -> (axum::http::StatusCode, Json<Value>) {
    requests.lock().unwrap().push(form);
    match stub.lock().unwrap().pop_front() {
        Some(TokenReply::Access(token)) => (
            axum::http::StatusCode::OK,
            Json(json!({
                "access_token": token,
                "refresh_token": "refresh-rotated",
                "token_type": "Bearer",
                "expires_in": 3600,
            })),
        ),
        Some(TokenReply::Error(status, code)) => (
            axum::http::StatusCode::from_u16(status).unwrap(),
            Json(json!({ "error": code })),
        ),
        None => (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "temporarily_unavailable" })),
        ),
    }
}

async fn start_token_stub(replies: Vec<TokenReply>) -> TokenStub {
    let queue = Arc::new(Mutex::new(VecDeque::from(replies)));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/token", post(token_handler))
        .with_state((queue, requests.clone()));
    let (base, task) = crate::test_util::serve(app).await;
    TokenStub {
        requests,
        task,
        url: format!("{base}/token"),
    }
}

/// One in-memory Microsoft credential at `token_url` holding `access`.
fn credential(token_url: &str, access: &str, expires_at: u64) -> OAuthCredential {
    OAuthCredential::in_memory_microsoft_for_test(
        token_url,
        Tokens {
            access_token: access.into(),
            refresh_token: Some("refresh-1".into()),
            expires_at,
        },
    )
}

fn oauth_source(credential: OAuthCredential) -> ImapAuthSource {
    ImapAuthSource::OAuth {
        imap_username: USER.into(),
        smtp_username: USER.into(),
        credential,
    }
}

fn password_source() -> ImapAuthSource {
    ImapAuthSource::Password {
        imap_username: USER.into(),
        imap_password: "imap-secret".into(),
        smtp_username: USER.into(),
        smtp_password: "smtp-secret".into(),
    }
}

/// Extract the bearer token from a decoded XOAUTH2 payload.
fn token_from_payload(payload: &[u8]) -> String {
    let text = String::from_utf8_lossy(payload);
    let rest = text
        .split("auth=Bearer ")
        .nth(1)
        .expect("SASL payload carries a bearer token")
        .to_string();
    rest.split('\u{1}').next().unwrap_or_default().to_string()
}

async fn timed<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), future)
        .await
        .expect("OAuth refresh test must not hang")
}

// ---------------------------------------------------------------------------
// Scripted implicit-TLS IMAP server (multi-connection).
// ---------------------------------------------------------------------------

struct ImapStub {
    port: u16,
    pin: Sha256Fingerprint,
    /// Every bearer token presented to AUTHENTICATE, in order.
    attempts: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ImapStub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_imap_stub(accept: impl Fn(&str) -> bool + Send + Sync + 'static) -> ImapStub {
    let (acceptor, pin) = crate::test_util::self_signed_acceptor("127.0.0.1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let attempts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = attempts.clone();
    let accept = Arc::new(accept);
    let task = tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let Ok(tls) = acceptor.accept(tcp).await else {
                continue;
            };
            let mut s = BufReader::new(tls);
            if s.write_all(b"* OK stub ready\r\n").await.is_err() {
                continue;
            }
            let mut line = String::new();
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                let tag = trimmed
                    .split_whitespace()
                    .next()
                    .unwrap_or("A0001")
                    .to_string();
                let upper = trimmed.to_ascii_uppercase();
                if upper.contains("CAPABILITY") {
                    let _ = s
                        .write_all(
                            format!(
                                "* CAPABILITY IMAP4rev1 AUTH=XOAUTH2\r\n{tag} OK CAPABILITY completed\r\n"
                            )
                            .as_bytes(),
                        )
                        .await;
                } else if upper.contains("AUTHENTICATE") {
                    if s.write_all(b"+ \r\n").await.is_err() {
                        break;
                    }
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let payload = B64
                        .decode(line.trim())
                        .expect("client sends valid base64 SASL payload");
                    let token = token_from_payload(&payload);
                    let accepted = accept(&token);
                    recorded.lock().unwrap().push(token);
                    let reply = if accepted {
                        format!("{tag} OK authenticated\r\n")
                    } else {
                        format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n")
                    };
                    if s.write_all(reply.as_bytes()).await.is_err() {
                        break;
                    }
                } else if upper.contains("LOGOUT") {
                    let _ = s
                        .write_all(format!("* BYE\r\n{tag} OK logout\r\n").as_bytes())
                        .await;
                    break;
                } else if upper.contains("UID SEARCH") {
                    let _ = s
                        .write_all(format!("* SEARCH\r\n{tag} OK done\r\n").as_bytes())
                        .await;
                } else {
                    let _ = s.write_all(format!("{tag} OK done\r\n").as_bytes()).await;
                }
            }
        }
    });
    ImapStub {
        port,
        pin,
        attempts,
        task,
    }
}

fn imap_manager(port: u16, pin: Sha256Fingerprint) -> ImapConnectionManager {
    ImapConnectionManager::new(ConnectionConfig {
        host: "127.0.0.1".into(),
        port,
        tls_mode: TlsMode::Implicit,
        pinned_fingerprint: Some(pin),
    })
}

fn source(manager: ImapConnectionManager, auth: ImapAuthSource) -> ManagerSessionSource {
    ManagerSessionSource { manager, auth }
}

// ---------------------------------------------------------------------------
// Scripted STARTTLS SMTP server (multi-connection, XOAUTH2 only).
// ---------------------------------------------------------------------------

struct SmtpStub {
    port: u16,
    pin: Sha256Fingerprint,
    attempts: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for SmtpStub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_smtp_stub(accept: impl Fn(&str) -> bool + Send + Sync + 'static) -> SmtpStub {
    let (acceptor, pin) = crate::test_util::self_signed_acceptor("127.0.0.1");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let attempts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = attempts.clone();
    let accept = Arc::new(accept);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            // Plaintext leg: greeting, EHLO, STARTTLS, upgrade.
            if tcp.write_all(b"220 stub ready\r\n").await.is_err() {
                continue;
            }
            let mut line = String::new();
            {
                let mut plain = BufReader::new(&mut tcp);
                if plain.read_line(&mut line).await.unwrap_or(0) == 0 {
                    continue;
                }
                drop(plain);
            }
            if tcp
                .write_all(b"250-fake\r\n250 STARTTLS\r\n")
                .await
                .is_err()
            {
                continue;
            }
            {
                let mut plain = BufReader::new(&mut tcp);
                if plain.read_line(&mut line).await.unwrap_or(0) == 0 {
                    continue;
                }
                drop(plain);
            }
            if tcp.write_all(b"220 go ahead\r\n").await.is_err() {
                continue;
            }
            let Ok(tls) = acceptor.accept(tcp).await else {
                continue;
            };
            let mut s = BufReader::new(tls);
            // Post-TLS EHLO advertising XOAUTH2, then the AUTH exchange.
            line.clear();
            if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                continue;
            }
            if s.write_all(b"250-fake\r\n250-AUTH XOAUTH2\r\n250 8BITMIME\r\n")
                .await
                .is_err()
            {
                continue;
            }
            line.clear();
            if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                continue;
            }
            let encoded = line
                .split_whitespace()
                .nth(2)
                .expect("AUTH line carries the base64 SASL payload")
                .to_string();
            let payload = B64.decode(&encoded).expect("valid base64 SASL payload");
            let token = token_from_payload(&payload);
            let accepted = accept(&token);
            recorded.lock().unwrap().push(token);
            if accepted {
                if s.write_all(b"235 2.7.0 authenticated\r\n").await.is_err() {
                    continue;
                }
            } else {
                if s.write_all(b"334 \r\n").await.is_err() {
                    continue;
                }
                line.clear();
                if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                    continue;
                }
                if s.write_all(b"535 5.7.8 bad credentials\r\n").await.is_err() {
                    continue;
                }
            }
            // Drain until the client goes away (QUIT or EOF).
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if line.trim().eq_ignore_ascii_case("QUIT") {
                            let _ = s.write_all(b"221 2.0.0 bye\r\n").await;
                            break;
                        }
                    }
                }
            }
        }
    });
    SmtpStub {
        port,
        pin,
        attempts,
        task,
    }
}

/// An `ImapProvider` whose SMTP settings point at `smtp` (pinned), over
/// `manager` for IMAP, authenticating with `auth`.
fn smtp_provider(
    manager: ImapConnectionManager,
    auth: ImapAuthSource,
    smtp_port: u16,
    pin: Sha256Fingerprint,
) -> ImapProvider {
    let database = Arc::new(Database::open_memory());
    database
        .adopt_mail_account(USER, crate::models::MailProviderKind::Imap)
        .unwrap();
    let store = ImapStateStore::new(database.clone(), USER);
    let cache = BodyCache::new(store.clone());
    let mut pinned = BTreeMap::new();
    pinned.insert(
        crate::provider::imap::host_port_key("127.0.0.1", smtp_port),
        pin.to_hex(),
    );
    let settings = ImapAccountSettings {
        imap_host: "127.0.0.1".into(),
        imap_port: 1,
        imap_security: SecurityMode::ImplicitTls,
        imap_username: USER.into(),
        smtp_host: "127.0.0.1".into(),
        smtp_port,
        smtp_security: SecurityMode::StartTls,
        smtp_username: USER.into(),
        pinned_fingerprints: pinned,
        ..super::test_settings()
    };
    ImapProvider::new(ImapProviderConfig {
        account_id: USER.into(),
        auth,
        manager,
        store,
        cache,
        label_model: crate::provider::LabelModel::ImapNoUserLabels,
        settings,
    })
}

fn dead_manager() -> ImapConnectionManager {
    ImapConnectionManager::new(ConnectionConfig {
        host: "127.0.0.1".into(),
        port: 1,
        tls_mode: TlsMode::Implicit,
        pinned_fingerprint: None,
    })
}

// ---------------------------------------------------------------------------
// IMAP command + IDLE: transparent refresh, single retry, final failures.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn expired_token_refreshes_transparently_for_imap_command() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, 0));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let mut session = timed(source.open()).await.expect("refreshed login works");
    assert_eq!(session.uid_search("ALL").await.unwrap(), Vec::<u32>::new());
    drop(session);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(imap.attempts.lock().unwrap().as_slice(), [FRESH]);
}

#[tokio::test]
async fn expired_token_refreshes_transparently_for_idle() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, 0));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let session = timed(source.open_idle())
        .await
        .expect("idle opens")
        .expect("an idle session");
    drop(session);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(imap.attempts.lock().unwrap().as_slice(), [FRESH]);
}

#[tokio::test]
async fn rejected_token_refreshes_once_and_retries_imap_command() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let session = timed(source.open())
        .await
        .expect("retry after refresh works");
    drop(session);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(
        imap.attempts.lock().unwrap().as_slice(),
        [STALE, FRESH],
        "stale rejected once, refreshed token accepted"
    );
}

#[tokio::test]
async fn rejected_token_refreshes_once_and_retries_idle() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let session = timed(source.open_idle())
        .await
        .expect("idle retry works")
        .expect("an idle session");
    drop(session);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(imap.attempts.lock().unwrap().as_slice(), [STALE, FRESH]);
}

#[tokio::test]
async fn second_rejection_is_final_for_imap_command() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|_| false).await;
    let auth = oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let error = match timed(source.open()).await {
        Ok(_) => panic!("a second rejection must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::ReauthenticationRequired(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1, "exactly one forced refresh");
    assert_eq!(imap.attempts.lock().unwrap().as_slice(), [STALE, FRESH]);
}

#[tokio::test]
async fn second_rejection_is_final_for_idle() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|_| false).await;
    let auth = oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let error = match timed(source.open_idle()).await {
        Ok(_) => panic!("a second rejection must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::ReauthenticationRequired(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1);
    assert_eq!(imap.attempts.lock().unwrap().as_slice(), [STALE, FRESH]);
}

#[tokio::test]
async fn permanent_entra_error_on_refresh_is_reauthentication() {
    let tokens = start_token_stub(vec![TokenReply::Error(400, "interaction_required")]).await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let error = match timed(source.open()).await {
        Ok(_) => panic!("a dead grant must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::ReauthenticationRequired(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1);
    assert_eq!(
        imap.attempts.lock().unwrap().as_slice(),
        [STALE],
        "no retry dials with the rejected token"
    );
}

#[tokio::test]
async fn transient_entra_outage_is_transient_for_imap_command() {
    // open() retries a transient checkout failure ONCE (the pre-existing
    // dropped-connection retry), so the stub serves two 503s.
    let tokens = start_token_stub(vec![
        TokenReply::Error(503, "temporarily_unavailable"),
        TokenReply::Error(503, "temporarily_unavailable"),
    ])
    .await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, 0));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let error = match timed(source.open()).await {
        Ok(_) => panic!("an Entra outage must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::TransientTransport(_)),
        "a transient outage must never pause the account, got {error:?}"
    );
    assert!(
        imap.attempts.lock().unwrap().is_empty(),
        "no IMAP dial happens without a token"
    );
}

#[tokio::test]
async fn transient_entra_outage_is_transient_for_idle() {
    let tokens = start_token_stub(vec![TokenReply::Error(503, "temporarily_unavailable")]).await;
    let imap = start_imap_stub(|token| token == FRESH).await;
    let auth = oauth_source(credential(&tokens.url, STALE, 0));
    let source = source(imap_manager(imap.port, imap.pin), auth);

    let error = match timed(source.open_idle()).await {
        Ok(_) => panic!("an Entra outage must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::TransientTransport(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1);
    assert!(imap.attempts.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// SMTP prepare_delivery: same refresh contract, plus parked-session care.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn expired_token_refreshes_transparently_for_smtp() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let smtp = start_smtp_stub(|token| token == FRESH).await;
    let provider = smtp_provider(
        dead_manager(),
        oauth_source(credential(&tokens.url, STALE, 0)),
        smtp.port,
        smtp.pin,
    );

    let delivery = timed(provider.prepare_delivery())
        .await
        .expect("refreshed SMTP login works");
    drop(delivery);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(smtp.attempts.lock().unwrap().as_slice(), [FRESH]);
}

#[tokio::test]
async fn rejected_smtp_token_refreshes_once_and_retries() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let smtp = start_smtp_stub(|token| token == FRESH).await;
    let provider = smtp_provider(
        dead_manager(),
        oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY)),
        smtp.port,
        smtp.pin,
    );

    let delivery = timed(provider.prepare_delivery())
        .await
        .expect("retry after refresh works");
    drop(delivery);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(smtp.attempts.lock().unwrap().as_slice(), [STALE, FRESH]);
}

#[tokio::test]
async fn permanent_entra_error_on_smtp_refresh_is_reauthentication() {
    let tokens = start_token_stub(vec![TokenReply::Error(400, "invalid_grant")]).await;
    let smtp = start_smtp_stub(|token| token == FRESH).await;
    let provider = smtp_provider(
        dead_manager(),
        oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY)),
        smtp.port,
        smtp.pin,
    );

    let error = match timed(provider.prepare_delivery()).await {
        Ok(_) => panic!("a dead grant must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::ReauthenticationRequired(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1);
    assert_eq!(smtp.attempts.lock().unwrap().as_slice(), [STALE]);
}

#[tokio::test]
async fn transient_entra_outage_on_smtp_refresh_is_transient() {
    let tokens = start_token_stub(vec![TokenReply::Error(503, "temporarily_unavailable")]).await;
    let smtp = start_smtp_stub(|token| token == FRESH).await;
    let provider = smtp_provider(
        dead_manager(),
        oauth_source(credential(&tokens.url, STALE, 0)),
        smtp.port,
        smtp.pin,
    );

    let error = match timed(provider.prepare_delivery()).await {
        Ok(_) => panic!("an Entra outage must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::TransientTransport(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1);
    assert!(smtp.attempts.lock().unwrap().is_empty());
}

/// Parks a healthy IMAP command session in a fresh manager (the stub
/// accepts STALE), returning the manager. The SMTP half of these tests
/// then proves whether a token recovery kept or evicted it. The parking
/// checkout and the later SMTP prepare share one credential instance, as
/// the provider's clones do in production.
async fn parked_manager(credential: OAuthCredential, imap: &ImapStub) -> ImapConnectionManager {
    let manager = imap_manager(imap.port, imap.pin);
    let source = source(manager.clone(), oauth_source(credential));
    let session = timed(source.open()).await.expect("parking login works");
    drop(session);
    assert_eq!(
        manager.available_slots(),
        1,
        "the parked session keeps its permit"
    );
    manager
}

#[tokio::test]
async fn recovered_smtp_token_keeps_the_parked_imap_session() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|token| token == STALE).await;
    let smtp = start_smtp_stub(|token| token == FRESH).await;
    let cred = credential(&tokens.url, STALE, VALID_EXPIRY);
    let manager = parked_manager(cred.clone(), &imap).await;

    let provider = smtp_provider(manager.clone(), oauth_source(cred), smtp.port, smtp.pin);
    let delivery = timed(provider.prepare_delivery())
        .await
        .expect("SMTP recovers via one refresh");
    drop(delivery);

    assert_eq!(tokens.request_count(), 1);
    assert_eq!(smtp.attempts.lock().unwrap().as_slice(), [STALE, FRESH]);
    assert_eq!(
        manager.available_slots(),
        1,
        "recovering from an expired token must not evict the parked IMAP session"
    );
}

#[tokio::test]
async fn second_smtp_rejection_is_final_and_evicts_the_parked_session() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let imap = start_imap_stub(|token| token == STALE).await;
    let smtp = start_smtp_stub(|_| false).await;
    let cred = credential(&tokens.url, STALE, VALID_EXPIRY);
    let manager = parked_manager(cred.clone(), &imap).await;

    let provider = smtp_provider(manager.clone(), oauth_source(cred), smtp.port, smtp.pin);
    let error = match timed(provider.prepare_delivery()).await {
        Ok(_) => panic!("a second rejection must fail"),
        Err(error) => error,
    };
    assert!(
        matches!(error, ProviderError::ReauthenticationRequired(_)),
        "got {error:?}"
    );
    assert_eq!(tokens.request_count(), 1);
    assert_eq!(smtp.attempts.lock().unwrap().as_slice(), [STALE, FRESH]);
    assert_eq!(
        manager.available_slots(),
        2,
        "the final failure reports to the manager, evicting the parked session"
    );
}

// ---------------------------------------------------------------------------
// ImapAuthSource units: redaction, expiry, error mapping.
// ---------------------------------------------------------------------------

#[test]
fn auth_source_debug_redacts_every_secret() {
    let password_shown = format!("{:?}", password_source());
    assert!(!password_shown.contains("imap-secret"), "{password_shown}");
    assert!(!password_shown.contains("smtp-secret"), "{password_shown}");
    assert!(password_shown.contains("<redacted>"), "{password_shown}");

    let oauth = oauth_source(credential(
        "http://127.0.0.1:1/token",
        "access-secret",
        VALID_EXPIRY,
    ));
    let oauth_shown = format!("{oauth:?}");
    assert!(!oauth_shown.contains("access-secret"), "{oauth_shown}");
    assert!(!oauth_shown.contains("refresh-1"), "{oauth_shown}");
    assert!(oauth_shown.contains("<redacted>"), "{oauth_shown}");
    assert!(oauth.is_oauth());
    assert!(!password_source().is_oauth());
}

#[tokio::test]
async fn expire_rejected_token_forces_one_refresh_for_oauth_only() {
    let tokens = start_token_stub(vec![TokenReply::Access(FRESH.into())]).await;
    let auth = oauth_source(credential(&tokens.url, STALE, VALID_EXPIRY));

    // Expiring some OTHER token changes nothing (concurrent-rejection
    // guard): the cached token is served with no refresh request.
    assert!(auth.expire_rejected_token("someone-elses-token"));
    let wire = timed(auth.imap_wire_auth()).await.unwrap();
    assert!(matches!(
        wire,
        crate::provider::imap::ImapWireAuth::OAuth { access_token, .. } if access_token == STALE
    ));
    assert_eq!(tokens.request_count(), 0);

    // Expiring the cached token forces exactly one refresh.
    assert!(auth.expire_rejected_token(STALE));
    let wire = timed(auth.imap_wire_auth()).await.unwrap();
    assert!(matches!(
        wire,
        crate::provider::imap::ImapWireAuth::OAuth { access_token, .. } if access_token == FRESH
    ));
    assert_eq!(tokens.request_count(), 1);

    // A password source has nothing to expire.
    assert!(!password_source().expire_rejected_token(STALE));
}

#[tokio::test]
async fn token_fetch_errors_map_to_the_right_provider_classes() {
    // Transient Entra outage -> TransientTransport on BOTH helpers (never
    // a false pause). The credential stays expired after each failure, so
    // each call reaches the stub.
    let tokens = start_token_stub(vec![
        TokenReply::Error(503, "temporarily_unavailable"),
        TokenReply::Error(503, "temporarily_unavailable"),
        TokenReply::Error(400, "invalid_grant"),
        TokenReply::Error(400, "invalid_grant"),
    ])
    .await;
    let auth = oauth_source(credential(&tokens.url, STALE, 0));

    let imap_error = timed(auth.imap_wire_auth()).await.unwrap_err();
    assert!(
        matches!(imap_error, ProviderError::TransientTransport(_)),
        "got {imap_error:?}"
    );
    let smtp_error = timed(auth.smtp_auth()).await.unwrap_err();
    assert!(
        matches!(smtp_error, ProviderError::TransientTransport(_)),
        "got {smtp_error:?}"
    );

    // Permanent grant error -> ReauthenticationRequired on both.
    let imap_error = timed(auth.imap_wire_auth()).await.unwrap_err();
    assert!(
        matches!(imap_error, ProviderError::ReauthenticationRequired(_)),
        "got {imap_error:?}"
    );
    let smtp_error = timed(auth.smtp_auth()).await.unwrap_err();
    assert!(
        matches!(smtp_error, ProviderError::ReauthenticationRequired(_)),
        "got {smtp_error:?}"
    );
    assert_eq!(tokens.request_count(), 4);
}
