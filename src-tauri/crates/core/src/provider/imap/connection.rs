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

use super::error::{map_imap_error, map_login_error};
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

/// Open a TLS-secured, verified IMAP session and LOGIN. Never sends
/// credentials before TLS: implicit TLS wraps the socket before any IMAP
/// command, STARTTLS upgrades the stream before LOGIN, and there is no
/// plaintext-login branch at all.
pub async fn connect(
    config: &ConnectionConfig,
    username: &str,
    password: &str,
) -> Result<ConnectedSession, ProviderError> {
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
            // issue NO other command — crucially never LOGIN — before the
            // upgrade.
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

    // Only now, over a verified TLS stream, do we authenticate.
    let client = Client::new(tls);
    let session = client
        .login(username, password)
        .await
        .map_err(|(e, _client)| map_login_error(&e))?;
    Ok(AsyncImapSession::new(session))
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
}

/// What a session was opened with. A parked session is reused only for an
/// identical key, so changed settings or a changed password never inherit the
/// old login. The password is kept only as a SHA-256 digest.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct SessionKey {
    host: String,
    port: u16,
    tls_mode: TlsMode,
    pinned_fingerprint: Option<Sha256Fingerprint>,
    username: String,
    password_digest: [u8; 32],
}

impl SessionKey {
    fn new(config: &ConnectionConfig, username: &str, password: &str) -> Self {
        let digest = Sha256::digest(password.as_bytes());
        let mut password_digest = [0u8; 32];
        password_digest.copy_from_slice(digest.as_slice());
        Self {
            host: config.host.clone(),
            port: config.port,
            tls_mode: config.tls_mode,
            pinned_fingerprint: config.pinned_fingerprint,
            username: username.to_string(),
            password_digest,
        }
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
        let lease = self.reserve(role).await;
        let session = connect(&self.config, username, password)
            .await
            .inspect_err(|error| self.note_error(error))?;
        Ok((session, lease))
    }

    /// Check out the account's command session: the warm one when it is still
    /// fresh, matches this login, and answers `NOOP`; otherwise a newly dialed
    /// one. Takes the command role first (as every command does), and a reused
    /// session brings its own permit, so no second permit is ever requested
    /// (the IDLE connection may be holding the other one).
    pub(super) async fn checkout_command(
        &self,
        username: &str,
        password: &str,
    ) -> Result<CommandCheckout, ProviderError> {
        let role_guard = self.command_lock.clone().lock_owned().await;
        let key = SessionKey::new(&self.config, username, password);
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
            .dial(&self.config, username, password)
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
}
