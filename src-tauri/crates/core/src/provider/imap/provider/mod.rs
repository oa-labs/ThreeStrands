//! The live `ImapProvider` — the first IMAP code that plugs into the shared
//! `sync.rs` engine (Phase 2 Slice 5a).
//!
//! It implements the whole provider seam
//! ([`MailProvider`](crate::provider::MailProvider) =
//! `MailSync + MailFetch + MailMutate + MailSend`) for one IMAP account, INBOX
//! with polling plus an optional dedicated INBOX IDLE connection. Notifications
//! wake the same sync engine used by Gmail; polling remains a fallback.
//!
//! ## Cursor semantics are AT-LEAST-ONCE
//!
//! The engine persists the cursor only after an ingest succeeds, so the
//! provider must tolerate being polled twice with the same cursor and return
//! the same changes. The cursor is a monotonic generation (see
//! [`SyncCursor::from_generation`]). One sync round:
//!
//! 1. EXAMINE INBOX (read-only — never SELECT, so `\Seen` is never set).
//! 2. UIDVALIDITY reset? Drop INBOX locations (bodies survive — keyed by the
//!    stable id), treat the whole mailbox as new.
//! 3. New mail: `UID FETCH` identity pass (reuse [`fetch_identity`]), derive
//!    sticky ids, cache bodies only for hot mailboxes.
//! 4. Flag sweep over the window; deletion check by searching the newest
//!    window by sequence number. Without CONDSTORE these run EVERY poll (a
//!    flag change moves neither UIDNEXT nor MESSAGES, so there is no gate to
//!    skip them for INBOX). With CONDSTORE an unchanged HIGHESTMODSEQ skips
//!    them and a changed one fetches only `CHANGEDSINCE` flags.
//! 5. Thread the batch ([`threading`]), then commit one atomic round:
//!    message->thread rows, merge aliases, a generation bump, and the changed
//!    thread ids journalled under the new generation — all in one transaction.
//!
//! `poll(cursor=g)` then refreshes INBOX and returns every thread journalled
//! with generation > g, with the new generation as the next cursor.
//!
//! ## Connections and errors
//!
//! Connections go through the shared [`ImapConnectionManager`] (max 2/account;
//! sync takes the command slot). The command connection is kept warm: a session
//! that finished cleanly is parked in the manager and reused (after a `NOOP`)
//! for the next operation, so consecutive operations share one LOGIN; a dropped
//! connection is retried once on a fresh dial. Errors
//! are already mapped to [`ProviderError`] by the connection/session layer
//! (RFC 5530); only an explicit authentication failure yields
//! `ReauthenticationRequired` (which pauses the account), everything else is
//! transient.

use async_trait::async_trait;

use crate::provider::{
    LabelModel, MailProvider, ProviderCapabilities, ProviderError, ProviderResult,
};

use super::connection::{ConnectionRole, ImapConnectionManager, ImapWireAuth};
use super::fetch::BodyCache;
use super::policy::SyncLimits;
use super::search;
use super::session::ImapSession;
use super::settings::{ImapAccountSettings, LabelStorage};
use super::threading::ThreadingInput;
use super::{ImapLocation, ImapStateStore};

mod body_fetch;
mod drafts;
mod keyword_labels;
mod label_folders;
mod label_moves;
mod mail_send;
mod moves;
mod mutate;
mod native_labels;
mod refresh;
mod self_echo;
mod server_search;
mod snoozes;

pub use mutate::list_labels_from_db;

/// The INBOX name, the only mailbox this slice syncs.
const INBOX: &str = "INBOX";

/// How the provider obtains an authenticated session for one command. The
/// production source dials the real server through the
/// [`ImapConnectionManager`] (one reconnect on a dropped connection); a test
/// source hands back a scripted in-memory session. Boxing the session behind
/// the [`ImapSession`] trait is what lets the engine-level test drive the real
/// `sync.rs` loop against a fake server with no network.
#[async_trait]
pub(super) trait ImapSessionSource: Send + Sync {
    async fn open(&self) -> ProviderResult<Box<dyn ImapSession>>;
    async fn open_idle(&self) -> ProviderResult<Option<Box<dyn ImapSession>>> {
        Ok(None)
    }
}

