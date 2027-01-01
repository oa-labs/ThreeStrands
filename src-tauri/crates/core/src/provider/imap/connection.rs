//! IMAP connection establishment and the per-account connection policy.
//!
//! `docs/imap-design.md` ("Recommended stack", "Account setup", "Sync"):
//!
//! * TLS is always on. We support BOTH **implicit TLS** (port 993: the socket
//!   is TLS from the first byte) and **STARTTLS** (any port, e.g. Bridge's
//!   1143: connect in the clear, issue `STARTTLS`, then upgrade the SAME
//!   stream). There is NO plaintext fallback — [`connect`] never issues
//!   `LOGIN` before the stream is TLS, so credentials can never cross the wire
//!   in the clear. A server configured for STARTTLS that fails to offer it is
//!   a hard error, never a downgrade.
//! * Certificates are verified by [`PinnedCertVerifier`](super::tls): the
//!   caller supplies the pinned SHA-256 (Slice 2 will store it); with no pin
//!   the platform trust store is used. Verification is never disabled.
//! * **Connections: at most two per account** — one idling on INBOX, one for
//!   commands — with commands run one at a time. [`ImapConnectionManager`]
//!   enforces that cap with two semaphore permits and one mutex per role. ISP
//!   servers often cap connections per user across all the user's devices, so
//!   the client stays well under.
//! * **One warm command connection.** Dialing (TCP, TLS, LOGIN) costs far more
//!   than most commands, so a command session that finished cleanly is *parked*
//!   in the manager, still holding its semaphore permit, and the next command
//!   checkout reuses it after a `NOOP`. A parked session is dropped (and a
//!   fresh one dialed) when the `NOOP` fails, when it is older than
//!   [`COMMAND_SESSION_IDLE_TIMEOUT`](super::policy::COMMAND_SESSION_IDLE_TIMEOUT)
//!   (a reaper task also logs it out then), when the account's server, login or
//!   password changed, or when the server rejected the credentials. A session is
//!   only parked if no call on it failed and none was cut off mid-command, so a
//!   half-read response never reaches the next user. Because the parked session
//!   keeps its permit, the two-connection cap still holds structurally: IDLE
//!   plus the parked command session fill both permits.
//!
//! The LOGIN step itself and session use ride on [`ImapSession`](super::session).
//! This module stops at "an authenticated session exists"; it does not sync,
//! fetch, or discover mailboxes.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex as StdMutex, Weak};

use async_imap::Client;
use async_trait::async_trait;
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use crate::provider::ProviderError;

use super::error::{classify_status_text, map_imap_error, map_login_error};
use super::policy::{COMMAND_SESSION_IDLE_TIMEOUT, IDLE_COMMAND_TIMEOUT};
use super::session::{AsyncImapSession, PooledSession};
use super::tls::{PinnedCertVerifier, Sha256Fingerprint};

/// How the TLS layer is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlsMode {
    /// Implicit TLS from the first byte (classically port 993).
    Implicit,
    /// Connect in the clear, then `STARTTLS`-upgrade the stream before LOGIN
    /// (classically port 143, or Bridge's 1143).
    StartTls,
}

/// Everything [`connect`] needs to reach one account's server.
#[derive(Clone, Debug)]
pub struct ConnectionConfig {
    pub host: String,
    pub port: u16,
    pub tls_mode: TlsMode,
    /// The pinned leaf-certificate fingerprint, or `None` to verify against
    /// the platform trust store (a real-CA server). Slice 2 supplies this from
    /// stored account settings; Slice 1 takes it as a parameter.
    pub pinned_fingerprint: Option<Sha256Fingerprint>,
}

/// The OAuth2 SASL mechanism used for IMAP (and, via `smtp.rs`, SMTP)
/// authentication. Only the two mechanisms Microsoft 365 / Outlook.com
/// advertise are supported; the standard RFC 7628 `OAUTHBEARER` is preferred
/// when a server offers both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImapSaslMechanism {
    /// RFC 7628 `OAUTHBEARER` with the GS2 header
    /// `n,a=<user>,\x01host=<host>\x01port=<port>\x01auth=Bearer <token>`.
    OAuthBearer,
    /// XOAUTH2: `user=<user>\x01auth=Bearer <token>\x01\x01`.
    XOAuth2,
}

impl ImapSaslMechanism {
    /// The SASL mechanism name as it appears in `AUTHENTICATE <name>` (IMAP)
    /// and `AUTH <name>` (SMTP).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OAuthBearer => "OAUTHBEARER",
            Self::XOAuth2 => "XOAUTH2",
        }
    }

    /// Pick the mechanism to use from the AUTH mechanism names a server
    /// advertised (compared case-insensitively). `OAUTHBEARER` wins when both
    /// are offered; `None` when the server offers neither.
    pub fn select<'a>(advertised: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let mut bearer = false;
        let mut xoauth2 = false;
        for name in advertised {
            if name.eq_ignore_ascii_case("OAUTHBEARER") {
                bearer = true;
            } else if name.eq_ignore_ascii_case("XOAUTH2") {
                xoauth2 = true;
            }
        }
        if bearer {
            Some(Self::OAuthBearer)
        } else if xoauth2 {
            Some(Self::XOAuth2)
        } else {
            None
        }
    }
}

/// How to authenticate one IMAP login: a password (`LOGIN`) or an OAuth2
/// access token (SASL `OAUTHBEARER` / `XOAUTH2`, chosen from the server's
/// pre-login `CAPABILITY` advertisement — see [`connect_with_auth`]).
///
/// The secret (password or access token) is redacted from `Debug`, so a
/// value of this type can never land a credential in a log line by accident.
#[derive(Clone, PartialEq, Eq)]
pub enum ImapWireAuth {
    Password {
        username: String,
        password: String,
    },
    OAuth {
        username: String,
        access_token: String,
    },
}

impl ImapWireAuth {
    pub fn password(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self::Password {
            username: username.into(),
            password: password.into(),
        }
    }

    pub fn oauth(username: impl Into<String>, access_token: impl Into<String>) -> Self {
        Self::OAuth {
            username: username.into(),
            access_token: access_token.into(),
        }
    }

    pub fn username(&self) -> &str {
        match self {
            Self::Password { username, .. } | Self::OAuth { username, .. } => username,
        }
    }

    pub fn is_oauth(&self) -> bool {
        matches!(self, Self::OAuth { .. })
    }
}

impl fmt::Debug for ImapWireAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { username, .. } => f
                .debug_struct("Password")
                .field("username", username)
                .field("password", &"<redacted>")
                .finish(),
            Self::OAuth { username, .. } => f
                .debug_struct("OAuth")
                .field("username", username)
                .field("access_token", &"<redacted>")
                .finish(),
        }
    }
}

/// Refuse a SASL field that cannot safely go on the wire. The error names the
/// FIELD only — never the value — so a rejected token cannot leak into an
/// error message or a log.
fn reject_sasl_control(value: &str, field: &'static str) -> Result<(), ProviderError> {
    if value.is_empty() {
        return Err(ProviderError::InvalidOperation(format!(
            "OAuth {field} must not be empty"
        )));
    }
    if value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0 | 1)) {
        return Err(ProviderError::InvalidOperation(format!(
            "OAuth {field} contains a forbidden control character"
        )));
    }
    Ok(())
}

/// Validate the inputs of an OAuth SASL payload before any network I/O:
/// username, host and access token must be non-empty and free of CR, LF, NUL
/// and `\x01` (the SASL field separator — an embedded one would let a value
/// forge extra payload fields).
pub fn validate_oauth_inputs(
    username: &str,
    host: &str,
    access_token: &str,
) -> Result<(), ProviderError> {
    reject_sasl_control(username, "username")?;
    reject_sasl_control(host, "host")?;
    reject_sasl_control(access_token, "access token")
}