/// How one IMAP account authenticates, resolved fresh on every connection.
///
/// For a password account the secrets were loaded from the keychain once at
/// provider construction. For a Microsoft OAuth account the
/// [`OAuthCredential`](crate::auth::OAuthCredential) is held instead and the
/// current access token is fetched per connection, so an expired token
/// refreshes transparently and a server-rejected token can be expired and
/// retried exactly once (see [`ManagerSessionSource::checkout`]).
///
/// Passwords and tokens never appear in `Debug`.
#[derive(Clone)]
pub enum ImapAuthSource {
    Password {
        imap_username: String,
        imap_password: String,
        smtp_username: String,
        smtp_password: String,
    },
    OAuth {
        imap_username: String,
        smtp_username: String,
        credential: crate::auth::OAuthCredential,
    },
}

impl ImapAuthSource {
    /// Whether this source backs onto an OAuth credential.
    pub fn is_oauth(&self) -> bool {
        matches!(self, Self::OAuth { .. })
    }

    /// The wire authentication for one IMAP login. For OAuth this fetches
    /// the credential's current access token (refreshing it first when it
    /// has expired); a permanent grant failure maps to
    /// [`ProviderError::ReauthenticationRequired`] and a transient outage
    /// to [`ProviderError::TransientTransport`], never the reverse.
    pub async fn imap_wire_auth(&self) -> ProviderResult<ImapWireAuth> {
        match self {
            Self::Password {
                imap_username,
                imap_password,
                ..
            } => Ok(ImapWireAuth::Password {
                username: imap_username.clone(),
                password: imap_password.clone(),
            }),
            Self::OAuth {
                imap_username,
                credential,
                ..
            } => {
                let access_token = credential
                    .access_token()
                    .await
                    .map_err(map_access_token_error)?;
                Ok(ImapWireAuth::OAuth {
                    username: imap_username.clone(),
                    access_token,
                })
            }
        }
    }

    /// The wire authentication for one SMTP submission, resolved the same
    /// way as [`Self::imap_wire_auth`].
    pub async fn smtp_auth(&self) -> ProviderResult<super::smtp::SmtpAuth> {
        match self {
            Self::Password {
                smtp_username,
                smtp_password,
                ..
            } => Ok(super::smtp::SmtpAuth::Password {
                username: smtp_username.clone(),
                password: smtp_password.clone(),
            }),
            Self::OAuth {
                smtp_username,
                credential,
                ..
            } => {
                let access_token = credential
                    .access_token()
                    .await
                    .map_err(map_access_token_error)?;
                Ok(super::smtp::SmtpAuth::OAuth {
                    username: smtp_username.clone(),
                    access_token,
                })
            }
        }
    }

    /// Marks `rejected_token` expired on the OAuth credential so the next
    /// fetch refreshes it. Returns `true` when this source is OAuth-backed
    /// (a forced-refresh retry may help) and `false` for a password account
    /// (there is nothing to refresh).
    pub fn expire_rejected_token(&self, rejected_token: &str) -> bool {
        match self {
            Self::Password { .. } => false,
            Self::OAuth { credential, .. } => {
                credential.expire_access_token(rejected_token);
                true
            }
        }
    }
}

impl std::fmt::Debug for ImapAuthSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password {
                imap_username,
                smtp_username,
                ..
            } => f
                .debug_struct("Password")
                .field("imap_username", imap_username)
                .field("imap_password", &"<redacted>")
                .field("smtp_username", smtp_username)
                .field("smtp_password", &"<redacted>")
                .finish(),
            Self::OAuth {
                imap_username,
                smtp_username,
                ..
            } => f
                .debug_struct("OAuth")
                .field("imap_username", imap_username)
                .field("smtp_username", smtp_username)
                .field("credential", &"<redacted>")
                .finish(),
        }
    }
}

/// Map a token-fetch failure onto the provider error classes: a dead grant
/// pauses the account for reauthentication, while a transient Entra outage
/// must never do so.
fn map_access_token_error(error: crate::auth::AccessTokenError) -> ProviderError {
    match error {
        crate::auth::AccessTokenError::ReauthenticationRequired(message) => {
            ProviderError::ReauthenticationRequired(message)
        }
        crate::auth::AccessTokenError::Transient(message) => {
            ProviderError::TransientTransport(message)
        }
    }
}

/// The rejected access token inside one resolved IMAP wire authentication,
/// when it is OAuth. `None` for a password login, which has nothing to
/// expire and retry with.
fn oauth_access_token(auth: &ImapWireAuth) -> Option<&str> {
    match auth {
        ImapWireAuth::OAuth { access_token, .. } => Some(access_token),
        ImapWireAuth::Password { .. } => None,
    }
}

/// The rejected access token inside one resolved SMTP authentication, when
/// it is OAuth (see [`oauth_access_token`]).
fn smtp_oauth_token(auth: &super::smtp::SmtpAuth) -> Option<&str> {
    match auth {
        super::smtp::SmtpAuth::OAuth { access_token, .. } => Some(access_token),
        super::smtp::SmtpAuth::Password { .. } => None,
    }
}

/// The production session source: check out the account's warm command
/// session (or dial a fresh one) through the connection manager, retrying ONCE
/// on a dropped connection.
struct ManagerSessionSource {
    manager: ImapConnectionManager,
    auth: ImapAuthSource,
}

impl ManagerSessionSource {
    async fn checkout(&self) -> ProviderResult<Box<dyn ImapSession>> {
        let auth = self.auth.imap_wire_auth().await?;
        let mut checkout = match self.manager.checkout_command_with_auth(&auth).await {
            Ok(checkout) => checkout,
            // The server rejected this OAuth token: expire it, fetch a
            // fresh one, and retry the checkout AT MOST ONCE. A second
            // rejection (or a dead grant on the refresh) is final.
            Err(error @ ProviderError::ReauthenticationRequired(_)) => {
                let Some(rejected) = oauth_access_token(&auth) else {
                    return Err(error);
                };
                self.auth.expire_rejected_token(rejected);
                let fresh = self.auth.imap_wire_auth().await?;
                self.manager.checkout_command_with_auth(&fresh).await?
            }
            Err(error) => return Err(error),
        };
        // A reused session already cached its capability flags.
        if !checkout.reused {
            checkout.session.capabilities().await?;
        }
        Ok(Box::new(LeasedSession {
            inner: Some(LeasedInner {
                session: checkout.session,
                lease: checkout.lease,
            }),
            pool: Some(checkout.pool),
            activity: Some(self.manager.activity()),
            busy: false,
            failed: false,
        }))
    }
}

#[async_trait]
impl ImapSessionSource for ManagerSessionSource {
    async fn open_idle(&self) -> ProviderResult<Option<Box<dyn ImapSession>>> {
        let auth = self.auth.imap_wire_auth().await?;
        let (session, lease) = match self
            .manager
            .connect_leased_with_auth(ConnectionRole::Idle, &auth)
            .await
        {
            Ok(pair) => pair,
            // Same single forced-refresh retry as the command checkout.
            Err(error @ ProviderError::ReauthenticationRequired(_)) => {
                let Some(rejected) = oauth_access_token(&auth) else {
                    return Err(error);
                };
                self.auth.expire_rejected_token(rejected);
                let fresh = self.auth.imap_wire_auth().await?;
                self.manager
                    .connect_leased_with_auth(ConnectionRole::Idle, &fresh)
                    .await?
            }
            Err(error) => return Err(error),
        };
        Ok(Some(Box::new(LeasedSession {
            inner: Some(LeasedInner {
                session: Box::new(session),
                lease,
            }),
            pool: None,
            activity: None,
            busy: false,
            failed: false,
        })))
    }

    async fn open(&self) -> ProviderResult<Box<dyn ImapSession>> {
        // One transient retry on a dropped connection. A
        // ReauthenticationRequired is never retried here: checkout() already
        // performed its single OAuth forced-refresh retry, and a second
        // rejection is final.
        match self.checkout().await {
            Err(error) if error.retry_mutation() || is_transient(&error) => self.checkout().await,
            other => other,
        }
    }
}

struct LeasedInner {
    session: Box<dyn super::session::PooledSession>,
    lease: super::connection::ConnectionLease,
}

/// A connected session bundled with the connection lease it holds, so dropping
/// the session frees the account's slot. Delegates every [`ImapSession`] call
/// to the inner session.
///
/// A COMMAND session is pooled: when it is dropped, or `logout()` is called,
/// it is parked in the connection manager for the next operation instead of
/// closed (`logout()` is therefore a release, not a LOGOUT). It is parked only
/// when reusable: no delegated call returned an error, and none was cut off
/// part-way. Each call sets `busy` before it awaits and clears it after, so a
/// future cancelled mid-command (a caller's timeout) leaves `busy` set and the
/// session is closed instead, never handing a half-read response to the next
/// user. An IDLE session (`pool` is `None`) is never parked.
struct LeasedSession {
    inner: Option<LeasedInner>,
    pool: Option<super::connection::PoolReturn>,
    /// Command role only: where write and INBOX-examine times are recorded.
    activity: Option<std::sync::Arc<super::connection::CommandActivity>>,
    busy: bool,
    failed: bool,
}

impl LeasedSession {
    /// Park the session if it is reusable, otherwise close it. Idempotent.
    fn release(&mut self) {
        let Some(inner) = self.inner.take() else {
            return;
        };
        match self.pool.take() {
            Some(pool) if !self.busy && !self.failed => pool.park(inner.session, inner.lease),
            _ => drop(inner),
        }
    }