/// Escape an OAUTHBEARER authorization identity per RFC 5801: `,` becomes
/// `=2C` and `=` becomes `=3D`. Single pass, so the `=` of an escape sequence
/// is never re-escaped.
pub fn escape_oauthbearer_username(username: &str) -> String {
    let mut escaped = String::with_capacity(username.len());
    for ch in username.chars() {
        match ch {
            ',' => escaped.push_str("=2C"),
            '=' => escaped.push_str("=3D"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Build the XOAUTH2 SASL payload: `user=<user>\x01auth=Bearer <token>\x01\x01`.
pub fn build_xoauth2_payload(username: &str, access_token: &str) -> Result<Vec<u8>, ProviderError> {
    reject_sasl_control(username, "username")?;
    reject_sasl_control(access_token, "access token")?;
    Ok(format!("user={username}\u{1}auth=Bearer {access_token}\u{1}\u{1}").into_bytes())
}

/// Build the RFC 7628 OAUTHBEARER SASL payload:
/// `n,a=<escaped_user>,\x01host=<host>\x01port=<port>\x01auth=Bearer <token>\x01\x01`
/// with RFC 5801 escaping of the username.
pub fn build_oauthbearer_payload(
    username: &str,
    host: &str,
    port: u16,
    access_token: &str,
) -> Result<Vec<u8>, ProviderError> {
    reject_sasl_control(username, "username")?;
    reject_sasl_control(host, "host")?;
    reject_sasl_control(access_token, "access token")?;
    let escaped = escape_oauthbearer_username(username);
    Ok(format!(
        "n,a={escaped},\u{1}host={host}\u{1}port={port}\u{1}auth=Bearer {access_token}\u{1}\u{1}"
    )
    .into_bytes())
}

/// Build the SASL payload for `mechanism`. Pure and unit-tested; the IMAP
/// authenticator and the SMTP client share it so the two protocols can never
/// drift apart on payload construction.
pub fn build_sasl_payload(
    mechanism: ImapSaslMechanism,
    username: &str,
    host: &str,
    port: u16,
    access_token: &str,
) -> Result<Vec<u8>, ProviderError> {
    match mechanism {
        ImapSaslMechanism::XOAuth2 => build_xoauth2_payload(username, access_token),
        ImapSaslMechanism::OAuthBearer => {
            build_oauthbearer_payload(username, host, port, access_token)
        }
    }
}

/// The bytes that terminate a SASL error challenge: an empty response for
/// XOAUTH2, a single `\x01` for OAUTHBEARER. Sending it makes the server
/// abandon the exchange and answer with its tagged failure (IMAP `NO
/// [AUTHENTICATIONFAILED]`, SMTP `535`) instead of looping challenges.
fn sasl_error_termination(mechanism: ImapSaslMechanism) -> &'static [u8] {
    match mechanism {
        ImapSaslMechanism::OAuthBearer => b"\x01",
        ImapSaslMechanism::XOAuth2 => b"",
    }
}

/// `async-imap` authenticator for XOAUTH2 / OAUTHBEARER with CAPPED
/// continuation steps: step 0 emits the SASL payload, step 1 emits the
/// error-termination bytes, and every later step emits the termination again.
/// The payload (and therefore the token) is emitted exactly once — a server
/// that keeps sending challenges can never coax a second copy out of this
/// authenticator.
struct OAuthAuthenticator {
    mechanism: ImapSaslMechanism,
    payload: Vec<u8>,
    step: u8,
}

impl async_imap::Authenticator for OAuthAuthenticator {
    type Response = Vec<u8>;

    fn process(&mut self, _challenge: &[u8]) -> Vec<u8> {
        if self.step == 0 {
            self.step = 1;
            self.payload.clone()
        } else {
            self.step = 2;
            sasl_error_termination(self.mechanism).to_vec()
        }
    }
}

/// The concrete authenticated session type this module produces: an
/// [`AsyncImapSession`] over a rustls TLS stream. Both TLS modes converge on
/// the same stream type (implicit wraps the TCP stream directly; STARTTLS
/// upgrades it), so callers get one type regardless of mode.
pub type ConnectedSession = AsyncImapSession<TlsStream<TcpStream>>;

/// Build a rustls `ClientConfig` whose verifier is the pinning verifier for
/// this config. The ThreeStrands hybrid PQ provider is installed process-wide
/// (idempotent).
fn tls_client_config(config: &ConnectionConfig) -> ClientConfig {
    crate::tls_provider::install_default();
    let verifier = match config.pinned_fingerprint {
        Some(fp) => PinnedCertVerifier::pinned(fp),
        None => PinnedCertVerifier::webpki_only(),
    };
    ClientConfig::builder_with_provider(crate::tls_provider::shared_provider())
        .with_safe_default_protocol_versions()
        .expect("default TLS protocol versions are supported")
        .dangerous() // "dangerous" only names the custom-verifier API; the
        // verifier itself NEVER accepts an unverified cert — it pins or defers
        // to the platform store. No `dangerous_accept_invalid_certs`.
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth()
}

/// TLS-upgrade a TCP stream with the pinning verifier. Shared by both modes:
/// implicit TLS calls it immediately, STARTTLS after the plaintext `STARTTLS`
/// handshake.
async fn upgrade_to_tls(
    tcp: TcpStream,
    config: &ConnectionConfig,
) -> Result<TlsStream<TcpStream>, ProviderError> {
    let connector = TlsConnector::from(Arc::new(tls_client_config(config)));
    // The pinning verifier pins the certificate, not the name; but rustls
    // still requires a `ServerName`, and in the unpinned (WebPKI) path it is
    // the hostname that is checked, so pass the configured host.
    let server_name = ServerName::try_from(config.host.clone())
        .map_err(|e| ProviderError::InvalidOperation(format!("invalid server name: {e}")))?;
    connector.connect(server_name, tcp).await.map_err(|io| {
        match super::tls::certificate_change_in_io(&io) {
            Some(change) => ProviderError::CertificateChanged(format!(
                "IMAP server {}:{} ({change})",
                config.host, config.port
            )),
            None => map_imap_error(&async_imap::error::Error::Io(io)),
        }
    })
}

/// The outcome of a setup-time certificate probe: the certificate the server
/// presented, and whether it already chains to a trusted public root (so no
/// pin is needed) or must be explicitly trusted (self-signed, e.g. Bridge).
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateProbe {
    pub certificate: super::tls::CertificateInfo,
    /// `true` when the leaf verifies against the platform trust store, so the
    /// account can connect without pinning. `false` for a self-signed server,
    /// which requires the user to review and pin the fingerprint.
    pub trusted_by_platform: bool,
}

/// Probe a server's certificate WITHOUT logging in. Opens the socket, reaches
/// TLS exactly as a real connection would (implicit, or plaintext greeting +
/// STARTTLS), captures the presented leaf through
/// [`CollectingCertVerifier`](super::tls::CollectingCertVerifier), then tears
/// the connection down. No `LOGIN` is ever issued, so no credential is needed
/// or sent — this is the "stop before LOGIN on an untrusted cert" step of
/// `docs/imap-design.md` ("Account setup" step 4). The returned fingerprint is
/// what the user compares against the server's own export before pinning.
pub async fn probe_certificate(
    config: &ConnectionConfig,
) -> Result<CertificateProbe, ProviderError> {
    use super::tls::{CertificateInfo, CollectingCertVerifier};

    crate::tls_provider::install_default();
    let verifier = CollectingCertVerifier::new();
    let tls_config = ClientConfig::builder_with_provider(crate::tls_provider::shared_provider())
        .with_safe_default_protocol_versions()
        .expect("default TLS protocol versions are supported")
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();

    let tcp = TcpStream::connect((config.host.as_str(), config.port))
        .await
        .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?;

    let tcp = match config.tls_mode {
        TlsMode::Implicit => tcp,
        TlsMode::StartTls => {
            // Plaintext greeting then STARTTLS, exactly like `connect`, but we
            // never go on to LOGIN.
            let mut client = Client::new(tcp);
            client
                .read_response()
                .await
                .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            client
                .run_command_and_check_ok("STARTTLS", None)
                .await
                .map_err(|e| map_imap_error(&e))?;
            client.into_inner()
        }
    };

    let connector = TlsConnector::from(Arc::new(tls_config));
    let server_name = ServerName::try_from(config.host.clone())
        .map_err(|e| ProviderError::InvalidOperation(format!("invalid server name: {e}")))?;
    // The handshake must complete for the leaf to be captured. The collecting
    // verifier accepts it (signature checks still run); we discard the stream
    // immediately afterwards.
    let _tls = connector
        .connect(server_name, tcp)
        .await
        .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?;

    let leaf = verifier.collected_leaf().ok_or_else(|| {
        ProviderError::TransientTransport(
            "the server completed TLS without presenting a certificate".into(),
        )
    })?;
    let trusted_by_platform = verifier.trusted_by_platform();
    Ok(CertificateProbe {
        certificate: CertificateInfo::from_leaf(&leaf),
        trusted_by_platform,
    })
}

/// Open the TCP socket and reach a verified TLS stream. Never sends
/// credentials: implicit TLS wraps the socket before any IMAP command,
/// STARTTLS upgrades the same stream after the plaintext greeting, and a
/// STARTTLS configuration whose server does not offer STARTTLS is a hard
/// error here, before any authentication is possible.
async fn open_tls_stream(config: &ConnectionConfig) -> Result<TlsStream<TcpStream>, ProviderError> {
    let tcp = TcpStream::connect((config.host.as_str(), config.port))
        .await
        .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?;

    let tls = match config.tls_mode {
        TlsMode::Implicit => {
            // Socket is TLS from byte zero: upgrade before reading the greeting.
            upgrade_to_tls(tcp, config).await?
        }
        TlsMode::StartTls => {
            // Plaintext greeting, STARTTLS, then upgrade the SAME stream. We
            // issue NO other command — crucially never LOGIN or AUTHENTICATE
            // — before the upgrade.
            let mut client = Client::new(tcp);
            client
                .read_response()
                .await
                .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            client
                .run_command_and_check_ok("STARTTLS", None)
                .await
                .map_err(|e| map_imap_error(&e))?;
            let tcp = client.into_inner();
            upgrade_to_tls(tcp, config).await?
        }
    };

    Ok(tls)
}

/// Open a TLS-secured, verified IMAP session and LOGIN. Never sends
/// credentials before TLS: implicit TLS wraps the socket before any IMAP
/// command, STARTTLS upgrades the stream before LOGIN, and there is no
/// plaintext-login branch at all. A password-login wrapper over
/// [`connect_with_auth`]; the observable behaviour is unchanged.
pub async fn connect(
    config: &ConnectionConfig,
    username: &str,
    password: &str,
) -> Result<ConnectedSession, ProviderError> {
    connect_with_auth(
        config,
        &ImapWireAuth::Password {
            username: username.to_string(),
            password: password.to_string(),
        },
    )
    .await
}

/// Open a TLS-secured, verified IMAP session and authenticate with `auth`.
///
/// * Password: the original `LOGIN` step, unchanged.
/// * OAuth: the SASL payload inputs are validated before any network I/O;
///   over the verified TLS stream the pre-login `CAPABILITY` advertisement is
///   read and the advertised `AUTH=OAUTHBEARER` (preferred) or `AUTH=XOAUTH2`
///   mechanism is selected — failing clearly, with no credential sent, when
///   the server advertises neither — then `AUTHENTICATE` runs through
///   [`OAuthAuthenticator`] (payload once, capped error termination).
///   Authentication failures map through
///   [`map_login_error`](super::error::map_login_error), which never echoes
///   the token.
pub async fn connect_with_auth(
    config: &ConnectionConfig,
    auth: &ImapWireAuth,
) -> Result<ConnectedSession, ProviderError> {
    match auth {
        ImapWireAuth::Password { username, password } => {
            let client = Client::new(open_tls_stream(config).await?);
            let session = client
                .login(username.as_str(), password.as_str())
                .await
                .map_err(|(e, _client)| map_login_error(&e))?;
            Ok(AsyncImapSession::new(session))
        }
        ImapWireAuth::OAuth {
            username,
            access_token,
        } => {
            // Refuse un-wireable inputs before touching the network.
            validate_oauth_inputs(username, &config.host, access_token)?;
            let mut tls = open_tls_stream(config).await?;
            // Implicit TLS still has its greeting unread on the stream;
            // STARTTLS already consumed the plaintext greeting before the
            // upgrade and RFC 3501 sends no second greeting after it.
            let advertised =
                fetch_prelogin_capabilities(&mut tls, matches!(config.tls_mode, TlsMode::Implicit))
                    .await?;
            let Some(mechanism) = ImapSaslMechanism::select(advertised.iter().map(String::as_str))
            else {
                return Err(ProviderError::InvalidOperation(
                    "the IMAP server does not advertise AUTH=OAUTHBEARER or \
                     AUTH=XOAUTH2; refusing OAuth login"
                        .into(),
                ));
            };
            let payload =
                build_sasl_payload(mechanism, username, &config.host, config.port, access_token)?;
            let authenticator = OAuthAuthenticator {
                mechanism,
                payload,
                step: 0,
            };
            let client = Client::new(tls);
            let session = client
                .authenticate(mechanism.as_str(), authenticator)
                .await
                .map_err(|(e, _client)| map_login_error(&e))?;
            Ok(AsyncImapSession::new(session))
        }
    }
}

/// Read one CRLF-terminated IMAP line, byte at a time so nothing past the
/// line ending is ever buffered away from the `async-imap` client that takes
/// over the stream afterwards. Overlong lines are a transport failure, never
/// a panic.
async fn read_imap_line<S>(stream: &mut S) -> Result<String, ProviderError>
where
    S: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut line: Vec<u8> = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| ProviderError::TransientTransport(format!("IMAP read failed: {e}")))?;
        if n == 0 {
            return Err(ProviderError::TransientTransport(
                "the IMAP connection closed early".into(),
            ));
        }
        line.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
        if line.len() > 8192 {
            return Err(ProviderError::TransientTransport(
                "the IMAP server sent an overlong reply".into(),
            ));
        }
    }
    let text = String::from_utf8_lossy(&line);
    Ok(text.trim_end_matches(['\r', '\n']).to_string())
}