    fn write_touched(&self) {
        if let Some(activity) = &self.activity {
            activity.write_touched();
        }
    }

    fn inbox_examined(&self, mailbox: &str, started: tokio::time::Instant) {
        if mailbox.eq_ignore_ascii_case(INBOX) {
            if let Some(activity) = &self.activity {
                activity.inbox_examined(started);
            }
        }
    }
}

impl Drop for LeasedSession {
    fn drop(&mut self) {
        self.release();
    }
}

fn released() -> ProviderError {
    ProviderError::InvalidOperation("the IMAP session was already released".into())
}

/// Run one delegated call with the cancel-safety bookkeeping.
macro_rules! delegate {
    ($self:ident, $error:expr, $method:ident($($arg:expr),*)) => {{
        let Some(inner) = $self.inner.as_mut() else {
            return Err($error);
        };
        $self.busy = true;
        let result = inner.session.$method($($arg),*).await;
        $self.busy = false;
        if result.is_err() {
            $self.failed = true;
        }
        result
    }};
}

/// As [`delegate`], stamping the write activity around the call.
macro_rules! delegate_write {
    ($self:ident, $error:expr, $method:ident($($arg:expr),*)) => {{
        $self.write_touched();
        let result = delegate!($self, $error, $method($($arg),*));
        $self.write_touched();
        result
    }};
}

#[async_trait]
impl ImapSession for LeasedSession {
    fn supports_label_extensions(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.session.supports_label_extensions())
    }
    fn supports_condstore(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.session.supports_condstore())
    }
    fn supports_list_status(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.session.supports_list_status())
    }
    async fn watch_inbox(
        self: Box<Self>,
        watch: crate::provider::InboxWatch,
    ) -> ProviderResult<()> {
        let mut this = *self;
        let inner = this.inner.take().ok_or_else(released)?;
        let LeasedInner { session, lease } = inner;
        let result = ImapSession::watch_inbox(session, watch).await;
        drop(lease);
        result
    }

    async fn select(&mut self, mailbox: &str) -> ProviderResult<super::session::MailboxStatus> {
        let started = tokio::time::Instant::now();
        let result = delegate!(self, released(), select(mailbox));
        if result.is_ok() {
            self.inbox_examined(mailbox, started);
        }
        result
    }
    async fn examine(&mut self, mailbox: &str) -> ProviderResult<super::session::MailboxStatus> {
        let started = tokio::time::Instant::now();
        let result = delegate!(self, released(), examine(mailbox));
        if result.is_ok() {
            self.inbox_examined(mailbox, started);
        }
        result
    }
    async fn uid_search(&mut self, query: &str) -> ProviderResult<Vec<u32>> {
        delegate!(self, released(), uid_search(query))
    }
    async fn uid_fetch(
        &mut self,
        uid_set: &str,
        items: &str,
    ) -> ProviderResult<Vec<async_imap::types::Fetch>> {
        delegate!(self, released(), uid_fetch(uid_set, items))
    }
    async fn capabilities(&mut self) -> ProviderResult<Vec<String>> {
        delegate!(self, released(), capabilities())
    }
    async fn uid_gmail_threads(
        &mut self,
        uids: &[u32],
    ) -> ProviderResult<std::collections::BTreeMap<u32, (u64, u64)>> {
        delegate!(self, released(), uid_gmail_threads(uids))
    }
    async fn uid_fetch_identity_index(
        &mut self,
        uids: &[u32],
    ) -> ProviderResult<
        Vec<(
            super::fetch::IdentityRow,
            super::rfc822::ThreadingHeaders,
            Option<u64>,
        )>,
    > {
        delegate!(self, released(), uid_fetch_identity_index(uids))
    }
    async fn list_mailboxes(&mut self) -> ProviderResult<Vec<super::session::MailboxEntry>> {
        delegate!(self, released(), list_mailboxes())
    }
    async fn list_mailboxes_with_status(
        &mut self,
    ) -> ProviderResult<Vec<super::session::MailboxEntry>> {
        delegate!(self, released(), list_mailboxes_with_status())
    }
    #[cfg(test)]
    async fn run_command_capture_code(&mut self, command: &str) -> ProviderResult<Option<String>> {
        delegate!(self, released(), run_command_capture_code(command))
    }
    async fn create_mailbox(&mut self, mailbox: &str) -> ProviderResult<()> {
        delegate_write!(self, released(), create_mailbox(mailbox))
    }
    /// A pooled command session is released to the warm slot rather than
    /// logged out; an IDLE session really logs out.
    async fn logout(&mut self) -> ProviderResult<()> {
        if self.pool.is_some() {
            self.release();
            Ok(())
        } else {
            delegate!(self, released(), logout())
        }
    }
    fn as_write_session(&mut self) -> Option<&mut dyn super::write::ImapWriteSession> {
        // `LeasedSession` implements `ImapWriteSession` below, so a writer can
        // re-borrow it as the write surface.
        Some(self)
    }
}