/// Collect the `AUTH=` mechanism names from one capability-bearing line
/// (an untagged `* CAPABILITY ...`, a greeting `[CAPABILITY ...]` code, or a
/// tagged completion): whitespace tokens, brackets trimmed, `AUTH=` matched
/// case-insensitively.
fn collect_auth_mechanisms(line: &str, advertised: &mut Vec<String>) {
    for token in line.split_whitespace() {
        let token = token.trim_matches(|c| c == '[' || c == ']');
        // Byte-level prefix check: `token[..5]` would panic when byte 5 falls
        // inside a multi-byte UTF-8 sequence (e.g. "ééé..."), which untrusted
        // server text must never be able to do. Once the first five BYTES are
        // the ASCII `AUTH=`, byte 5 is a char boundary, so `token[5..]` is safe.
        if token.len() > 5
            && token
                .as_bytes()
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"AUTH="))
        {
            advertised.push(token[5..].to_string());
        }
    }
}

/// Tag for the pre-login `CAPABILITY` command. Deliberately outside the
/// `A0001…` sequence `async-imap` mints for the `Client` that takes over the
/// stream next, so our tagged completion can never be mistaken for (or
/// consumed as) one of its responses.
const PRELOGIN_CAPABILITY_TAG: &str = "T0000";

/// Hard cap on untagged lines accepted during the pre-login `CAPABILITY`
/// exchange: a server flooding untagged responses must fail cleanly instead
/// of keeping the exchange alive indefinitely.
const MAX_PRELOGIN_UNTAGGED_LINES: usize = 64;

/// Overall ceiling for the pre-login `CAPABILITY` exchange (greeting plus
/// command), so a silent or trickling server cannot hang an OAuth login.
const PRELOGIN_CAPABILITY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Read the pre-login `CAPABILITY` advertisement over the (already TLS)
/// stream and return the advertised `AUTH=` mechanism names. `async-imap`
/// exposes `CAPABILITY` only on an authenticated `Session` (and its
/// unauthenticated `Client` has no public tagged-command primitive), so this
/// one exchange is driven directly over the raw TLS stream BEFORE the stream
/// is handed to `Client::authenticate`: send `CAPABILITY` under a fixed tag,
/// collect AUTH mechanisms from every capability-bearing line (including a
/// greeting `[CAPABILITY ...]` code), and stop at the tagged completion. A
/// tagged failure maps through the RFC 5530 table.
///
/// When `expect_greeting` is set (implicit TLS, where the greeting has not
/// been read yet), the server greeting is read and validated FIRST — only
/// `* OK` / `* PREAUTH` proceed, with any `[CAPABILITY ...]` code collected;
/// `* BYE`, `* NO`, and non-`*` lines are refused before `CAPABILITY` is
/// sent. STARTTLS passes `false`: its plaintext greeting was already
/// consumed before the upgrade and no second greeting follows it. The whole
/// exchange runs under [`PRELOGIN_CAPABILITY_TIMEOUT`] and accepts at most
/// [`MAX_PRELOGIN_UNTAGGED_LINES`] untagged lines.
async fn fetch_prelogin_capabilities<S>(
    stream: &mut S,
    expect_greeting: bool,
) -> Result<Vec<String>, ProviderError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt;

    let exchange = async {
        let mut advertised: Vec<String> = Vec::new();

        if expect_greeting {
            let greeting = read_imap_line(stream).await?;
            if !greeting.starts_with('*') {
                return Err(ProviderError::InvalidOperation(
                    "unexpected IMAP greeting during pre-login CAPABILITY".into(),
                ));
            }
            // `greeting` starts with the ASCII `*`, so byte 1 is a boundary.
            let status = greeting[1..]
                .trim_start()
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            match status.as_str() {
                "OK" | "PREAUTH" => {
                    if greeting.to_ascii_lowercase().contains("capability") {
                        collect_auth_mechanisms(&greeting, &mut advertised);
                    }
                }
                "BYE" | "NO" => {
                    return Err(classify_status_text(&greeting).into_provider_error());
                }
                _ => {
                    return Err(ProviderError::InvalidOperation(
                        "unexpected IMAP greeting during pre-login CAPABILITY".into(),
                    ));
                }
            }
        }

        stream
            .write_all(format!("{PRELOGIN_CAPABILITY_TAG} CAPABILITY\r\n").as_bytes())
            .await
            .map_err(|e| ProviderError::TransientTransport(format!("IMAP write failed: {e}")))?;
        stream
            .flush()
            .await
            .map_err(|e| ProviderError::TransientTransport(format!("IMAP flush failed: {e}")))?;

        let tagged_prefix = format!("{PRELOGIN_CAPABILITY_TAG} ");
        let mut untagged_lines = 0usize;
        loop {
            let line = read_imap_line(stream).await?;
            if line.starts_with('*') {
                untagged_lines += 1;
                if untagged_lines > MAX_PRELOGIN_UNTAGGED_LINES {
                    return Err(ProviderError::TransientTransport(
                        "the IMAP server sent too many untagged lines during \
                         pre-login CAPABILITY"
                            .into(),
                    ));
                }
                // A server farewell mid-exchange is a clean refusal, not a
                // line to keep collecting capabilities from.
                let status = line[1..]
                    .trim_start()
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                if status == "BYE" || status == "NO" {
                    return Err(classify_status_text(&line).into_provider_error());
                }
            }
            if line.to_ascii_lowercase().contains("capability") {
                collect_auth_mechanisms(&line, &mut advertised);
            }
            if let Some(rest) = line.strip_prefix(tagged_prefix.as_str()) {
                let status = rest.split_whitespace().next().unwrap_or_default();
                if status.eq_ignore_ascii_case("OK") {
                    break;
                }
                return Err(classify_status_text(&line).into_provider_error());
            }
            if line.starts_with('+') {
                return Err(ProviderError::InvalidOperation(
                    "unexpected continuation during pre-login CAPABILITY".into(),
                ));
            }
        }
        Ok(advertised)
    };

    match tokio::time::timeout(PRELOGIN_CAPABILITY_TIMEOUT, exchange).await {
        Ok(result) => result,
        Err(_) => Err(ProviderError::TransientTransport(
            "the IMAP server did not answer pre-login CAPABILITY in time".into(),
        )),
    }
}

/// Per-account connection policy: at most two live connections (one idle, one
/// command), commands serialized one at a time.
///
/// `docs/imap-design.md` ("Sync" / "Connections"). The cap is enforced
/// structurally, not by convention:
///
/// * A [`Semaphore`] with **2 permits** bounds total connections. Acquiring a
///   permit is how a caller reserves one of the account's two slots; dropping
///   it (when the connection closes) returns the slot.
/// * A [`Mutex`] for each role allows only one command connection and one IDLE
///   connection. A reservation takes its role lock before a global permit,
///   so queued reservations never occupy the other role's slot.
///
/// One manager per account. It mints connections through [`connect`] but does
/// not itself hold them open — the later sync slices own connection lifecycle;
/// Slice 1 provides the enforced cap and the typed guards.
#[derive(Clone)]
pub struct ImapConnectionManager {
    config: ConnectionConfig,
    /// Two permits = the two-connection cap.
    connections: Arc<Semaphore>,
    /// Held while a command runs, so commands serialize.
    command_lock: Arc<Mutex<()>>,
    /// Held by the single long-lived IDLE connection.
    idle_lock: Arc<Mutex<()>>,
    /// Called when the server rejects the account's credentials, so the owner
    /// of any cached copy of the password can drop it. Never called for
    /// transient or network errors.
    on_auth_rejected: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The one warm command session, shared by every `with_config` clone.
    parked: Arc<StdMutex<ParkedSlot>>,
    /// When the command connection last wrote or examined INBOX; shared so
    /// short-lived providers can tell an IDLE echo of their own write apart.
    activity: Arc<CommandActivity>,
    /// Cached Drafts mailbox listing keyed by mailbox status counters.
    drafts_list_cache: Arc<DraftsListCache>,
    /// Cached server UID lists for in-progress chunked backfills, keyed by
    /// mailbox name, so later backfill rounds skip `UID SEARCH` while the
    /// mailbox counters stay unchanged.
    backfill_uid_cache: Arc<BackfillUidCache>,
    dialer: Arc<dyn Dialer>,
}

/// Opens an authenticated command session. Production dials the real server;
/// tests script the wire.
#[async_trait]
pub(super) trait Dialer: Send + Sync {
    async fn dial(
        &self,
        config: &ConnectionConfig,
        username: &str,
        password: &str,
    ) -> Result<Box<dyn PooledSession>, ProviderError>;

    /// Open a session with either credential kind. The default keeps every
    /// existing password-only dialer working unchanged (passwords delegate to
    /// [`dial`](Self::dial)) and refuses OAuth loudly rather than silently
    /// downgrading it to a password `LOGIN`; the production dialer overrides
    /// this with the real SASL path.
    async fn dial_with_auth(
        &self,
        config: &ConnectionConfig,
        auth: &ImapWireAuth,
    ) -> Result<Box<dyn PooledSession>, ProviderError> {
        match auth {
            ImapWireAuth::Password { username, password } => {
                self.dial(config, username, password).await
            }
            ImapWireAuth::OAuth { .. } => Err(ProviderError::InvalidOperation(
                "this connection dialer does not support OAuth authentication".into(),
            )),
        }
    }
}

struct TlsDialer;

#[async_trait]
impl Dialer for TlsDialer {
    async fn dial(
        &self,
        config: &ConnectionConfig,
        username: &str,
        password: &str,
    ) -> Result<Box<dyn PooledSession>, ProviderError> {
        Ok(Box::new(connect(config, username, password).await?))
    }

    async fn dial_with_auth(
        &self,
        config: &ConnectionConfig,
        auth: &ImapWireAuth,
    ) -> Result<Box<dyn PooledSession>, ProviderError> {
        Ok(Box::new(connect_with_auth(config, auth).await?))
    }
}

/// What a session was opened with. A parked session is reused only for an
/// identical key, so changed settings or a changed password never inherit the
/// old login. The password is kept only as a SHA-256 digest; an OAuth access
/// token is NEVER stored here — an OAuth key is just the auth kind, so token
/// rotation reuses the already-authenticated session instead of forcing a
/// re-dial (and no token material ever rests in the pool).
#[derive(Clone, PartialEq, Eq)]
pub(super) struct SessionKey {
    host: String,
    port: u16,
    tls_mode: TlsMode,
    pinned_fingerprint: Option<Sha256Fingerprint>,
    username: String,
    auth: SessionAuthKey,
}

/// The credential half of a [`SessionKey`], with no raw secret material: a
/// password appears only as its SHA-256 digest, an OAuth login as the bare
/// kind tag.
#[derive(Clone, PartialEq, Eq)]
enum SessionAuthKey {
    PasswordDigest([u8; 32]),
    OAuth,
}

impl SessionKey {
    fn for_auth(config: &ConnectionConfig, auth: &ImapWireAuth) -> Self {
        let auth_key = match auth {
            ImapWireAuth::Password { password, .. } => {
                let digest = Sha256::digest(password.as_bytes());
                let mut password_digest = [0u8; 32];
                password_digest.copy_from_slice(digest.as_slice());
                SessionAuthKey::PasswordDigest(password_digest)
            }
            ImapWireAuth::OAuth { .. } => SessionAuthKey::OAuth,
        };
        Self {
            host: config.host.clone(),
            port: config.port,
            tls_mode: config.tls_mode,
            pinned_fingerprint: config.pinned_fingerprint,
            username: auth.username().to_string(),
            auth: auth_key,
        }
    }
}

impl fmt::Debug for SessionAuthKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // The digest is a password hash; like every secret here it is
            // never printed.
            Self::PasswordDigest(_) => f.write_str("PasswordDigest(<redacted>)"),
            Self::OAuth => f.write_str("OAuth"),
        }
    }
}

impl fmt::Debug for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionKey")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls_mode", &self.tls_mode)
            .field("pinned_fingerprint", &self.pinned_fingerprint)
            .field("username", &self.username)
            .field("auth", &self.auth)
            .finish()
    }
}

/// An idle authenticated command session and the permit it still occupies.
struct Parked {
    session: Box<dyn PooledSession>,
    permit: OwnedSemaphorePermit,
    parked_at: Instant,
    key: SessionKey,
    generation: u64,
    reaper: Option<tokio::task::JoinHandle<()>>,
}

#[derive(Default)]
struct ParkedSlot {
    entry: Option<Parked>,
    next_generation: u64,
}

fn lock<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Timestamps of the command connection's recent activity. Used to recognise
/// an IDLE notification that merely echoes the client's own write.
#[derive(Default)]
pub struct CommandActivity {
    times: StdMutex<ActivityTimes>,
}

#[derive(Default)]
struct ActivityTimes {
    last_write_at: Option<Instant>,
    last_inbox_examine_at: Option<Instant>,
}

impl CommandActivity {
    /// Stamp "a write command started or finished now".
    pub fn write_touched(&self) {
        lock(&self.times).last_write_at = Some(Instant::now());
    }

    /// Stamp the start of a successful EXAMINE/SELECT of INBOX.
    pub fn inbox_examined(&self, started: Instant) {
        lock(&self.times).last_inbox_examine_at = Some(started);
    }

    pub fn last_write_at(&self) -> Option<Instant> {
        lock(&self.times).last_write_at
    }

    pub fn last_inbox_examine_at(&self) -> Option<Instant> {
        lock(&self.times).last_inbox_examine_at
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DraftsListSnapshot {
    pub mailbox: String,
    pub uidvalidity: u32,
    pub exists: u32,
    pub uid_next: u32,
    pub highest_modseq: Option<u64>,
    pub drafts: Vec<crate::provider::ServerDraft>,
}

/// Cached result of the most recent read-only `EXAMINE` listing of the
/// account's Drafts mailbox, shared across short-lived `ImapProvider`
/// instances so periodic draft polls skip `UID SEARCH` and header fetches
/// when `UIDVALIDITY`, `EXISTS`, `UIDNEXT`, and `HIGHESTMODSEQ` match.
#[derive(Default)]
pub struct DraftsListCache {
    snapshot: StdMutex<Option<DraftsListSnapshot>>,
}

impl DraftsListCache {
    pub(super) fn get_if_unchanged(
        &self,
        mailbox: &str,
        uidvalidity: u32,
        exists: u32,
        uid_next: Option<u32>,
        highest_modseq: Option<u64>,
    ) -> Option<Vec<crate::provider::ServerDraft>> {
        let uid_next = uid_next?;
        let guard = lock(&self.snapshot);
        let cached = guard.as_ref()?;
        (cached.mailbox == mailbox
            && cached.uidvalidity == uidvalidity
            && cached.exists == exists
            && cached.uid_next == uid_next
            && cached.highest_modseq == highest_modseq)
            .then(|| cached.drafts.clone())
    }

    pub(super) fn store(&self, snapshot: DraftsListSnapshot) {
        *lock(&self.snapshot) = Some(snapshot);
    }

    pub fn clear(&self) {
        *lock(&self.snapshot) = None;
    }
}

/// One chunked-backfill round's server UID list, keyed by the mailbox
/// counters it was discovered under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BackfillUidSnapshot {
    pub uidvalidity: i64,
    pub exists: i64,
    pub uidnext: i64,
    pub window: usize,
    pub server_uids: Vec<u32>,
    pub beyond_window: usize,
}

/// Cached server UID lists for chunked mailboxes (Sent / All Mail) whose
/// backfill is still incomplete, shared across short-lived `ImapProvider`
/// instances so backfill rounds 2..n skip `UID SEARCH` while UIDVALIDITY,
/// EXISTS, UIDNEXT and the window all match the round that discovered the
/// list. Any counter move (a new arrival mid-backfill makes EXISTS/UIDNEXT
/// differ) misses the cache and the round re-discovers the list live.
#[derive(Default)]
pub struct BackfillUidCache {
    snapshots: StdMutex<HashMap<String, BackfillUidSnapshot>>,
}

impl BackfillUidCache {
    pub(super) fn get_if_matching(
        &self,
        mailbox: &str,
        uidvalidity: i64,
        exists: i64,
        uidnext: i64,
        window: usize,
    ) -> Option<(Vec<u32>, usize)> {
        let guard = lock(&self.snapshots);
        let cached = guard.get(mailbox)?;
        (cached.uidvalidity == uidvalidity
            && cached.exists == exists
            && cached.uidnext == uidnext
            && cached.window == window)
            .then(|| (cached.server_uids.clone(), cached.beyond_window))
    }

    pub(super) fn store(&self, mailbox: String, snapshot: BackfillUidSnapshot) {
        lock(&self.snapshots).insert(mailbox, snapshot);
    }

    pub(super) fn remove(&self, mailbox: &str) {
        lock(&self.snapshots).remove(mailbox);
    }

    pub fn clear(&self) {
        lock(&self.snapshots).clear();
    }
}

/// How a finished command session returns to the manager's warm slot.
pub struct PoolReturn {
    slot: Arc<StdMutex<ParkedSlot>>,
    key: SessionKey,
}

impl PoolReturn {
    /// Park `session` (and its permit) for the next command checkout, then
    /// release the command role. The slot is filled BEFORE the role lock is
    /// released, so a queued checkout always finds the session instead of
    /// waiting for a second permit that cannot exist.
    pub fn park(self, session: Box<dyn PooledSession>, lease: ConnectionLease) {
        let (permit, role_guard) = lease.into_parts();
        {
            let mut slot = lock(&self.slot);
            slot.next_generation += 1;
            let generation = slot.next_generation;
            let reaper = tokio::runtime::Handle::try_current().ok().map(|runtime| {
                let weak = Arc::downgrade(&self.slot);
                runtime.spawn(reap(weak, generation))
            });
            slot.entry = Some(Parked {
                session,
                permit,
                parked_at: Instant::now(),
                key: self.key,
                generation,
                reaper,
            });
        }
        drop(role_guard);
    }
}

/// Log out the parked session if it is still the one parked as `generation`
/// once [`COMMAND_SESSION_IDLE_TIMEOUT`] has passed.
async fn reap(slot: Weak<StdMutex<ParkedSlot>>, generation: u64) {
    tokio::time::sleep(COMMAND_SESSION_IDLE_TIMEOUT).await;
    let Some(slot) = slot.upgrade() else {
        return;
    };
    let parked = {
        let mut slot = lock(&slot);
        match slot.entry.as_ref() {
            Some(entry) if entry.generation == generation => slot.entry.take(),
            _ => None,
        }
    };
    if let Some(mut parked) = parked {
        let _ = tokio::time::timeout(IDLE_COMMAND_TIMEOUT, parked.session.logout()).await;
        // Dropping `parked` returns its permit.
    }
}

/// A command session checked out of the manager: freshly dialed or reused.
pub struct CommandCheckout {
    pub session: Box<dyn PooledSession>,
    pub lease: ConnectionLease,
    /// Hand the session back through this when it is still reusable.
    pub pool: PoolReturn,
    /// The session came from the warm slot, so its capabilities are cached.
    pub reused: bool,
}

/// The two connection roles, so a caller names which slot it is taking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionRole {
    /// The single long-lived connection that idles on INBOX.
    Idle,
    /// The connection that runs commands (one at a time).
    Command,
}

/// A reserved connection slot. Holding this proves one of the account's two
/// permits is taken; dropping it frees the slot. Each reservation also holds
/// its role's exclusive lock for its lifetime.
pub struct ConnectionLease {
    #[cfg_attr(
        all(desktop, not(test)),
        expect(dead_code, reason = "read only by tests through `role()`")
    )]
    role: ConnectionRole,
    _permit: OwnedSemaphorePermit,
    _role_guard: tokio::sync::OwnedMutexGuard<()>,
}

impl ConnectionLease {
    #[cfg(test)]
    pub fn role(&self) -> ConnectionRole {
        self.role
    }

    /// Split into the permit and the role guard, so a parked session can keep
    /// the permit while the role is released.
    fn into_parts(self) -> (OwnedSemaphorePermit, tokio::sync::OwnedMutexGuard<()>) {
        (self._permit, self._role_guard)
    }
}

impl ImapConnectionManager {
    /// At most `MAX_CONNECTIONS` live connections per account.
    pub const MAX_CONNECTIONS: usize = 2;

    pub fn new(config: ConnectionConfig) -> Self {
        Self {
            config,
            connections: Arc::new(Semaphore::new(Self::MAX_CONNECTIONS)),
            command_lock: Arc::new(Mutex::new(())),
            idle_lock: Arc::new(Mutex::new(())),
            on_auth_rejected: None,
            parked: Arc::default(),
            activity: Arc::default(),
            drafts_list_cache: Arc::default(),
            backfill_uid_cache: Arc::default(),
            dialer: Arc::new(TlsDialer),
        }
    }

    /// Replace how command sessions are dialed (tests script the wire).
    #[cfg(test)]
    pub(super) fn with_dialer(mut self, dialer: Arc<dyn Dialer>) -> Self {
        self.dialer = dialer;
        self
    }

    /// The command connection's activity timestamps, shared by every clone.
    pub fn activity(&self) -> Arc<CommandActivity> {
        self.activity.clone()
    }

    /// The cached Drafts mailbox listing, shared across short-lived providers.
    pub(super) fn drafts_list_cache(&self) -> Arc<DraftsListCache> {
        self.drafts_list_cache.clone()
    }

    /// The cached chunked-backfill UID lists, shared across short-lived
    /// providers.
    pub(super) fn backfill_uid_cache(&self) -> Arc<BackfillUidCache> {
        self.backfill_uid_cache.clone()
    }

    /// Drop the parked command session, if any, returning its permit. Called
    /// when the server rejects the credentials, so a rejected login never
    /// keeps a connection.
    pub fn close_parked(&self) {
        let parked = lock(&self.parked).entry.take();
        if let Some(mut parked) = parked {
            if let Some(reaper) = parked.reaper.take() {
                reaper.abort();
            }
        }
    }