#[async_trait]
impl super::write::ImapWriteSession for LeasedSession {
    async fn uid_store_labels(
        &mut self,
        uid_set: &str,
        op: super::write::StoreOp,
        labels: &[String],
    ) -> ProviderResult<()> {
        delegate_write!(self, released(), uid_store_labels(uid_set, op, labels))
    }
    async fn uid_store(
        &mut self,
        uid_set: &str,
        op: super::write::StoreOp,
        flags: &[String],
    ) -> ProviderResult<()> {
        delegate_write!(self, released(), uid_store(uid_set, op, flags))
    }
    async fn uid_copy(
        &mut self,
        uid_set: &str,
        dest: &str,
    ) -> super::write::WriteResult<super::write::CopyOutcome> {
        delegate_write!(
            self,
            super::write::WriteError::Provider(released()),
            uid_copy(uid_set, dest)
        )
    }
    async fn uid_move(
        &mut self,
        uid_set: &str,
        dest: &str,
    ) -> super::write::WriteResult<super::write::CopyOutcome> {
        delegate_write!(
            self,
            super::write::WriteError::Provider(released()),
            uid_move(uid_set, dest)
        )
    }
    async fn uid_expunge(&mut self, uid_set: &str) -> ProviderResult<()> {
        delegate_write!(self, released(), uid_expunge(uid_set))
    }
    async fn create_mailbox_arg(&mut self, arg: &str) -> super::write::WriteResult<()> {
        delegate_write!(
            self,
            super::write::WriteError::Provider(released()),
            create_mailbox_arg(arg)
        )
    }
    async fn rename_mailbox_arg(&mut self, source: &str, destination: &str) -> ProviderResult<()> {
        delegate_write!(self, released(), rename_mailbox_arg(source, destination))
    }

    async fn delete_mailbox_arg(&mut self, arg: &str) -> ProviderResult<()> {
        delegate_write!(self, released(), delete_mailbox_arg(arg))
    }
    async fn append(
        &mut self,
        mailbox: &str,
        flags: &[String],
        content: &[u8],
    ) -> super::write::WriteResult<()> {
        delegate_write!(
            self,
            super::write::WriteError::Provider(released()),
            append(mailbox, flags, content)
        )
    }
}