    /// Registers the callback run when a server rejects this account's login.
    pub fn with_auth_rejected_hook(mut self, hook: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.on_auth_rejected = Some(hook);
        self
    }

    /// Reports `error` to the auth-rejected hook when it is a credential
    /// rejection (not a transient failure, and not a certificate change).
    pub fn note_error(&self, error: &ProviderError) {
        if matches!(error, ProviderError::ReauthenticationRequired(_)) {
            self.close_parked();
            self.drafts_list_cache.clear();
            self.backfill_uid_cache.clear();
            if let Some(hook) = &self.on_auth_rejected {
                hook();
            }
        }
    }

    /// Use current server settings while retaining this account's shared connection limits.
    pub fn with_config(&self, config: ConnectionConfig) -> Self {
        if config.host != self.config.host
            || config.port != self.config.port
            || config.tls_mode != self.config.tls_mode
        {
            self.drafts_list_cache.clear();
            self.backfill_uid_cache.clear();
        }
        Self {
            config,
            ..self.clone()
        }
    }

    /// Reserve the single slot for `role`. Await the role lock before taking
    /// a global permit so a queued reservation cannot block the other role.
    /// Returns a lease whose drop frees the slot and the role lock.
    pub async fn reserve(&self, role: ConnectionRole) -> ConnectionLease {
        let role_guard = match role {
            ConnectionRole::Command => self.command_lock.clone().lock_owned().await,
            ConnectionRole::Idle => self.idle_lock.clone().lock_owned().await,
        };
        // A permit cannot error unless the semaphore is closed, which we never
        // do; `expect` documents that invariant.
        let permit = self
            .connections
            .clone()
            .acquire_owned()
            .await
            .expect("connection semaphore is never closed");
        ConnectionLease {
            role,
            _permit: permit,
            _role_guard: role_guard,
        }
    }

    /// How many of the two slots are free right now (test/diagnostic view).
    #[cfg(test)]
    pub fn available_slots(&self) -> usize {
        self.connections.available_permits()
    }

    /// Reserve a slot and open an authenticated session on it. The returned
    /// lease must be held for as long as the session is alive so the slot
    /// stays accounted for. (No live caller in Slice 1 — Slice 2's account
    /// setup is the first to construct a real session.)
    pub async fn connect_leased(
        &self,
        role: ConnectionRole,
        username: &str,
        password: &str,
    ) -> Result<(ConnectedSession, ConnectionLease), ProviderError> {
        self.connect_leased_with_auth(
            role,
            &ImapWireAuth::Password {
                username: username.to_string(),
                password: password.to_string(),
            },
        )
        .await
    }

    /// [`connect_leased`](Self::connect_leased) with either credential kind.
    /// For OAuth the token is used for the SASL exchange only; it is not
    /// retained by the manager (see [`SessionKey`]).
    pub async fn connect_leased_with_auth(
        &self,
        role: ConnectionRole,
        auth: &ImapWireAuth,
    ) -> Result<(ConnectedSession, ConnectionLease), ProviderError> {
        let lease = self.reserve(role).await;
        let session = connect_with_auth(&self.config, auth)
            .await
            .inspect_err(|error| self.note_error(error))?;
        Ok((session, lease))
    }

    /// Check out the account's command session: the warm one when it is still
    /// fresh, matches this login, and answers `NOOP`; otherwise a newly dialed
    /// one. Takes the command role first (as every command does), and a reused
    /// session brings its own permit, so no second permit is ever requested
    /// (the IDLE connection may be holding the other one).
    #[cfg(test)]
    pub(super) async fn checkout_command(
        &self,
        username: &str,
        password: &str,
    ) -> Result<CommandCheckout, ProviderError> {
        self.checkout_command_with_auth(&ImapWireAuth::Password {
            username: username.to_string(),
            password: password.to_string(),
        })
        .await
    }

    /// [`checkout_command`](Self::checkout_command) with either credential
    /// kind. A parked OAuth session is reused for the same endpoint +
    /// username + OAuth kind regardless of token rotation (the token itself
    /// is never stored in the session key); a parked password session still
    /// requires the identical password digest.
    pub(super) async fn checkout_command_with_auth(
        &self,
        auth: &ImapWireAuth,
    ) -> Result<CommandCheckout, ProviderError> {
        let role_guard = self.command_lock.clone().lock_owned().await;
        let key = SessionKey::for_auth(&self.config, auth);
        let pool = || PoolReturn {
            slot: self.parked.clone(),
            key: key.clone(),
        };
        let parked = lock(&self.parked).entry.take();
        if let Some(mut parked) = parked {
            if let Some(reaper) = parked.reaper.take() {
                reaper.abort();
            }
            let usable =
                parked.key == key && parked.parked_at.elapsed() < COMMAND_SESSION_IDLE_TIMEOUT;
            if usable {
                let alive = tokio::time::timeout(IDLE_COMMAND_TIMEOUT, parked.session.noop())
                    .await
                    .is_ok_and(|result| result.is_ok());
                if alive {
                    return Ok(CommandCheckout {
                        session: parked.session,
                        lease: ConnectionLease {
                            role: ConnectionRole::Command,
                            _permit: parked.permit,
                            _role_guard: role_guard,
                        },
                        pool: pool(),
                        reused: true,
                    });
                }
            }
            // Stale, mismatched or dead: free its permit before dialing anew.
            drop(parked);
        }
        let permit = self
            .connections
            .clone()
            .acquire_owned()
            .await
            .expect("connection semaphore is never closed");
        let session = self
            .dialer
            .dial_with_auth(&self.config, auth)
            .await
            .inspect_err(|error| self.note_error(error))?;
        Ok(CommandCheckout {
            session,
            lease: ConnectionLease {
                role: ConnectionRole::Command,
                _permit: permit,
                _role_guard: role_guard,
            },
            pool: pool(),
            reused: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            host: "127.0.0.1".into(),
            port: 11143,
            tls_mode: TlsMode::StartTls,
            pinned_fingerprint: None,
        }
    }

    #[test]
    fn the_cap_is_two_connections_per_account() {
        assert_eq!(ImapConnectionManager::MAX_CONNECTIONS, 2);
        let mgr = ImapConnectionManager::new(config());
        assert_eq!(mgr.available_slots(), 2);
    }

    #[tokio::test]
    async fn two_leases_exhaust_the_cap_and_a_third_waits() {
        let mgr = ImapConnectionManager::new(config());
        let idle = mgr.reserve(ConnectionRole::Idle).await;
        let cmd = mgr.reserve(ConnectionRole::Command).await;
        assert_eq!(mgr.available_slots(), 0);
        assert_eq!(idle.role(), ConnectionRole::Idle);
        assert_eq!(cmd.role(), ConnectionRole::Command);

        // A third reservation cannot proceed while both slots are held.
        let third = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            mgr.reserve(ConnectionRole::Command),
        )
        .await;
        assert!(third.is_err(), "third connection must block at the 2-cap");

        // Dropping one frees exactly one slot.
        drop(cmd);
        assert_eq!(mgr.available_slots(), 1);
        let _third = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            mgr.reserve(ConnectionRole::Command),
        )
        .await
        .expect("a freed slot lets the next reservation through");
    }

    #[tokio::test]
    async fn commands_serialize_one_at_a_time() {
        let mgr = ImapConnectionManager::new(config());
        // First command lease holds the command lock.
        let first = mgr.reserve(ConnectionRole::Command).await;
        // A second command reservation must wait on the command lock even
        // though a slot is free (only one command runs at a time).
        let second = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            mgr.reserve(ConnectionRole::Command),
        )
        .await;
        assert!(second.is_err(), "a second command must wait for the first");
        drop(first);
        // Now it proceeds.
        let _second = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            mgr.reserve(ConnectionRole::Command),
        )
        .await
        .expect("the command lock is released when the first command's lease drops");
    }

    #[tokio::test]
    async fn an_idle_lease_does_not_block_a_command_lease() {
        let mgr = ImapConnectionManager::new(config());
        let _idle = mgr.reserve(ConnectionRole::Idle).await;
        // The command slot is independent of the idle one: a command lease is
        // immediately available alongside the idle connection.
        let _cmd = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            mgr.reserve(ConnectionRole::Command),
        )
        .await
        .expect("the one idle + one command pairing is the intended steady state");
    }

    #[tokio::test]
    async fn queued_reservations_are_exclusive_per_role_and_leave_the_other_slot_free() {
        for (role, other_role) in [
            (ConnectionRole::Command, ConnectionRole::Idle),
            (ConnectionRole::Idle, ConnectionRole::Command),
        ] {
            let mgr = ImapConnectionManager::new(config());
            let first = mgr.reserve(role).await;
            let queued = mgr.reserve(role);
            tokio::pin!(queued);

            assert!(
                futures::poll!(&mut queued).is_pending(),
                "a second {role:?} must wait"
            );
            assert_eq!(
                mgr.available_slots(),
                1,
                "a queued {role:?} must not take a permit"
            );
            let other = tokio::time::timeout(
                std::time::Duration::from_millis(50),
                mgr.reserve(other_role),
            )
            .await
            .expect("a queued reservation must leave the other role's slot free");
            assert_eq!(mgr.available_slots(), 0);

            drop(first);
            let next = tokio::time::timeout(std::time::Duration::from_millis(50), &mut queued)
                .await
                .expect("dropping a lease releases its role for the queued reservation");
            assert_eq!(next.role(), role);
            assert_eq!(mgr.available_slots(), 0);
            drop(next);
            drop(other);
            assert_eq!(mgr.available_slots(), 2);
        }
    }

    #[tokio::test]
    async fn cancelling_a_queued_reservation_does_not_leak_a_slot_or_role_lock() {
        for role in [ConnectionRole::Command, ConnectionRole::Idle] {
            let mgr = ImapConnectionManager::new(config());
            let first = mgr.reserve(role).await;
            {
                let queued = mgr.reserve(role);
                tokio::pin!(queued);
                assert!(futures::poll!(&mut queued).is_pending());
            }
            assert_eq!(mgr.available_slots(), 1);
            drop(first);
            let replacement =
                tokio::time::timeout(std::time::Duration::from_millis(50), mgr.reserve(role))
                    .await
                    .expect("cancelling a waiter must leave the role available");
            drop(replacement);
            assert_eq!(mgr.available_slots(), 2);
        }
    }

    // Optional live integration coverage against the Dovecot test container.
    //
    // GATED on `DOVECOT_TEST_FP` so the default `cargo test` never needs
    // docker: when the env var is unset the test returns immediately (a clean
    // skip). To run it:
    //   scripts/dovecot-test-server.sh up
    //   DOVECOT_TEST_FP="$(scripts/dovecot-test-server.sh fingerprint)" \
    //     cargo test --lib provider::imap::connection::tests::live_ -- --nocapture
    // The pin is read from the env (never hardcoded; the cert regenerates when
    // the container is recreated). This proves the whole real path end to end:
    // STARTTLS over a stream we upgrade, the pinning verifier accepting the
    // live self-signed cert, LOGIN over TLS, and SELECT INBOX.
    #[tokio::test]
    async fn live_starttls_pin_login_select_against_dovecot() {
        use super::super::session::ImapSession;
        let Ok(fp_str) = std::env::var("DOVECOT_TEST_FP") else {
            eprintln!("skipping: DOVECOT_TEST_FP not set (Dovecot container absent)");
            return;
        };
        let fp = super::super::tls::parse_sha256_fingerprint(&fp_str)
            .expect("DOVECOT_TEST_FP must be a 64-hex-digit SHA-256 fingerprint");
        let cfg = ConnectionConfig {
            host: "127.0.0.1".into(),
            port: 11143,
            tls_mode: TlsMode::StartTls,
            pinned_fingerprint: Some(fp),
        };
        let mgr = ImapConnectionManager::new(cfg);
        let (mut session, _lease) = match mgr
            .connect_leased(
                ConnectionRole::Command,
                "test@threestrands.test",
                "testpassword",
            )
            .await
        {
            Ok(pair) => pair,
            Err(e) => panic!(
                "STARTTLS + pinned TLS + LOGIN should succeed against the live container: {e:?}"
            ),
        };
        let status = session.select("INBOX").await.expect("SELECT INBOX");
        // The container's INBOX has UID counters; just prove we read them.
        assert!(
            status.uid_validity.is_some(),
            "INBOX should report UIDVALIDITY"
        );
        let _ = session.logout().await;
    }

    // The wrong pin must be rejected against the LIVE server too, not only in
    // the unit test — proving the pinning verifier is wired into the real
    // handshake. Also gated on the container being present.
    #[tokio::test]
    async fn live_wrong_pin_is_rejected_by_the_real_handshake() {
        if std::env::var("DOVECOT_TEST_FP").is_err() {
            eprintln!("skipping: DOVECOT_TEST_FP not set (Dovecot container absent)");
            return;
        }
        let cfg = ConnectionConfig {
            host: "127.0.0.1".into(),
            port: 11143,
            tls_mode: TlsMode::StartTls,
            pinned_fingerprint: Some(Sha256Fingerprint::from_bytes([0xAB; 32])),
        };
        let err = match connect(&cfg, "test@threestrands.test", "testpassword").await {
            Ok(_) => panic!("a wrong pin must reject the live TLS handshake, never LOGIN"),
            Err(err) => err,
        };
        // The handshake failure surfaces as a certificate change, never as a
        // successful connection.
        assert!(
            matches!(err, ProviderError::CertificateChanged(_)),
            "wrong-pin rejection should be a certificate change, got {err:?}"
        );
    }

    /// A local implicit-TLS server with a fresh self-signed certificate, its
    /// fingerprint, and a log of whether any bytes arrived after the handshake.
    async fn self_signed_server() -> (u16, Sha256Fingerprint, tokio::task::JoinHandle<bool>) {
        use tokio::io::AsyncReadExt;
        let (acceptor, fingerprint) = crate::test_util::self_signed_acceptor("127.0.0.1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let Ok(mut tls) = acceptor.accept(tcp).await else {
                return false;
            };
            let mut byte = [0u8; 1];
            matches!(tls.read(&mut byte).await, Ok(n) if n > 0)
        });
        (port, fingerprint, server)
    }

    #[tokio::test]
    async fn a_changed_certificate_is_reported_as_such_before_login() {
        let (port, actual, server) = self_signed_server().await;
        let pinned = Sha256Fingerprint::from_bytes([0xAB; 32]);
        let cfg = ConnectionConfig {
            host: "127.0.0.1".into(),
            port,
            tls_mode: TlsMode::Implicit,
            pinned_fingerprint: Some(pinned),
        };
        let err = match connect(&cfg, "user", "secret").await {
            Ok(_) => panic!("a wrong pin must never connect"),
            Err(err) => err,
        };
        match &err {
            ProviderError::CertificateChanged(detail) => {
                assert!(detail.contains(&format!("127.0.0.1:{port}")), "{detail}");
                assert!(detail.contains(&actual.to_hex()), "{detail}");
            }
            other => panic!("expected CertificateChanged, got {other:?}"),
        }
        assert!(
            err.requires_reauthentication(),
            "the account pauses for review"
        );
        assert!(
            !err.retry_mutation(),
            "a changed certificate is never retried blindly"
        );
        assert!(!server.await.unwrap(), "no LOGIN bytes reached the server");
    }

    // -----------------------------------------------------------------------
    // OAuth SASL: pure payload builders, authenticator stepping, mechanism
    // selection, Debug redaction, and the pool key (no raw tokens).
    // -----------------------------------------------------------------------

    #[test]
    fn xoauth2_payload_is_exact() {
        let payload = build_xoauth2_payload("user@example.com", "tok123").unwrap();
        assert_eq!(
            payload,
            b"user=user@example.com\x01auth=Bearer tok123\x01\x01".to_vec()
        );
    }

    #[test]
    fn oauthbearer_payload_is_exact_with_host_and_port() {
        let payload =
            build_oauthbearer_payload("user@example.com", "outlook.office365.com", 993, "tok")
                .unwrap();
        assert_eq!(
            payload,
            b"n,a=user@example.com,\x01host=outlook.office365.com\x01port=993\x01auth=Bearer tok\x01\x01"
                .to_vec()
        );
    }

    #[test]
    fn oauthbearer_escapes_comma_and_equals_per_rfc5801() {
        // ',' -> =2C and '=' -> =3D in the authorization identity.
        assert_eq!(
            escape_oauthbearer_username("a,b=c@x.example"),
            "a=2Cb=3Dc@x.example"
        );
        // Single pass: the '=' of an escape is never re-escaped, and a literal
        // "=2C" in the input becomes "=3D2C" (its '=' escaped, "2C" untouched).
        assert_eq!(escape_oauthbearer_username("=,"), "=3D=2C");
        assert_eq!(escape_oauthbearer_username("a=2C,b"), "a=3D2C=2Cb");
        let payload =
            build_oauthbearer_payload("a,b=c@x.example", "h.example", 143, "tok").unwrap();
        assert!(
            payload.starts_with(b"n,a=a=2Cb=3Dc@x.example,\x01"),
            "escaped identity first: {:?}",
            String::from_utf8_lossy(&payload)
        );
    }

    #[test]
    fn payload_builders_reject_control_characters_without_leaking_the_token() {
        const TOKEN: &str = "SECRETTOKEN";
        for bad in ["\r", "\n", "\0", "\x01"] {
            // In the username, the token, and (OAUTHBEARER) the host.
            let bad_user = format!("us{bad}er@example.com");
            let bad_token = format!("{bad}{TOKEN}");
            let bad_host = format!("ho{bad}st.example");
            for err in [
                build_xoauth2_payload(&bad_user, TOKEN).unwrap_err(),
                build_xoauth2_payload("user@example.com", &bad_token).unwrap_err(),
                build_oauthbearer_payload(&bad_user, "h.example", 993, TOKEN).unwrap_err(),
                build_oauthbearer_payload("user@example.com", &bad_host, 993, TOKEN).unwrap_err(),
                build_oauthbearer_payload("user@example.com", "h.example", 993, &bad_token)
                    .unwrap_err(),
                build_sasl_payload(
                    ImapSaslMechanism::XOAuth2,
                    "user@example.com",
                    "h.example",
                    993,
                    &bad_token,
                )
                .unwrap_err(),
            ] {
                assert!(
                    matches!(err, ProviderError::InvalidOperation(_)),
                    "control char {bad:?} must be an invalid operation, got {err:?}"
                );
                assert!(
                    !err.to_string().contains(TOKEN),
                    "rejection must never echo the token: {err}"
                );
                assert!(
                    !format!("{err:?}").contains(TOKEN),
                    "rejection Debug must never echo the token: {err:?}"
                );
            }
        }
        // Empty fields are refused too (and echo nothing).
        for err in [
            build_xoauth2_payload("", TOKEN).unwrap_err(),
            build_xoauth2_payload("user@example.com", "").unwrap_err(),
            build_oauthbearer_payload("user@example.com", "", 993, TOKEN).unwrap_err(),
            validate_oauth_inputs("user@example.com", "h.example", "").unwrap_err(),
        ] {
            assert!(matches!(err, ProviderError::InvalidOperation(_)), "{err:?}");
            assert!(!err.to_string().contains(TOKEN), "{err}");
        }
    }

    #[test]
    fn wire_auth_debug_redacts_both_secrets() {
        let password = ImapWireAuth::password("user@example.com", "hunter2-secret");
        let shown = format!("{password:?}");
        assert!(shown.contains("user@example.com"), "{shown}");
        assert!(
            !shown.contains("hunter2"),
            "password leaked in Debug: {shown}"
        );
        assert!(shown.contains("<redacted>"), "{shown}");

        let oauth = ImapWireAuth::oauth("user@example.com", "ya29-token-value");
        let shown = format!("{oauth:?}");
        assert!(shown.contains("user@example.com"), "{shown}");
        assert!(!shown.contains("ya29"), "token leaked in Debug: {shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
    }

    #[test]
    fn authenticator_emits_the_payload_once_then_only_termination() {
        use async_imap::Authenticator as _;
        for (mechanism, termination) in [
            (ImapSaslMechanism::XOAuth2, Vec::<u8>::new()),
            (ImapSaslMechanism::OAuthBearer, b"\x01".to_vec()),
        ] {
            let payload =
                build_sasl_payload(mechanism, "user@example.com", "h.example", 993, "tok").unwrap();
            let mut auth = OAuthAuthenticator {
                mechanism,
                payload: payload.clone(),
                step: 0,
            };
            // Step 0: the payload, exactly once.
            assert_eq!(auth.process(b""), payload, "{mechanism:?} step 0");
            // Every later step: termination only — a challenge-looping server
            // can never coax a second copy of the token out.
            for _ in 0..3 {
                let response = auth.process(b"some challenge");
                assert_eq!(response, termination, "{mechanism:?} capped step");
                assert!(
                    !response.windows(3).any(|w| w == b"tok"),
                    "{mechanism:?} must never re-emit the token"
                );
            }
        }
    }

    #[test]
    fn mechanism_selection_prefers_oauthbearer_and_ignores_the_rest() {
        assert_eq!(
            ImapSaslMechanism::select(["XOAUTH2", "OAUTHBEARER"]),
            Some(ImapSaslMechanism::OAuthBearer)
        );
        assert_eq!(
            ImapSaslMechanism::select(["OAUTHBEARER", "XOAUTH2"]),
            Some(ImapSaslMechanism::OAuthBearer)
        );
        assert_eq!(
            ImapSaslMechanism::select(["xoauth2"]),
            Some(ImapSaslMechanism::XOAuth2)
        );
        assert_eq!(
            ImapSaslMechanism::select(["plain", "Login"]),
            None,
            "no OAuth mechanism advertised"
        );
        assert_eq!(ImapSaslMechanism::select([] as [&str; 0]), None);
        // Mechanism names for the wire.
        assert_eq!(ImapSaslMechanism::OAuthBearer.as_str(), "OAUTHBEARER");
        assert_eq!(ImapSaslMechanism::XOAuth2.as_str(), "XOAUTH2");
    }

    #[test]
    fn collect_auth_mechanisms_tolerates_non_ascii_tokens() {
        // `é` is two bytes, so byte index 5 of "ééé…" falls inside the third
        // character: the old `token[..5]` slice panicked on this untrusted
        // server text. The byte-prefix check must skip such tokens silently
        // while still extracting the genuine ASCII mechanisms.
        let mut advertised = Vec::new();
        collect_auth_mechanisms(
            "* CAPABILITY IMAP4rev1 ééé éééAUTH=XOAUTH2 AUTH=OAUTHBEARER auth=plain",
            &mut advertised,
        );
        assert_eq!(
            advertised,
            ["OAUTHBEARER".to_string(), "plain".to_string()],
            "non-ASCII tokens are skipped, real AUTH= mechanisms extracted"
        );

        let mut advertised = Vec::new();
        collect_auth_mechanisms("* CAPABILITY éééonly", &mut advertised);
        assert!(
            advertised.is_empty(),
            "no mechanism, and no panic: {advertised:?}"
        );
    }

    #[test]
    fn oauth_session_keys_never_store_the_token() {
        let cfg = config();
        let oauth_a = SessionKey::for_auth(&cfg, &ImapWireAuth::oauth("user@example.com", "tok-A"));
        let oauth_b = SessionKey::for_auth(&cfg, &ImapWireAuth::oauth("user@example.com", "tok-B"));
        // Rotation reuses the parked session: the key is endpoint + username +
        // auth kind, and carries no token material to compare.
        assert_eq!(oauth_a, oauth_b, "OAuth keys must not depend on the token");
        assert_eq!(oauth_a.auth, SessionAuthKey::OAuth);

        let password =
            SessionKey::for_auth(&cfg, &ImapWireAuth::password("user@example.com", "hunter2"));
        assert_ne!(
            oauth_a, password,
            "OAuth and password logins never share a session"
        );
        // Password keys still distinguish passwords by digest.
        let password2 =
            SessionKey::for_auth(&cfg, &ImapWireAuth::password("user@example.com", "hunter3"));
        assert_ne!(password, password2);
        assert_eq!(
            password,
            SessionKey::for_auth(&cfg, &ImapWireAuth::password("user@example.com", "hunter2"))
        );
    }

    // -----------------------------------------------------------------------
    // OAuth SASL over the wire: scripted in-process implicit-TLS IMAP server.
    // Every test asserts BOTH the client outcome and the exact lines that
    // reached the server, so a vacuous pass is impossible.
    // -----------------------------------------------------------------------

    const OAUTH_USER: &str = "user@example.com";
    const OAUTH_TOKEN: &str = "oauth-token-value";

    #[derive(Clone, Copy, PartialEq)]
    enum ImapAuthOutcome {
        Accept,
        RejectNo,
        ErrorChallenge,
        GarbageChallenge,
    }

    fn b64_decode(line: &str) -> Vec<u8> {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        STANDARD
            .decode(line)
            .expect("client must send valid base64")
    }

    fn b64_encode(bytes: &[u8]) -> String {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        STANDARD.encode(bytes)
    }

    type RecordedLines = Arc<std::sync::Mutex<Vec<String>>>;

    fn recorded(lines: &RecordedLines) -> Vec<String> {
        lines.lock().unwrap().clone()
    }

    async fn finish_server(task: tokio::task::JoinHandle<()>) {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), task).await;
    }

    /// Implicit-TLS server: greeting, `CAPABILITY` advertising `caps`, then
    /// `AUTHENTICATE` answered per `outcome`. Records every received line.
    async fn scripted_imap_server(
        caps: &str,
        outcome: ImapAuthOutcome,
    ) -> (
        u16,
        Sha256Fingerprint,
        RecordedLines,
        tokio::task::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (acceptor, fingerprint) = crate::test_util::self_signed_acceptor("127.0.0.1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: RecordedLines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = lines.clone();
        let caps = caps.to_string();
        let task = tokio::spawn(async move {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let mut s = tokio::io::BufReader::new(tls);
            if s.write_all(b"* OK fake ready\r\n").await.is_err() {
                return;
            }
            let mut line = String::new();
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                recorded.lock().unwrap().push(trimmed.clone());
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
                                "* CAPABILITY IMAP4rev1 {caps}\r\n{tag} OK CAPABILITY completed\r\n"
                            )
                            .as_bytes(),
                        )
                        .await;
                } else if upper.contains("AUTHENTICATE") {
                    if s.write_all(b"+ \r\n").await.is_err() {
                        return;
                    }
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    recorded
                        .lock()
                        .unwrap()
                        .push(line.trim_end_matches(['\r', '\n']).to_string());
                    match outcome {
                        ImapAuthOutcome::Accept => {
                            let _ = s
                                .write_all(format!("{tag} OK authenticated\r\n").as_bytes())
                                .await;
                        }
                        ImapAuthOutcome::RejectNo => {
                            let _ = s
                                .write_all(
                                    format!(
                                        "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n"
                                    )
                                    .as_bytes(),
                                )
                                .await;
                        }
                        ImapAuthOutcome::ErrorChallenge => {
                            if s.write_all(b"+ \r\n").await.is_err() {
                                return;
                            }
                            line.clear();
                            if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            recorded
                                .lock()
                                .unwrap()
                                .push(line.trim_end_matches(['\r', '\n']).to_string());
                            let _ = s
                                .write_all(
                                    format!(
                                        "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n"
                                    )
                                    .as_bytes(),
                                )
                                .await;
                        }
                        ImapAuthOutcome::GarbageChallenge => {
                            let _ = s.write_all(b"+ !!!not-base64!!!\r\n").await;
                        }
                    }
                }
            }
        });
        (port, fingerprint, lines, task)
    }

    fn oauth_config(port: u16, pin: Sha256Fingerprint) -> ConnectionConfig {
        ConnectionConfig {
            host: "127.0.0.1".into(),
            port,
            tls_mode: TlsMode::Implicit,
            pinned_fingerprint: Some(pin),
        }
    }

    async fn connect_oauth_timed(
        cfg: &ConnectionConfig,
        auth: &ImapWireAuth,
    ) -> Result<ConnectedSession, ProviderError> {
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            connect_with_auth(cfg, auth),
        )
        .await
        .expect("OAuth login must not hang")
    }

    fn assert_no_token_leak(err: &ProviderError, payload: &[u8]) {
        let shown = format!("{err} | {err:?}");
        assert!(
            !shown.contains(OAUTH_TOKEN),
            "token leaked into error: {shown}"
        );
        assert!(
            !shown.contains(&b64_encode(payload)),
            "base64 payload leaked into error: {shown}"
        );
    }

    /// The base64 SASL payload line the server received after AUTHENTICATE,
    /// and the line after it (the error termination), when present.
    fn payload_and_next(seen: &[String]) -> (String, Option<String>) {
        let at = seen
            .iter()
            .position(|l| l.contains("AUTHENTICATE"))
            .expect("server must see AUTHENTICATE");
        let payload = seen.get(at + 1).expect("payload line").clone();
        (payload, seen.get(at + 2).cloned())
    }

    #[tokio::test]
    async fn xoauth2_authenticates_over_implicit_tls() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=XOAUTH2", ImapAuthOutcome::Accept).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let session = connect_oauth_timed(&cfg, &auth)
            .await
            .expect("XOAUTH2 login succeeds");
        drop(session);
        finish_server(server).await;

        let seen = recorded(&lines);
        assert!(
            seen.iter().any(|l| l.contains("AUTHENTICATE XOAUTH2")),
            "{seen:?}"
        );
        assert!(
            !seen.iter().any(|l| l.contains(" LOGIN")),
            "OAuth must not fall back to password LOGIN: {seen:?}"
        );
        let (payload_line, _) = payload_and_next(&seen);
        assert_eq!(
            b64_decode(&payload_line),
            build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap()
        );
    }

    #[tokio::test]
    async fn oauthbearer_is_preferred_when_both_mechanisms_are_advertised() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=XOAUTH2 AUTH=OAUTHBEARER", ImapAuthOutcome::Accept).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let session = connect_oauth_timed(&cfg, &auth)
            .await
            .expect("OAUTHBEARER login succeeds");
        drop(session);
        finish_server(server).await;

        let seen = recorded(&lines);
        assert!(
            seen.iter().any(|l| l.contains("AUTHENTICATE OAUTHBEARER")),
            "standard mechanism preferred: {seen:?}"
        );
        assert!(
            !seen.iter().any(|l| l.contains("AUTHENTICATE XOAUTH2")),
            "XOAUTH2 must not be attempted when OAUTHBEARER is offered: {seen:?}"
        );
        let (payload_line, _) = payload_and_next(&seen);
        assert_eq!(
            b64_decode(&payload_line),
            build_oauthbearer_payload(OAUTH_USER, "127.0.0.1", port, OAUTH_TOKEN).unwrap()
        );
    }

    #[tokio::test]
    async fn xoauth2_error_challenge_terminates_empty_and_reauths_without_leaking() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=XOAUTH2", ImapAuthOutcome::ErrorChallenge).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("an error challenge must fail the login"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            matches!(err, ProviderError::ReauthenticationRequired(_)),
            "tagged NO after termination is a credential rejection, got {err:?}"
        );
        let payload = build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap();
        assert_no_token_leak(&err, &payload);
        let seen = recorded(&lines);
        let (payload_line, termination) = payload_and_next(&seen);
        assert_eq!(b64_decode(&payload_line), payload);
        assert_eq!(
            termination.as_deref(),
            Some(""),
            "XOAUTH2 error termination is an empty line: {seen:?}"
        );
    }

    #[tokio::test]
    async fn oauthbearer_error_challenge_terminates_with_single_x01() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=OAUTHBEARER", ImapAuthOutcome::ErrorChallenge).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("an error challenge must fail the login"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            matches!(err, ProviderError::ReauthenticationRequired(_)),
            "got {err:?}"
        );
        let payload =
            build_oauthbearer_payload(OAUTH_USER, "127.0.0.1", port, OAUTH_TOKEN).unwrap();
        assert_no_token_leak(&err, &payload);
        let seen = recorded(&lines);
        let (payload_line, termination) = payload_and_next(&seen);
        assert_eq!(b64_decode(&payload_line), payload);
        assert_eq!(
            termination.as_deref(),
            Some("AQ=="),
            "OAUTHBEARER error termination is base64 of \\x01: {seen:?}"
        );
    }

    #[tokio::test]
    async fn plain_auth_rejection_maps_to_reauth_without_leaking() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=XOAUTH2", ImapAuthOutcome::RejectNo).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("a rejected token must fail the login"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            matches!(err, ProviderError::ReauthenticationRequired(_)),
            "AUTHENTICATIONFAILED is a credential rejection, got {err:?}"
        );
        assert_no_token_leak(
            &err,
            &build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap(),
        );
        assert!(recorded(&lines).iter().any(|l| l.contains("AUTHENTICATE")));
    }

    #[tokio::test]
    async fn garbage_challenge_reauths_without_echoing_server_text() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=XOAUTH2", ImapAuthOutcome::GarbageChallenge).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("a malformed challenge must fail the login"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            matches!(err, ProviderError::ReauthenticationRequired(_)),
            "malformed SASL challenge is a credential rejection, got {err:?}"
        );
        let shown = format!("{err} | {err:?}");
        assert!(
            !shown.contains("not-base64"),
            "server challenge text must not be echoed: {shown}"
        );
        assert_no_token_leak(
            &err,
            &build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap(),
        );
        assert!(recorded(&lines).iter().any(|l| l.contains("AUTHENTICATE")));
    }

    #[tokio::test]
    async fn unsupported_mechanism_is_refused_before_any_authenticate() {
        let (port, pin, lines, server) =
            scripted_imap_server("AUTH=PLAIN", ImapAuthOutcome::Accept).await;
        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("no advertised OAuth mechanism must refuse the login"),
            Err(e) => e,
        };
        finish_server(server).await;

        match &err {
            ProviderError::InvalidOperation(message) => {
                assert!(message.contains("OAUTHBEARER"), "{message}");
                assert!(message.contains("XOAUTH2"), "{message}");
            }
            other => panic!("unsupported mechanism is a clear invalid operation, got {other:?}"),
        }
        let seen = recorded(&lines);
        assert!(
            seen.iter().any(|l| l.contains("CAPABILITY")),
            "capability was checked: {seen:?}"
        );
        assert!(
            !seen
                .iter()
                .any(|l| l.contains("AUTHENTICATE") || l.contains(" LOGIN")),
            "no credential command may be sent: {seen:?}"
        );
    }

    #[tokio::test]
    async fn missing_starttls_is_refused_before_any_credential() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        // Plaintext server that does NOT offer STARTTLS.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: RecordedLines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = lines.clone();
        let server = tokio::spawn(async move {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let mut s = tokio::io::BufReader::new(tcp);
            if s.write_all(b"* OK ready\r\n").await.is_err() {
                return;
            }
            let mut line = String::new();
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                rec.lock().unwrap().push(trimmed.clone());
                if trimmed.to_ascii_uppercase().contains("STARTTLS") {
                    let tag = trimmed
                        .split_whitespace()
                        .next()
                        .unwrap_or("A0001")
                        .to_string();
                    let _ = s
                        .write_all(format!("{tag} NO [BAD] STARTTLS not available\r\n").as_bytes())
                        .await;
                }
            }
        });

        let cfg = ConnectionConfig {
            host: "127.0.0.1".into(),
            port,
            tls_mode: TlsMode::StartTls,
            pinned_fingerprint: None,
        };
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("missing STARTTLS must refuse before any credential"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            !err.to_string().contains(OAUTH_TOKEN),
            "error must not leak the token: {err}"
        );
        let seen = recorded(&lines);
        assert!(
            seen.iter().any(|l| l.contains("STARTTLS")),
            "STARTTLS was attempted in the clear (allowed): {seen:?}"
        );
        assert!(
            !seen
                .iter()
                .any(|l| l.contains("AUTHENTICATE") || l.contains(" LOGIN")),
            "no credential may cross the plaintext stream: {seen:?}"
        );
        for payload in [
            build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap(),
            build_oauthbearer_payload(OAUTH_USER, "127.0.0.1", port, OAUTH_TOKEN).unwrap(),
        ] {
            let encoded = b64_encode(&payload);
            assert!(
                !seen.iter().any(|l| l.contains(&encoded)),
                "SASL payload must never reach the wire: {seen:?}"
            );
        }
    }

    #[tokio::test]
    async fn oauth_over_starttls_sends_no_credential_on_the_plaintext_leg() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        // Scripted STARTTLS server: plaintext greeting + STARTTLS, TLS upgrade
        // on the SAME stream, then CAPABILITY and AUTHENTICATE inside TLS.
        // No second greeting follows the upgrade. Plaintext and TLS lines are
        // recorded separately so the test can prove zero credential bytes
        // crossed the clear leg.
        let (acceptor, pin) = crate::test_util::self_signed_acceptor("127.0.0.1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let plain_lines: RecordedLines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let tls_lines: RecordedLines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let plain_rec = plain_lines.clone();
        let tls_rec = tls_lines.clone();
        let server = tokio::spawn(async move {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            if tcp.write_all(b"* OK ready\r\n").await.is_err() {
                return;
            }
            let mut plain = tokio::io::BufReader::new(&mut tcp);
            let mut line = String::new();
            if plain.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let starttls_line = line.trim_end_matches(['\r', '\n']).to_string();
            plain_rec.lock().unwrap().push(starttls_line.clone());
            drop(plain);
            let tag = starttls_line
                .split_whitespace()
                .next()
                .unwrap_or("A0001")
                .to_string();
            if tcp
                .write_all(format!("{tag} OK Begin TLS\r\n").as_bytes())
                .await
                .is_err()
            {
                return;
            }
            let _ = tcp.flush().await;
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let mut s = tokio::io::BufReader::new(tls);
            let mut line = String::new();
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                tls_rec.lock().unwrap().push(trimmed.clone());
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
                        return;
                    }
                    line.clear();
                    if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    tls_rec
                        .lock()
                        .unwrap()
                        .push(line.trim_end_matches(['\r', '\n']).to_string());
                    let _ = s
                        .write_all(format!("{tag} OK authenticated\r\n").as_bytes())
                        .await;
                } else if upper.contains("LOGOUT") {
                    let _ = s
                        .write_all(format!("* BYE\r\n{tag} OK logout\r\n").as_bytes())
                        .await;
                    return;
                }
            }
        });

        let cfg = ConnectionConfig {
            host: "127.0.0.1".into(),
            port,
            tls_mode: TlsMode::StartTls,
            pinned_fingerprint: Some(pin),
        };
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let session = connect_oauth_timed(&cfg, &auth)
            .await
            .expect("OAuth over STARTTLS succeeds");
        drop(session);
        finish_server(server).await;

        let plain_seen = recorded(&plain_lines);
        assert!(
            plain_seen.iter().any(|l| l.contains("STARTTLS")),
            "STARTTLS happened in the clear (allowed): {plain_seen:?}"
        );
        assert!(
            !plain_seen
                .iter()
                .any(|l| l.contains("AUTHENTICATE") || l.contains(" LOGIN")),
            "no credential command on the plaintext leg: {plain_seen:?}"
        );
        for payload in [
            build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap(),
            build_oauthbearer_payload(OAUTH_USER, "127.0.0.1", port, OAUTH_TOKEN).unwrap(),
        ] {
            let encoded = b64_encode(&payload);
            assert!(
                !plain_seen
                    .iter()
                    .any(|l| l.contains(&encoded) || l.contains(OAUTH_TOKEN)),
                "zero credential bytes on the plaintext leg: {plain_seen:?}"
            );
        }

        let tls_seen = recorded(&tls_lines);
        assert!(
            tls_seen.iter().any(|l| l.contains("CAPABILITY")),
            "CAPABILITY ran inside TLS: {tls_seen:?}"
        );
        assert!(
            tls_seen.iter().any(|l| l.contains("AUTHENTICATE XOAUTH2")),
            "{tls_seen:?}"
        );
        let (payload_line, _) = payload_and_next(&tls_seen);
        assert_eq!(
            b64_decode(&payload_line),
            build_xoauth2_payload(OAUTH_USER, OAUTH_TOKEN).unwrap()
        );
    }

    #[tokio::test]
    async fn implicit_tls_bye_greeting_is_refused_before_capability() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (acceptor, pin) = crate::test_util::self_signed_acceptor("127.0.0.1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: RecordedLines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = lines.clone();
        let server = tokio::spawn(async move {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let mut s = tokio::io::BufReader::new(tls);
            if s.write_all(b"* BYE server shutting down\r\n")
                .await
                .is_err()
            {
                return;
            }
            let mut line = String::new();
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                rec.lock()
                    .unwrap()
                    .push(line.trim_end_matches(['\r', '\n']).to_string());
            }
        });

        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("a * BYE greeting must refuse the OAuth login"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            matches!(err, ProviderError::InvalidOperation(_)),
            "* BYE greeting is a clean invalid-operation refusal, got {err:?}"
        );
        assert!(
            !err.to_string().contains(OAUTH_TOKEN),
            "error must not leak the token: {err}"
        );
        let seen = recorded(&lines);
        assert!(
            !seen
                .iter()
                .any(|l| l.contains("CAPABILITY") || l.contains("AUTHENTICATE")),
            "CAPABILITY must not be sent after a * BYE greeting: {seen:?}"
        );
    }

    #[tokio::test]
    async fn prelogin_capability_untagged_flood_is_refused() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (acceptor, pin) = crate::test_util::self_signed_acceptor("127.0.0.1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines: RecordedLines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = lines.clone();
        let server = tokio::spawn(async move {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let mut s = tokio::io::BufReader::new(tls);
            if s.write_all(b"* OK ready\r\n").await.is_err() {
                return;
            }
            let mut line = String::new();
            if s.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
            rec.lock().unwrap().push(trimmed.clone());
            let tag = trimmed
                .split_whitespace()
                .next()
                .unwrap_or("T0000")
                .to_string();
            // Far beyond the 64-untagged-line cap, then a completing tagged OK.
            let mut flood = String::new();
            for i in 0..100 {
                flood.push_str(&format!("* OK filler {i}\r\n"));
            }
            flood.push_str("* CAPABILITY IMAP4rev1 AUTH=XOAUTH2\r\n");
            flood.push_str(&format!("{tag} OK CAPABILITY completed\r\n"));
            let _ = s.write_all(flood.as_bytes()).await;
            loop {
                line.clear();
                match s.read_line(&mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                rec.lock()
                    .unwrap()
                    .push(line.trim_end_matches(['\r', '\n']).to_string());
            }
        });

        let cfg = oauth_config(port, pin);
        let auth = ImapWireAuth::oauth(OAUTH_USER, OAUTH_TOKEN);
        let err = match connect_oauth_timed(&cfg, &auth).await {
            Ok(_) => panic!("an untagged flood in pre-login CAPABILITY must be refused"),
            Err(e) => e,
        };
        finish_server(server).await;

        assert!(
            matches!(err, ProviderError::TransientTransport(ref m) if m.contains("too many untagged")),
            "exceeding the untagged cap is a clean transport refusal, got {err:?}"
        );
        let seen = recorded(&lines);
        assert!(
            seen.iter().any(|l| l.contains("CAPABILITY")),
            "the capped exchange was attempted: {seen:?}"
        );
        assert!(
            !seen.iter().any(|l| l.contains("AUTHENTICATE")),
            "no credential may follow a refused CAPABILITY exchange: {seen:?}"
        );
    }
}