/// A live IMAP account provider.
///
/// Holds the account-scoped state store and body cache, the session source,
/// and the account's label model. One per account; constructed by the auth
/// seam with everything it needs so it never reaches back for a database
/// handle at call time.
pub struct ImapProvider {
    store: ImapStateStore,
    cache: BodyCache,
    /// The account KEY (the email address entered at setup). May DIFFER from
    /// the IMAP LOGIN username — e.g. Proton Bridge login `jody` for the
    /// account `jody@proton.me`. This is the account's own sending address and
    /// the value `sender_identity()` / `identities()[0]` must report so the
    /// outbox tick does not pause every send whose `draft.account` is the
    /// address rather than the login. See `docs/imap-design.md` ("Identities")
    /// and the brief's fact 6.
    account_id: String,
    /// How this account authenticates, resolved fresh on every connection:
    /// static keychain passwords for a password account, or the live
    /// Microsoft OAuth credential whose access token is fetched (and
    /// refreshed) per IMAP login and SMTP submission. Its `Debug` redacts
    /// every secret, and `ImapProvider` has no derived `Debug`, so no
    /// credential can leak through this field.
    auth: ImapAuthSource,
    label_model: LabelModel,
    /// The account's non-secret IMAP settings — the plan needs its mailbox
    /// overrides, archive mailbox, label container and label storage to resolve
    /// roles. Carried here so no call reaches back for a database handle.
    settings: ImapAccountSettings,
    source: std::sync::Arc<dyn ImapSessionSource>,
    /// The account's connection manager, kept so an SMTP credential rejection
    /// reaches the same auth-rejected hook as an IMAP LOGIN rejection.
    manager: Option<ImapConnectionManager>,
    /// Injected clock for deterministic `fetched_at` in tests; wall clock in
    /// production.
    now: fn() -> i64,
    /// The sync window/batch limits for a round. Overridable in tests.
    limits: SyncLimits,
    /// TEST KNOB: override the Sent per-poll acquisition budget
    /// ([`policy::SENT_ROUND_MESSAGES`]) with a tiny value so the chunking
    /// boundary is exercised without a 100-message fixture. `None` in
    /// production uses the policy constant.
    sent_round_budget: Option<usize>,
    /// TEST KNOB: override the window ceiling for every NON-INBOX synced
    /// mailbox (Folder and Sent classes), keeping each class's eviction
    /// semantics, so a window boundary is testable without thousands of
    /// messages. `None` in production uses each class's policy limit.
    folder_window_override: Option<usize>,
    /// TEST KNOB: inject synthetic synced-mailbox candidates into the fair
    /// scheduler so a fairness test can exercise many user folders without a
    /// large plan. Each is scheduled by name but has no plan entry, so it is
    /// never driven against the server. `None` in production.
    extra_synced_candidates: Option<Vec<super::policy::ScheduleCandidate>>,
    /// TEST KNOB: force named catalog mailboxes to plan as USER-FOLDER class
    /// (role `None`, `synced_now = true`, `LabelKind::UserFolder`) so the
    /// coverage-epoch logic can be exercised with real, server-backed folders
    /// that are NOT system roles and so are subject to the per-poll budget.
    /// `None` in production (run B's plan will set this naturally).
    force_user_folders: Option<std::collections::BTreeSet<String>>,
    /// TEST KNOB: override `policy::FOLDER_ROUNDS_PER_POLL` so a test can set a
    /// tiny per-poll folder budget (e.g. 1) and watch the coverage epoch
    /// advance only after several polls. `None` in production.
    folder_rounds_per_poll_override: Option<usize>,
    /// TEST KNOB: override [`policy::SEARCH_DEADLINE`] with a tiny value (even
    /// zero) so a test can drive the search deadline's PARTIAL-result path
    /// deterministically instead of waiting out 20 seconds. `None` in
    /// production uses the policy constant.
    search_deadline_override: Option<std::time::Duration>,
    /// How many times a round rebuilt the threader's prior state from the
    /// store. That rebuild reads every cached body, so a round with no new
    /// mail must not do it; tests assert on this.
    thread_state_loads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Shared across short-lived provider instances for this account so periodic
    /// draft listing skips `UID SEARCH` + header fetches when Drafts is unchanged.
    drafts_list_cache: std::sync::Arc<super::connection::DraftsListCache>,
    /// Shared across short-lived provider instances for this account so a
    /// chunked backfill's later rounds skip `UID SEARCH` while its counters
    /// stay unchanged.
    backfill_uid_cache: std::sync::Arc<super::connection::BackfillUidCache>,
}

/// Everything needed to build an [`ImapProvider`] for one account, assembled by
/// the auth seam from stored settings + the account's credential.
pub struct ImapProviderConfig {
    pub account_id: String,
    /// How the account authenticates (passwords loaded from the keychain, or
    /// the live Microsoft OAuth credential). The SMTP username/password are
    /// already resolved inside it.
    pub auth: ImapAuthSource,
    pub manager: ImapConnectionManager,
    pub store: ImapStateStore,
    pub cache: BodyCache,
    pub label_model: LabelModel,
    /// The account's non-secret IMAP settings, so the provider can build the
    /// sync plan (role resolution) without a database round trip.
    pub settings: ImapAccountSettings,
}

/// The final generation reached by a full refresh walk.
#[derive(Clone, Copy, Debug)]
pub(super) struct Refreshed {
    /// The generation after the last round that committed.
    pub last: u64,
}

/// The accumulated output of [`ImapProvider::ingest_new_uids`] — the location
/// rows, threading inputs and message-id lists one UID list produced, for the
/// caller to fold into its [`SyncRoundWrite`]. Shared by `refresh_mailbox_with`
/// (new mail) and `acquire_uids` (a search's explicit UID list).
#[derive(Debug, Default)]
pub(super) struct IngestOutcome {
    pub label_snapshots: Vec<(String, Vec<String>)>,
    pub gmail_threads: Vec<(String, String)>,
    /// Location rows to insert (deferred to the atomic round commit).
    pub locations: Vec<ImapLocation>,
    /// Threading inputs for the batch's messages.
    pub threading_inputs: Vec<ThreadingInput>,
    /// Message ids newly located this ingest, for hotness/label transitions.
    pub new_message_ids: Vec<String>,
}

/// What one [`ImapProvider::acquire_uids`] call did (Phase 5 run 3). Run 4
/// consumes this to report a search's ingest result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcquireOutcome {
    /// The sync generation after the acquire round committed.
    pub generation: u64,
    /// The thread ids affected (resolved through merge aliases), sorted.
    pub affected_threads: Vec<String>,
    /// How many requested UIDs were REFUSED because pinning them would exceed
    /// [`policy::MAX_SEARCH_PINS`] for this account. Over-cap UIDs are refused
    /// (newest-first acceptance keeps the highest UIDs) rather than acquired,
    /// never silently dropped and never evicting an existing pin.
    pub skipped_over_cap: usize,
}

/// Why an [`ImapProvider::acquire_uids`] call failed. Distinguishes the
/// UIDVALIDITY-incarnation mismatch (the caller's UID list is addressed under a
/// different incarnation than the server now reports — acquiring would ingest
/// under the wrong incarnation) from any other provider error, so run 4 can
/// drop a stale UID list and re-search rather than retrying blindly.
#[derive(Debug)]
pub enum AcquireError {
    /// The server's current UIDVALIDITY differs from the one the UID list was
    /// addressed under. NOTHING is ingested.
    UidValidityMismatch {
        mailbox: String,
        expected: i64,
        found: i64,
    },
    /// The mailbox is outside this run's sync set, so a pin there would never
    /// be refreshed or released. Nothing is fetched or written.
    MailboxNotSynced { mailbox: String },
    /// Any other error from the EXAMINE / fetch / commit path.
    Provider(ProviderError),
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::UidValidityMismatch {
                mailbox,
                expected,
                found,
            } => write!(
                f,
                "UIDVALIDITY mismatch acquiring {mailbox}: expected {expected}, server reports {found}"
            ),
            AcquireError::MailboxNotSynced { mailbox } => {
                write!(f, "{mailbox} is not synced, so search results there cannot be kept")
            }
            AcquireError::Provider(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AcquireError {}

impl From<AcquireError> for ProviderError {
    /// Flatten to a `ProviderError` at the `MailSync` boundary: a UIDVALIDITY
    /// mismatch is a transient, retry-after-research condition (re-search under
    /// the new incarnation), so it maps to `InvalidOperation` with a clear
    /// message rather than silently succeeding.
    fn from(error: AcquireError) -> Self {
        match error {
            AcquireError::Provider(inner) => inner,
            other @ (AcquireError::UidValidityMismatch { .. }
            | AcquireError::MailboxNotSynced { .. }) => {
                ProviderError::InvalidOperation(other.to_string())
            }
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Why a [`MailSync::search`] returned fewer results than a full scan would.
/// Carried on [`ImapSearchResult`] so run 5 can word the UI ("showing partial
/// results"); the public [`MailSync::search`] wrapper discards it (returning
/// only the thread ids) because `ThreadPage` has no partial channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PartialReason {
    /// The wall-clock [`policy::SEARCH_DEADLINE`] expired before every planned
    /// mailbox was searched; `mailboxes_searched` of `mailboxes_planned` ran.
    DeadlineExpired {
        mailboxes_searched: usize,
        mailboxes_planned: usize,
    },
    /// The [`policy::MAX_SEARCH_ACQUIRE`] budget was reached, so hits beyond it
    /// were not acquired (a page/refine away).
    BudgetReached,
    /// A mailbox errored mid-search; the hits acquired before it are returned
    /// and the mailbox that failed is named.
    MailboxError { mailbox: String, error: String },
}

/// The detailed outcome of one IMAP [`MailSync::search`]: the thread ids to
/// return plus everything run 5 needs to word the UI. `search()` is a thin
/// wrapper that returns only `thread_ids` as a [`ThreadPage`]; this inner
/// struct is what [`ImapProvider::search_detailed`] produces so the richer
/// result is testable without a provider-neutral surface for it yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ImapSearchResult {
    /// Thread ids to show, deduplicated, newest-first (highest acquired UID
    /// first, across mailboxes in plan order). These are the ids `fetch_thread`
    /// resolves — resolved through merge aliases exactly as `acquire_uids`
    /// reports them.
    pub thread_ids: Vec<String>,
    /// Set when the result is not exhaustive (deadline, budget, or a mailbox
    /// error). `None` means a complete search of every planned mailbox.
    pub partial: Option<PartialReason>,
    /// Reasons the server search was SKIPPED entirely (a term the server
    /// cannot honestly evaluate). Empty `thread_ids` + `Some(..)` here means
    /// "keep local results only", not "no matches".
    pub skipped: Option<Vec<search::SearchNotice>>,
    /// The server proved the answer is empty (an unknown label/folder/mailbox).
    pub no_matches: Option<search::SearchNotice>,
    /// Planned mailboxes that were not `synced_now` and so were skipped (a pin
    /// there would never be maintained). Reported, never silently ignored.
    pub unsynced_mailboxes: Vec<String>,
    /// How many hits were refused across all mailboxes because pinning them
    /// would exceed [`policy::MAX_SEARCH_PINS`] (summed from each
    /// `AcquireOutcome::skipped_over_cap`).
    pub skipped_over_cap: usize,
}

/// Choose the account's [`LabelModel`] from its saved `label_storage`. INBOX
/// has no user labels this slice, but the model still drives the frontend's
/// label actions, so it is reported faithfully from setup.
pub fn label_model_for(storage: LabelStorage) -> LabelModel {
    match storage {
        LabelStorage::Keywords => LabelModel::ImapKeywords,
        LabelStorage::Folders => LabelModel::ImapLabelFolders,
        LabelStorage::None => LabelModel::ImapNoUserLabels,
    }
}

impl ImapProvider {
    pub fn new(config: ImapProviderConfig) -> Self {
        let manager = config.manager;
        let drafts_list_cache = manager.drafts_list_cache();
        let backfill_uid_cache = manager.backfill_uid_cache();
        let source = std::sync::Arc::new(ManagerSessionSource {
            manager: manager.clone(),
            auth: config.auth.clone(),
        });
        Self {
            store: config.store,
            cache: config.cache,
            account_id: config.account_id,
            auth: config.auth,
            label_model: config.label_model,
            settings: config.settings,
            source,
            manager: Some(manager),
            now: unix_now,
            limits: SyncLimits::inbox(),
            sent_round_budget: None,
            folder_window_override: None,
            extra_synced_candidates: None,
            force_user_folders: None,
            folder_rounds_per_poll_override: None,
            search_deadline_override: None,
            thread_state_loads: Default::default(),
            drafts_list_cache,
            backfill_uid_cache,
        }
    }

    /// Open an authenticated session through the configured source.
    async fn open_session(&self) -> ProviderResult<Box<dyn ImapSession>> {
        let session = self.source.open().await?;
        self.store
            .set_native_labels(session.supports_label_extensions())
            .map_err(db_err)?;
        Ok(session)
    }
}

/// Whether an error is a transient transport failure worth one reconnect.
fn is_transient(error: &ProviderError) -> bool {
    matches!(error, ProviderError::TransientTransport(_))
}

/// Chunk a UID slice into batches of at most `size`.
fn chunk(uids: &[u32], size: usize) -> impl Iterator<Item = &[u32]> {
    uids.chunks(size.max(1))
}

/// Render a UID batch as a compact IMAP UID set string (`1:3`).
fn uid_set(uids: &[u32]) -> String {
    super::policy::uid_ranges(uids)
}

fn db_err(error: crate::db::DatabaseError) -> ProviderError {
    ProviderError::Other(error.to_string())
}

impl MailProvider for ImapProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            send_supported: true,
            server_search: true,
            provided_threads: false,
            label_model: self
                .store
                .native_label_model()
                .ok()
                .flatten()
                .unwrap_or(self.label_model),
            verifiable_delivery: self.can_verify_smtp_delivery().unwrap_or(false),
            // IMAP saves the sender's own Sent copy itself, as a durable job
            // the engine drives after an accepted send (run 4b). The engine
            // seeds that job atomically with the `sent` transition because
            // this is true.
            client_saves_sent_copy: true,
        }
    }
}

#[cfg(test)]
mod tests;

// ===========================================================================
// Phase 3 run 2: read/unread + star/unstar flag mutations.
//
// These drive `modify_messages` / `modify_thread` through a REAL `ImapProvider`
// over a REAL `AsyncImapSession` (so async-imap's own command formatting and
// the `imap-proto` parser run) against a scripted server that understands the
// WRITE path (SELECT read-write + PERMANENTFLAGS + UIDVALIDITY, UID STORE, the
// verify UID FETCH FLAGS) AND the READ path (EXAMINE, UID SEARCH, identity +
// body + flags FETCH), so a mutation and a following sync sweep run against the
// SAME shared server state. The server shares its mailbox state by Arc<Mutex>,
// so a STORE on the live connection is visible to the next sweep — which is how
// "the local flags_json agrees and a following sweep sees no change" is proven.
// No network, no openssl / /dev/tcp.
// ===========================================================================
#[cfg(test)]
mod drafts_tests;
#[cfg(test)]
mod mutate_tests;
