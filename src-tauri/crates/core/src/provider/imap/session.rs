//! The internal `ImapSession` trait and its `async-imap` implementation.
//!
//! `docs/imap-design.md` ("Recommended stack") puts an `async-imap` client
//! "behind an internal `ImapSession` trait". The trait is the seam that keeps
//! the `imap-next` fallback local: every later slice calls IMAP through this
//! trait, so swapping the backing library (should `async-imap` ever stop
//! fitting) is a change to one impl, not to the read/mutation slices.
//!
//! The surface is deliberately minimal — only the operations the later read
//! slices actually need: SELECT/EXAMINE a mailbox, UID FETCH, UID SEARCH, a
//! raw `run_command`, LOGOUT, and an owned IDLE watch. An IDLE watch has its
//! own connection; it never shares a stream with command operations.
//!
//! Nothing here fetches, syncs, or discovers mailboxes — those are later
//! slices. This is the authenticated-session abstraction they build on.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

use async_imap::types::{Fetch, Mailbox};
use async_imap::Session;
use async_trait::async_trait;
use futures::StreamExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::provider::ProviderError;

#[cfg(test)]
use super::error::classify_response_code;
use super::error::{classify_tagged_response, map_imap_error, map_read_error};

/// A mailbox's post-SELECT status, the subset of `async-imap`'s `Mailbox` the
/// later slices read: the UID counters a resync compares and whether arbitrary
/// keyword labels are storable (`PERMANENTFLAGS` carried `\*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxStatus {
    pub exists: u32,
    pub uid_next: Option<u32>,
    pub uid_validity: Option<u32>,
    /// `PERMANENTFLAGS` contained `\*` — the server lets clients create
    /// arbitrary keywords (so this account can store keyword labels).
    pub permanent_keywords: bool,
    /// `PERMANENTFLAGS` as the server listed them, each rendered to its
    /// wire spelling (`\Seen`, `$Forwarded`, …). Only a writable SELECT can
    /// supply persisted write capabilities; EXAMINE flags are read-only.
    /// A `\*` wildcard is reflected separately in `permanent_keywords`.
    pub permanent_flags: Vec<String>,
    /// `HIGHESTMODSEQ` (RFC 7162) when the server reported one. Absent when
    /// the server lacks CONDSTORE or the mailbox has no persistent modseqs
    /// (`NOMODSEQ`); sync then falls back to comparing flags.
    pub highest_modseq: Option<u64>,
}

impl MailboxStatus {
    fn from_mailbox(mailbox: &Mailbox) -> Self {
        let permanent_keywords = mailbox
            .permanent_flags
            .iter()
            .any(|flag| matches!(flag, async_imap::types::Flag::MayCreate));
        let permanent_flags = mailbox.permanent_flags.iter().map(flag_to_wire).collect();
        Self {
            exists: mailbox.exists,
            uid_next: mailbox.uid_next,
            uid_validity: mailbox.uid_validity,
            permanent_keywords,
            permanent_flags,
            highest_modseq: mailbox.highest_modseq,
        }
    }
}

/// Requires a non-zero `UIDVALIDITY` from `EXAMINE` / `SELECT` so a server that
/// omits it is treated as a transient failure rather than `0` (which would
/// mismatch the stored incarnation and trigger a destructive full re-download).
pub fn require_uidvalidity(status: &MailboxStatus, mailbox: &str) -> Result<i64, ProviderError> {
    status
        .uid_validity
        .filter(|&value| value > 0)
        .map(i64::from)
        .ok_or_else(|| {
            ProviderError::TransientTransport(format!(
                "mailbox {mailbox:?} reported no UIDVALIDITY on EXAMINE"
            ))
        })
}

/// Render an `async-imap` [`Flag`](async_imap::types::Flag) to its IMAP wire
/// spelling (`\Seen`, `$Forwarded`, …). `async-imap`'s `Flag` has no
/// `Display`, so the system-flag spellings are written out; a `Custom` keyword
/// is used verbatim. `\*` (`MayCreate`) is reflected separately in
/// `permanent_keywords` and is kept here too so the stored list is faithful.
pub(super) fn flag_to_wire(flag: &async_imap::types::Flag<'_>) -> String {
    use async_imap::types::Flag;
    match flag {
        Flag::Seen => "\\Seen".to_string(),
        Flag::Answered => "\\Answered".to_string(),
        Flag::Flagged => "\\Flagged".to_string(),
        Flag::Deleted => "\\Deleted".to_string(),
        Flag::Draft => "\\Draft".to_string(),
        Flag::Recent => "\\Recent".to_string(),
        Flag::MayCreate => "\\*".to_string(),
        Flag::Custom(name) => name.to_string(),
    }
}

/// The counters an RFC 5819 `LIST ... RETURN (STATUS (...))` response
/// reports for one mailbox without selecting it: the `MESSAGES` count plus
/// the UID counters a discovery pass would otherwise EXAMINE for.
/// `highest_modseq` is present only when CONDSTORE was enabled and the
/// server reported a `HIGHESTMODSEQ` above zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MailboxStatusCounters {
    pub exists: u32,
    pub uid_next: Option<u32>,
    pub uid_validity: Option<u32>,
    pub highest_modseq: Option<u64>,
}

/// One mailbox from a `LIST` response: its wire name, hierarchy delimiter,
/// and any RFC 6154 special-use attribute the server returned (`\Sent`,
/// `\Archive`, …). The special-use attribute is kept as a plain string so the
/// mailbox-mapping slice (Slice 3) can act on it without this trait depending
/// on an attribute enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxEntry {
    pub name: String,
    pub delimiter: Option<String>,
    /// `\Noselect` containers are not locations; Slice 3 skips them.
    pub no_select: bool,
    /// The special-use attribute, e.g. `\Sent`, if the server returned one.
    pub special_use: Option<String>,
    /// Counters from a `LIST-STATUS` response, when the server supplied
    /// them for this selectable mailbox. `None` on a plain `LIST`, for
    /// `\Noselect` containers, and for the currently selected mailbox
    /// (RFC 3501 §6.3.10: servers need not report STATUS for it).
    pub status: Option<MailboxStatusCounters>,
}

/// An authenticated IMAP session.
///
/// Implemented for `async-imap` by [`AsyncImapSession`]; the trait keeps that
/// choice swappable (the design's `imap-next` fallback). Methods use the shared
/// IMAP error classification so callers only ever see [`ProviderError`].
#[async_trait]
pub trait ImapSession: Send {
    /// Cached post-login capability; never infer label semantics from a host.
    fn supports_label_extensions(&self) -> bool {
        false
    }
    /// The server advertised CONDSTORE (RFC 7162), so `UID FETCH ... (CHANGEDSINCE n)`
    /// is valid and EXAMINE reports `HIGHESTMODSEQ` for mailboxes with
    /// persistent modseqs. Cached from the post-login `CAPABILITY`.
    fn supports_condstore(&self) -> bool {
        false
    }
    /// The server advertised LIST-STATUS (RFC 5819), so
    /// [`list_mailboxes_with_status`](Self::list_mailboxes_with_status) can
    /// fetch every mailbox's counters in the LIST round-trip. Cached from
    /// the post-login `CAPABILITY`.
    fn supports_list_status(&self) -> bool {
        false
    }
    /// SELECT a mailbox for read/write and return its status.
    async fn select(&mut self, mailbox: &str) -> Result<MailboxStatus, ProviderError>;

    /// EXAMINE a mailbox read-only and return its status.
    async fn examine(&mut self, mailbox: &str) -> Result<MailboxStatus, ProviderError>;

    /// UID SEARCH in the selected mailbox; returns matching UIDs (unordered).
    async fn uid_search(&mut self, query: &str) -> Result<Vec<u32>, ProviderError>;

    /// UID FETCH `items` for `uid_set` in the selected mailbox; returns the
    /// raw `Fetch` responses collected. (The read slices turn these into
    /// `RawMessage`s; Slice 1 only proves the round-trip.)
    async fn uid_fetch(&mut self, uid_set: &str, items: &str) -> Result<Vec<Fetch>, ProviderError>;

    /// The Gmail message and thread IDs for each requested UID.
    async fn uid_gmail_threads(
        &mut self,
        _uids: &[u32],
    ) -> Result<BTreeMap<u32, (u64, u64)>, ProviderError> {
        Ok(BTreeMap::new())
    }

    /// Identity + threading index rows for `uids`, each paired with the
    /// Gmail thread id (`X-GM-THRID`) when the server supplied a validated
    /// one. The default keeps the two-fetch shape (identity pass, then a
    /// [`uid_gmail_threads`](Self::uid_gmail_threads) probe); the live
    /// Gmail session overrides it with one combined FETCH.
    async fn uid_fetch_identity_index(
        &mut self,
        uids: &[u32],
    ) -> Result<
        Vec<(
            super::fetch::IdentityRow,
            super::rfc822::ThreadingHeaders,
            Option<u64>,
        )>,
        ProviderError,
    > {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let rows =
            super::fetch::fetch_identity_index(self, &super::policy::uid_ranges(uids)).await?;
        let threads = self.uid_gmail_threads(uids).await?;
        let mut out = Vec::with_capacity(rows.len());
        for (row, threading) in rows {
            let thread = match threads.get(&row.uid) {
                Some(&(message, thread)) => {
                    if message == 0 || thread == 0 || Some(message) != row.inputs.gmail_message_id {
                        return Err(ProviderError::TransientTransport(
                            "Gmail message identity changed while reading its conversation".into(),
                        ));
                    }
                    Some(thread)
                }
                None => None,
            };
            out.push((row, threading, thread));
        }
        Ok(out)
    }

    /// The server's advertised capabilities (post-login `CAPABILITY`),
    /// uppercased. Slice 2's "test and save" reads these to confirm the login
    /// reached a real IMAP server; the sync slices branch on individual ones.
    async fn capabilities(&mut self) -> Result<Vec<String>, ProviderError>;

    /// `LIST "" "*"` — every mailbox with its hierarchy delimiter and the
    /// RFC 6154 special-use attributes the server returns. Slice 2 uses it to
    /// prove the account can enumerate mailboxes; mailbox discovery proper is
    /// Slice 3.
    async fn list_mailboxes(&mut self) -> Result<Vec<MailboxEntry>, ProviderError>;

    /// Like [`list_mailboxes`](Self::list_mailboxes), but when the server
    /// advertised LIST-STATUS, each selectable entry also carries the
    /// counters from the accompanying `* STATUS` responses. The default
    /// falls back to a plain LIST with no counters attached.
    async fn list_mailboxes_with_status(&mut self) -> Result<Vec<MailboxEntry>, ProviderError> {
        self.list_mailboxes().await
    }

    /// Run a raw tagged command and return the first response code's debug
    /// string, if any — the escape hatch for `COPYUID`/`APPENDUID` that typed
    /// calls discard (Slice 0 spike finding). Later mutation slices use it.
    /// Only a matching OK completion succeeds; NO/BAD return provider errors.
    #[cfg(test)]
    async fn run_command_capture_code(
        &mut self,
        command: &str,
    ) -> Result<Option<String>, ProviderError>;

    /// CREATE a mailbox. Used by Slice 3's confirmed-mapping commit when the
    /// user chooses to create a missing Archive mailbox, and by the
    /// `TRYCREATE` create-then-retry flow. Succeeds (or maps the server's
    /// rejection to a [`ProviderError`]); creating a mailbox that already
    /// exists is left to the caller to tolerate per the design's idempotence
    /// rule.
    async fn create_mailbox(&mut self, mailbox: &str) -> Result<(), ProviderError>;

    /// LOGOUT and close the session.
    ///
    /// A pooled command session (the production `LeasedSession`) treats this as
    /// a release instead: it is handed back to the account's warm slot for the
    /// next operation and only really logs out when it expires or breaks.
    ///
    /// Prefer [`with_session`] around a scope of work: calling `logout` directly
    /// has no timeout, and an early `?` or `return` skips it.
    async fn logout(&mut self) -> Result<(), ProviderError>;

    /// Own the connection while watching INBOX, renewing IDLE on a fixed deadline.
    /// The default keeps read-only test sources compatible without claiming IDLE support.
    async fn watch_inbox(
        self: Box<Self>,
        _watch: crate::provider::InboxWatch,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::InvalidOperation(
            "IDLE is not supported by this session".into(),
        ))
    }

    /// Re-borrow this session as the Phase 3 WRITE surface
    /// ([`ImapWriteSession`](super::write::ImapWriteSession)), when it
    /// implements it. The session source hands callers a `Box<dyn
    /// ImapSession>`, which cannot be downcast to the write trait object, so a
    /// writer (run 2's flag mutations) upcasts through this method instead.
    /// The default is `None` for a read-only session (the test stub); the two
    /// real sessions — `AsyncImapSession` and `LeasedSession` — override it to
    /// return `Some(self)`.
    fn as_write_session(&mut self) -> Option<&mut dyn super::write::ImapWriteSession> {
        None
    }
}

/// `Box<dyn ImapSession>` forwarding so `with_session` can own either a boxed
/// session from `ImapSessionSource` or a concrete `ConnectedSession`.
#[async_trait]
impl ImapSession for Box<dyn ImapSession> {
    fn supports_label_extensions(&self) -> bool {
        (**self).supports_label_extensions()
    }

    fn supports_condstore(&self) -> bool {
        (**self).supports_condstore()
    }

    fn supports_list_status(&self) -> bool {
        (**self).supports_list_status()
    }

    async fn select(&mut self, mailbox: &str) -> Result<MailboxStatus, ProviderError> {
        (**self).select(mailbox).await
    }

    async fn examine(&mut self, mailbox: &str) -> Result<MailboxStatus, ProviderError> {
        (**self).examine(mailbox).await
    }

    async fn uid_search(&mut self, query: &str) -> Result<Vec<u32>, ProviderError> {
        (**self).uid_search(query).await
    }

    async fn uid_fetch(&mut self, uid_set: &str, items: &str) -> Result<Vec<Fetch>, ProviderError> {
        (**self).uid_fetch(uid_set, items).await
    }

    async fn uid_gmail_threads(
        &mut self,
        uids: &[u32],
    ) -> Result<BTreeMap<u32, (u64, u64)>, ProviderError> {
        (**self).uid_gmail_threads(uids).await
    }

    async fn uid_fetch_identity_index(
        &mut self,
        uids: &[u32],
    ) -> Result<
        Vec<(
            super::fetch::IdentityRow,
            super::rfc822::ThreadingHeaders,
            Option<u64>,
        )>,
        ProviderError,
    > {
        (**self).uid_fetch_identity_index(uids).await
    }

    async fn capabilities(&mut self) -> Result<Vec<String>, ProviderError> {
        (**self).capabilities().await
    }

    async fn list_mailboxes(&mut self) -> Result<Vec<MailboxEntry>, ProviderError> {
        (**self).list_mailboxes().await
    }

    async fn list_mailboxes_with_status(&mut self) -> Result<Vec<MailboxEntry>, ProviderError> {
        (**self).list_mailboxes_with_status().await
    }

    #[cfg(test)]
    async fn run_command_capture_code(
        &mut self,
        command: &str,
    ) -> Result<Option<String>, ProviderError> {
        (**self).run_command_capture_code(command).await
    }

    async fn create_mailbox(&mut self, mailbox: &str) -> Result<(), ProviderError> {
        (**self).create_mailbox(mailbox).await
    }

    async fn logout(&mut self) -> Result<(), ProviderError> {
        (**self).logout().await
    }

    async fn watch_inbox(
        self: Box<Self>,
        watch: crate::provider::InboxWatch,
    ) -> Result<(), ProviderError> {
        let inner: Box<dyn ImapSession> = *self;
        <dyn ImapSession as ImapSession>::watch_inbox(inner, watch).await
    }

    fn as_write_session(&mut self) -> Option<&mut dyn super::write::ImapWriteSession> {
        (**self).as_write_session()
    }
}

/// Own `session` for `body` and log out (or release a pooled session to the
/// warm slot) before returning `body`'s result.
///
/// Teardown runs on every normal exit from `body` — `Ok`, `Err` propagated
/// with `?`, and early `return` — and is bounded by
/// [`super::policy::SESSION_LOGOUT_TIMEOUT`]. A logout error or timeout never
/// replaces `body`'s result: teardown is best-effort. `session` is dropped
/// before `with_session` returns, and also drops immediately if an outer
/// `timeout` cancels the whole future mid-`body` (releasing the connection
/// slot without sending `LOGOUT` on a possibly half-read stream).
///
/// `body` receives an owned guard rather than a borrowed `&mut`: stable Rust
/// cannot lend `&mut` into a closure's future across `.await` and reuse it
/// afterwards. Locking the uncontended guard once per scope keeps `session`
/// owned by the scope and lets `body` borrow `&mut` from it freely.
pub async fn with_session<S, T, F, Fut>(session: S, body: F) -> T
where
    S: ImapSession,
    F: FnOnce(OwnedMutexGuard<S>) -> Fut,
    Fut: Future<Output = T>,
{
    let slot = Arc::new(Mutex::new(session));
    let result = body(Arc::clone(&slot).lock_owned().await).await;
    let mut session = slot.lock().await;
    let _ = tokio::time::timeout(super::policy::SESSION_LOGOUT_TIMEOUT, session.logout()).await;
    result
}

/// The `async-imap`-backed [`ImapSession`]. Wraps an authenticated
/// `Session<T>` over any TLS stream the connection layer upgraded.
pub struct AsyncImapSession<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    session: Session<T>,
    gmail_message_ids: bool,
    condstore: bool,
    /// `ENABLE CONDSTORE` is pending: sent once, before the first EXAMINE, so
    /// servers that only report `HIGHESTMODSEQ` to CONDSTORE-aware clients do.
    enable_condstore: bool,
    /// The server advertised LIST-STATUS (RFC 5819), cached from the
    /// post-login `CAPABILITY`. Cleared for the session when a LIST-STATUS
    /// request is refused, so later calls go straight to a plain LIST.
    list_status: bool,
    /// Sticky per-session marker set once a LIST-STATUS command is refused,
    /// so later `capabilities()` refreshes cannot re-enable it.
    list_status_refused: bool,
    /// The mailbox the last successful SELECT/EXAMINE left selected, as
    /// named by the caller. A LIST-STATUS response need not carry STATUS
    /// for the selected mailbox (RFC 3501 §6.3.10), so its entry stays
    /// counter-less; cleared when a SELECT/EXAMINE fails.
    selected_mailbox: Option<String>,
}

impl<T> AsyncImapSession<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    /// Takes ownership of an already-authenticated `async-imap` session.
    pub fn new(session: Session<T>) -> Self {
        Self {
            session,
            gmail_message_ids: false,
            condstore: false,
            enable_condstore: false,
            list_status: false,
            list_status_refused: false,
            selected_mailbox: None,
        }
    }

    /// Send `ENABLE CONDSTORE` once, before the first EXAMINE or
    /// LIST-STATUS request, so servers that only report `HIGHESTMODSEQ` to
    /// CONDSTORE-aware clients do. A refusal only costs the fast path:
    /// without a reported modseq, callers compare flags as before. An IO
    /// failure means the connection is gone, so it propagates.
    async fn ensure_condstore_enabled(&mut self) -> Result<(), ProviderError> {
        if self.enable_condstore {
            self.enable_condstore = false;
            // RFC 7162 §3.1: after ENABLE CONDSTORE every EXAMINE reports
            // HIGHESTMODSEQ.
            if let Err(error) = self
                .session
                .run_command_and_check_ok("ENABLE CONDSTORE")
                .await
            {
                log::warn!("imap: ENABLE CONDSTORE refused: {error}");
                if matches!(error, async_imap::error::Error::Io(_)) {
                    return Err(map_imap_error(&error));
                }
            }
        }
        Ok(())
    }

    /// `NOOP` as a liveness probe for a parked session. Unsolicited responses
    /// it flushed out are discarded: nothing reads them, and the channel is
    /// bounded.
    ///
    /// Written out by hand: `async-imap`'s `noop` reports success when the
    /// stream has already ended, which is exactly the case this probe exists
    /// to catch. Only a tagged `OK` counts.
    pub async fn noop(&mut self) -> Result<(), ProviderError> {
        use async_imap::imap_proto::{Response, Status};
        let id = self
            .session
            .run_command("NOOP")
            .await
            .map_err(|e| map_imap_error(&e))?;
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            match response.parsed() {
                Response::Data {
                    status: Status::Bye,
                    ..
                } => return Err(map_imap_error(&async_imap::error::Error::ConnectionLost)),
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if tag.as_bytes() == id.as_bytes() => {
                    if *status != Status::Ok {
                        return Err(classify_tagged_response(
                            status,
                            outcome.code.as_ref(),
                            outcome.information.as_deref().unwrap_or_default(),
                        )
                        .into_provider_error());
                    }
                    break;
                }
                _ => {}
            }
        }
        while self.session.unsolicited_responses.try_recv().is_ok() {}
        Ok(())
    }
}

/// A command session the connection pool can park: an [`ImapSession`] with the
/// write surface and a liveness probe.
#[async_trait]
pub trait PooledSession: super::write::ImapWriteSession + Send {
    /// Verify the connection is still usable before reusing it.
    async fn noop(&mut self) -> Result<(), ProviderError>;
}

#[async_trait]
impl<T> PooledSession for AsyncImapSession<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    async fn noop(&mut self) -> Result<(), ProviderError> {
        AsyncImapSession::noop(self).await
    }
}

#[async_trait]
impl<T> ImapSession for AsyncImapSession<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    fn supports_label_extensions(&self) -> bool {
        self.gmail_message_ids
    }
    fn supports_condstore(&self) -> bool {
        self.condstore
    }
    fn supports_list_status(&self) -> bool {
        self.list_status
    }
    async fn watch_inbox(
        self: Box<Self>,
        watch: crate::provider::InboxWatch,
    ) -> Result<(), ProviderError> {
        use super::policy::{IDLE_COMMAND_TIMEOUT, IDLE_RENEW_INTERVAL};
        use async_imap::extensions::idle::IdleResponse;
        let mut session = self.session;
        loop {
            let mut idle = session.idle();
            tokio::time::timeout(IDLE_COMMAND_TIMEOUT, idle.init())
                .await
                .map_err(|_| {
                    ProviderError::TransientTransport("IMAP IDLE startup timed out".into())
                })?
                .map_err(|error| map_imap_error(&error))?;
            // Catch up after connecting or renewing: changes between the last sync
            // and EXAMINE/IDLE may already be reflected in the selected mailbox.
            // `idle_started` both marks IDLE healthy and requests that catch-up.
            watch.idle_started();
            let outcome = {
                let (wait, _interrupt) = idle.wait_with_timeout(IDLE_RENEW_INTERVAL);
                // The outer deadline is absolute: server keepalives must not postpone renewal.
                tokio::time::timeout(IDLE_RENEW_INTERVAL, wait).await
            };
            let notified = match outcome {
                Err(_) | Ok(Ok(IdleResponse::Timeout)) => false,
                Ok(Ok(IdleResponse::NewData(_))) => true,
                Ok(Ok(IdleResponse::ManualInterrupt)) => {
                    return Err(ProviderError::TransientTransport(
                        "IMAP IDLE connection closed".into(),
                    ))
                }
                Ok(Err(error)) => return Err(map_imap_error(&error)),
            };
            if notified {
                watch.changed();
            }
            session = tokio::time::timeout(IDLE_COMMAND_TIMEOUT, idle.done())
                .await
                .map_err(|_| {
                    ProviderError::TransientTransport("IMAP IDLE completion timed out".into())
                })?
                .map_err(|error| map_imap_error(&error))?;
        }
    }

    async fn select(&mut self, mailbox: &str) -> Result<MailboxStatus, ProviderError> {
        let result = self
            .session
            .select(mailbox)
            .await
            .map_err(|e| map_imap_error(&e));
        self.selected_mailbox = match &result {
            Ok(_) => Some(mailbox.to_string()),
            Err(_) => None,
        };
        result.map(|mb| MailboxStatus::from_mailbox(&mb))
    }

    async fn examine(&mut self, mailbox: &str) -> Result<MailboxStatus, ProviderError> {
        if let Err(error) = self.ensure_condstore_enabled().await {
            self.selected_mailbox = None;
            return Err(error);
        }
        let result = self
            .session
            .examine(mailbox)
            .await
            .map_err(|e| map_imap_error(&e));
        self.selected_mailbox = match &result {
            Ok(_) => Some(mailbox.to_string()),
            Err(_) => None,
        };
        result.map(|mb| MailboxStatus::from_mailbox(&mb))
    }

    async fn uid_search(&mut self, query: &str) -> Result<Vec<u32>, ProviderError> {
        let uids = self
            .session
            .uid_search(query)
            .await
            .map_err(|e| map_imap_error(&e))?;
        Ok(uids.into_iter().collect())
    }

    async fn uid_fetch(&mut self, uid_set: &str, items: &str) -> Result<Vec<Fetch>, ProviderError> {
        // Optional identity attributes belong on both identity tiers, never on
        // body/flag fetches. Only enable after post-login capability discovery.
        let extended;
        // A CONDSTORE flag fetch carries a `(CHANGEDSINCE n)` modifier after
        // the item list; extend only the list and keep the modifier.
        let (list, modifier) = match items.strip_prefix(super::fetch::FLAGS_ITEMS) {
            Some(rest) if rest.starts_with(" (CHANGEDSINCE ") => (super::fetch::FLAGS_ITEMS, rest),
            _ => (items, ""),
        };
        let items = if self.gmail_message_ids
            && matches!(
                list,
                super::fetch::IDENTITY_ITEMS
                    | super::fetch::INDEX_IDENTITY_ITEMS
                    | super::fetch::FLAGS_ITEMS
            ) {
            let extra = if list == super::fetch::FLAGS_ITEMS {
                "X-GM-LABELS"
            } else {
                "X-GM-MSGID X-GM-LABELS"
            };
            extended = format!(
                "{} {extra}){modifier}",
                list.strip_suffix(')').unwrap_or(list)
            );
            // Preserve the nested HEADER.FIELDS closing parentheses: remove
            // only the outer FETCH list delimiter.
            extended.as_str()
        } else {
            items
        };
        let stream = self
            .session
            .uid_fetch(uid_set, items)
            .await
            .map_err(|e| map_read_error(&e))?;
        let fetches: Vec<Result<Fetch, _>> = stream.collect().await;
        fetches
            .into_iter()
            .map(|f| f.map_err(|e| map_read_error(&e)))
            .collect()
    }

    async fn uid_gmail_threads(
        &mut self,
        uids: &[u32],
    ) -> Result<BTreeMap<u32, (u64, u64)>, ProviderError> {
        use async_imap::imap_proto::{AttributeValue, Response, Status};

        let mut rows = BTreeMap::new();
        if !self.gmail_message_ids || uids.is_empty() {
            return Ok(rows);
        }
        let uid_set = super::policy::uid_ranges(uids);
        // async-imap exposes MSGID on Fetch but has no THRID accessor.
        let request = self
            .session
            .run_command(format!("UID FETCH {uid_set} (UID X-GM-MSGID X-GM-THRID)"))
            .await
            .map_err(|error| map_imap_error(&error))?;
        let requested: BTreeSet<u32> = uids.iter().copied().collect();
        let mut conflict = false;
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(|error| map_imap_error(&async_imap::error::Error::Io(error)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            match response.parsed() {
                Response::Fetch(_, attributes) => {
                    let mut uid = None;
                    let mut message = None;
                    let mut thread = None;
                    for attribute in attributes {
                        match attribute {
                            AttributeValue::Uid(value) => uid = Some(*value),
                            AttributeValue::GmailMsgId(value) => message = Some(*value),
                            AttributeValue::GmailThrId(value) => thread = Some(*value),
                            _ => {}
                        }
                    }
                    if let (Some(uid), Some(message), Some(thread)) = (uid, message, thread) {
                        if requested.contains(&uid) && message != 0 && thread != 0 {
                            let pair = (message, thread);
                            conflict |= rows
                                .insert(uid, pair)
                                .is_some_and(|previous| previous != pair);
                        }
                    }
                }
                Response::Data {
                    status: Status::Bye,
                    ..
                } => {
                    return Err(map_imap_error(&async_imap::error::Error::ConnectionLost));
                }
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if tag.as_bytes() == request.as_bytes() => {
                    if *status != Status::Ok {
                        return Err(classify_tagged_response(
                            status,
                            outcome.code.as_ref(),
                            outcome.information.as_deref().unwrap_or_default(),
                        )
                        .into_provider_error());
                    }
                    if conflict {
                        return Err(ProviderError::InvalidOperation(
                            "Gmail returned conflicting conversation identifiers for a message"
                                .into(),
                        ));
                    }
                    return Ok(rows);
                }
                _ => {}
            }
        }
    }

    async fn uid_fetch_identity_index(
        &mut self,
        uids: &[u32],
    ) -> Result<
        Vec<(
            super::fetch::IdentityRow,
            super::rfc822::ThreadingHeaders,
            Option<u64>,
        )>,
        ProviderError,
    > {
        use async_imap::imap_proto::{AttributeValue, Response, Status};

        if uids.is_empty() {
            return Ok(Vec::new());
        }
        // Use the raw command path for both Gmail and plain IMAP:
        // async-imap exposes X-GM-MSGID on Fetch but has no THRID accessor,
        // and its typed `uid_fetch` swallows tagged NO/BAD responses (such as
        // `NO [AUTHENTICATIONFAILED]` after an earlier EXAMINE).
        let items = if self.gmail_message_ids {
            "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER.FIELDS (MESSAGE-ID IN-REPLY-TO REFERENCES DATE FROM SUBJECT)] X-GM-MSGID X-GM-THRID X-GM-LABELS)"
        } else {
            super::fetch::INDEX_IDENTITY_ITEMS
        };
        let requested: BTreeSet<u32> = uids.iter().copied().collect();
        let request = self
            .session
            .run_command(format!(
                "UID FETCH {} {items}",
                super::policy::uid_ranges(uids)
            ))
            .await
            .map_err(|error| map_imap_error(&error))?;
        let mut rows = Vec::new();
        let mut seen: BTreeMap<u32, (Option<u64>, Option<u64>)> = BTreeMap::new();
        let mut conflict = false;
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(|error| map_imap_error(&async_imap::error::Error::Io(error)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            match response.parsed() {
                Response::Fetch(_, attributes) => {
                    let mut uid = None;
                    let mut flags = Vec::new();
                    let mut size = 0u32;
                    let mut header_block: Vec<u8> = Vec::new();
                    let mut message = None;
                    let mut thread = None;
                    let mut labels = None;
                    for attribute in attributes {
                        match attribute {
                            AttributeValue::Uid(value) => uid = Some(*value),
                            // Raw flag strings are already wire spellings
                            // (`\Seen`, `$Forwarded`, …), matching what
                            // `flag_to_wire` renders for the typed path.
                            AttributeValue::Flags(values) => {
                                flags = values.iter().map(|flag| flag.to_string()).collect();
                            }
                            AttributeValue::Rfc822Size(value) => size = *value,
                            AttributeValue::BodySection { data, .. } => {
                                if let Some(data) = data {
                                    header_block = data.to_vec();
                                }
                            }
                            AttributeValue::GmailMsgId(value) if self.gmail_message_ids => {
                                message = Some(*value);
                            }
                            AttributeValue::GmailThrId(value) if self.gmail_message_ids => {
                                thread = Some(*value);
                            }
                            AttributeValue::GmailLabels(values) if self.gmail_message_ids => {
                                labels = Some(super::fetch::decode_gmail_labels(
                                    values.iter().map(|label| label.as_ref()),
                                ));
                            }
                            _ => {}
                        }
                    }
                    let Some(uid) = uid.filter(|uid| requested.contains(uid)) else {
                        continue;
                    };
                    let pair = (message, thread);
                    match seen.insert(uid, pair) {
                        Some(previous) if previous != pair => {
                            conflict = true;
                            continue;
                        }
                        Some(_) => continue,
                        None => {}
                    }
                    let mut inputs = super::fetch::parse_identity_headers(&header_block, size);
                    inputs.gmail_message_id = message;
                    let threading = super::fetch::parse_threading_headers(&header_block);
                    // A thread id is trusted only with its validated
                    // message id, mirroring `uid_gmail_threads`.
                    let thread = match (message, thread) {
                        (Some(message), Some(thread)) if message != 0 && thread != 0 => {
                            Some(thread)
                        }
                        _ => None,
                    };
                    rows.push((
                        super::fetch::IdentityRow {
                            uid,
                            flags,
                            inputs,
                            labels,
                        },
                        threading,
                        thread,
                    ));
                }
                Response::Data {
                    status: Status::Bye,
                    ..
                } => {
                    return Err(map_imap_error(&async_imap::error::Error::ConnectionLost));
                }
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if tag.as_bytes() == request.as_bytes() => {
                    if *status != Status::Ok {
                        return Err(classify_tagged_response(
                            status,
                            outcome.code.as_ref(),
                            outcome.information.as_deref().unwrap_or_default(),
                        )
                        .into_provider_error());
                    }
                    if conflict {
                        return Err(ProviderError::InvalidOperation(
                            "Gmail returned conflicting conversation identifiers for a message"
                                .into(),
                        ));
                    }
                    return Ok(rows);
                }
                _ => {}
            }
        }
    }

    async fn capabilities(&mut self) -> Result<Vec<String>, ProviderError> {
        let caps = self
            .session
            .capabilities()
            .await
            .map_err(|e| map_imap_error(&e))?;
        let capabilities: Vec<String> = caps
            .iter()
            .map(|cap| format!("{cap:?}").to_ascii_uppercase())
            .collect();
        self.gmail_message_ids = capabilities
            .iter()
            .any(|cap| super::write::capability_matches(cap, "X-GM-EXT-1"));
        let advertises = |name: &str| {
            capabilities
                .iter()
                .any(|cap| super::write::capability_matches(cap, name))
        };
        // QRESYNC implies CONDSTORE (RFC 7162 §3.2.3).
        self.condstore = advertises("CONDSTORE") || advertises("QRESYNC");
        self.enable_condstore = self.condstore && advertises("ENABLE");
        self.list_status = !self.list_status_refused && advertises("LIST-STATUS");
        Ok(capabilities)
    }

    async fn list_mailboxes(&mut self) -> Result<Vec<MailboxEntry>, ProviderError> {
        let stream = self
            .session
            .list(Some(""), Some("*"))
            .await
            .map_err(|e| map_imap_error(&e))?;
        let names: Vec<Result<async_imap::types::Name, _>> = stream.collect().await;
        let mut entries = Vec::with_capacity(names.len());
        for name in names {
            let name = name.map_err(|e| map_imap_error(&e))?;
            let (no_select, special_use) = mailbox_list_flags(name.attributes());
            entries.push(MailboxEntry {
                name: if self.gmail_message_ids {
                    native_list_string(name.name(), name.borrow_owner().borrow_owner())
                } else {
                    name.name().to_string()
                },
                delimiter: name.delimiter().map(|delimiter| {
                    if self.gmail_message_ids {
                        native_list_string(delimiter, name.borrow_owner().borrow_owner())
                    } else {
                        delimiter.to_string()
                    }
                }),
                no_select,
                special_use,
                status: None,
            });
        }
        Ok(entries)
    }

    async fn list_mailboxes_with_status(&mut self) -> Result<Vec<MailboxEntry>, ProviderError> {
        use async_imap::imap_proto::{MailboxDatum, Response, Status, StatusAttribute};

        if !self.list_status {
            return self.list_mailboxes().await;
        }
        self.ensure_condstore_enabled().await?;
        // Only the RETURN option — no RFC 5258 extended LIST options, so a
        // server without LIST-EXTENDED still answers. HIGHESTMODSEQ is
        // requested only when CONDSTORE was advertised (and enabled above
        // when the server also advertises ENABLE).
        let command = if self.condstore {
            "LIST \"\" \"*\" RETURN (STATUS (MESSAGES UIDNEXT UIDVALIDITY HIGHESTMODSEQ))"
        } else {
            "LIST \"\" \"*\" RETURN (STATUS (MESSAGES UIDNEXT UIDVALIDITY))"
        };
        let id = self
            .session
            .run_command(command)
            .await
            .map_err(|e| map_imap_error(&e))?;
        let mut entries: Vec<MailboxEntry> = Vec::new();
        let mut counters: BTreeMap<String, MailboxStatusCounters> = BTreeMap::new();
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            match response.parsed() {
                Response::MailboxData(MailboxDatum::List(data)) => {
                    let (no_select, special_use) = mailbox_list_flags(&data.name_attributes);
                    let name = if self.gmail_message_ids {
                        native_list_string(&data.name, &response.borrow_owner()[..])
                    } else {
                        data.name.to_string()
                    };
                    let delimiter = data.delimiter.as_ref().map(|delimiter| {
                        if self.gmail_message_ids {
                            native_list_string(delimiter, &response.borrow_owner()[..])
                        } else {
                            delimiter.to_string()
                        }
                    });
                    entries.push(MailboxEntry {
                        name,
                        delimiter,
                        no_select,
                        special_use,
                        status: None,
                    });
                }
                Response::MailboxData(MailboxDatum::Status { mailbox, status }) => {
                    let mailbox_name = if self.gmail_message_ids {
                        native_list_string(mailbox, &response.borrow_owner()[..])
                    } else {
                        mailbox.to_string()
                    };
                    let mut exists = None;
                    let mut uid_next = None;
                    let mut uid_validity = None;
                    let mut highest_modseq = None;
                    for attribute in status {
                        match attribute {
                            StatusAttribute::Messages(value) => exists = Some(*value),
                            StatusAttribute::UidNext(value) => uid_next = Some(*value),
                            StatusAttribute::UidValidity(value) => uid_validity = Some(*value),
                            StatusAttribute::HighestModSeq(value) if *value > 0 => {
                                highest_modseq = Some(*value)
                            }
                            _ => {}
                        }
                    }
                    // A STATUS without MESSAGES is incomplete; ignore it
                    // rather than guess at the folder's counters.
                    if let Some(exists) = exists {
                        counters.insert(
                            normalize_mailbox_key(&mailbox_name),
                            MailboxStatusCounters {
                                exists,
                                uid_next,
                                uid_validity,
                                highest_modseq,
                            },
                        );
                    }
                }
                Response::Data {
                    status: Status::Bye,
                    ..
                } => {
                    return Err(map_imap_error(&async_imap::error::Error::ConnectionLost));
                }
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if tag.as_bytes() == id.as_bytes() => {
                    if *status != Status::Ok {
                        let failure = classify_tagged_response(
                            status,
                            outcome.code.as_ref(),
                            outcome.information.as_deref().unwrap_or_default(),
                        );
                        let error = failure.into_provider_error();
                        if matches!(error, ProviderError::ReauthenticationRequired(_)) {
                            return Err(error);
                        }
                        self.list_status = false;
                        self.list_status_refused = true;
                        log::warn!(
                            "imap: LIST-STATUS refused ({error}); falling back to plain LIST"
                        );
                        return self.list_mailboxes().await;
                    }
                    break;
                }
                _ => {}
            }
        }
        for entry in &mut entries {
            if entry.no_select {
                continue;
            }
            // RFC 3501 §6.3.10: a server need not report STATUS for the
            // currently selected mailbox (its EXISTS etc. arrive untagged
            // on SELECT/EXAMINE instead), so never attach counters there —
            // the caller falls back to EXAMINE for that folder.
            if let Some(selected) = &self.selected_mailbox {
                let is_selected = if entry.name.eq_ignore_ascii_case("INBOX") {
                    entry.name.eq_ignore_ascii_case(selected)
                } else {
                    entry.name == *selected
                };
                if is_selected {
                    continue;
                }
            }
            if let Some(counters) = counters.get(&normalize_mailbox_key(&entry.name)) {
                entry.status = Some(*counters);
            }
        }
        Ok(entries)
    }

    #[cfg(test)]
    async fn run_command_capture_code(
        &mut self,
        command: &str,
    ) -> Result<Option<String>, ProviderError> {
        use async_imap::imap_proto::{Response, Status};
        let id = self
            .session
            .run_command(command)
            .await
            .map_err(|e| map_imap_error(&e))?;
        let mut captured: Option<String> = None;
        loop {
            let resp = self
                .session
                .read_response()
                .await
                .map_err(|io| map_imap_error(&async_imap::error::Error::Io(io)))?
                .ok_or_else(|| map_imap_error(&async_imap::error::Error::ConnectionLost))?;
            match resp.parsed() {
                Response::Data {
                    status: Status::Bye,
                    ..
                } => {
                    return Err(map_imap_error(&async_imap::error::Error::ConnectionLost));
                }
                Response::Data { outcome, .. } => {
                    if let Some(code) = outcome.code.as_ref() {
                        captured = Some(format!("{code:?}"));
                    }
                }
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if tag.as_bytes() == id.as_bytes() => {
                    match status {
                        Status::Ok => {}
                        Status::No | Status::Bad => {
                            return Err(classify_response_code(
                                outcome.code.as_ref(),
                                outcome.information.as_deref().unwrap_or_default(),
                            )
                            .into_provider_error());
                        }
                        _ => {
                            return Err(ProviderError::InvalidOperation(format!(
                                "unexpected tagged IMAP status: {status:?}"
                            )));
                        }
                    }
                    if let Some(code) = outcome.code.as_ref() {
                        captured = Some(format!("{code:?}"));
                    }
                    break;
                }
                _ => {}
            }
        }
        Ok(captured)
    }

    async fn create_mailbox(&mut self, mailbox: &str) -> Result<(), ProviderError> {
        self.session
            .create(mailbox)
            .await
            .map_err(|e| map_imap_error(&e))
    }

    async fn logout(&mut self) -> Result<(), ProviderError> {
        self.session.logout().await.map_err(|e| map_imap_error(&e))
    }

    fn as_write_session(&mut self) -> Option<&mut dyn super::write::ImapWriteSession> {
        // `AsyncImapSession<T>` implements `ImapWriteSession` below, so it can
        // be re-borrowed as the write surface.
        Some(self)
    }
}

/// Reduce a LIST response's name attributes to the entry's `\Noselect`
/// flag and special-use attribute, shared by the plain and LIST-STATUS
/// listings. RFC 6154 special-use attributes map to the design's backslash
/// spelling; captured as-is for Slice 3.
fn mailbox_list_flags(
    attributes: &[async_imap::imap_proto::NameAttribute<'_>],
) -> (bool, Option<String>) {
    use async_imap::imap_proto::NameAttribute;
    let mut no_select = false;
    let mut special_use = None;
    for attribute in attributes {
        match attribute {
            NameAttribute::NoSelect => no_select = true,
            NameAttribute::All => special_use = Some("\\All".to_string()),
            NameAttribute::Archive => special_use = Some("\\Archive".to_string()),
            NameAttribute::Drafts => special_use = Some("\\Drafts".to_string()),
            NameAttribute::Flagged => special_use = Some("\\Flagged".to_string()),
            NameAttribute::Junk => special_use = Some("\\Junk".to_string()),
            NameAttribute::Sent => special_use = Some("\\Sent".to_string()),
            NameAttribute::Trash => special_use = Some("\\Trash".to_string()),
            // The negotiated label extension also advertises this
            // system view. Never expose it as a creatable user label.
            NameAttribute::Extension(attribute)
                if attribute.eq_ignore_ascii_case("\\Important") =>
            {
                special_use.get_or_insert_with(|| "\\Important".to_string());
            }
            _ => {}
        }
    }
    (no_select, special_use)
}

/// The map key matching a STATUS mailbox name to its LIST entry: INBOX is
/// case-insensitive (RFC 3501 §5.1), every other name is exact.
fn normalize_mailbox_key(name: &str) -> String {
    if name.eq_ignore_ascii_case("INBOX") {
        "INBOX".to_string()
    } else {
        name.to_string()
    }
}

/// imap-proto borrows ASTRING contents without unescaping quoted strings.
/// Use their position in the owned response to distinguish quotes from literal
/// data: blindly unescaping a literal would address a different mailbox.
fn native_list_string(value: &str, response: &[u8]) -> String {
    let offset = (value.as_ptr() as usize).checked_sub(response.as_ptr() as usize);
    let quoted = offset.is_some_and(|offset| {
        offset > 0
            && offset
                .checked_add(value.len())
                .is_some_and(|end| end <= response.len())
            && response.get(offset - 1) == Some(&b'"')
    });
    if !quoted {
        return value.to_string();
    }
    let mut chars = value.chars().peekable();
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(|next| matches!(next, '\\' | '"')) {
            out.push(chars.next().expect("peeked escaped character"));
        } else {
            out.push(ch);
        }
    }
    out
}
/// whether it completed OK, and the first typed `CopyUid` seen (from either an
/// untagged `* OK [COPYUID ...]` — MOVE — or the tagged completion — COPY).
struct RawWriteOutcome {
    copyuid: Option<super::write::CopyUid>,
}

impl<T> AsyncImapSession<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    /// Run a raw tagged write command, capturing a typed `COPYUID` from either
    /// an UNTAGGED `* OK [COPYUID ...]` data response (the shape `UID MOVE`
    /// sends, before its `* n EXPUNGE` lines) or the TAGGED completion (the
    /// shape `UID COPY` sends). A tagged `NO [TRYCREATE]` becomes
    /// [`write::WriteError::TryCreate`] so the write layer can create the
    /// target and retry; every other `NO`/`BAD` is classified through the RFC
    /// 5530 map. The response codes borrow from the read buffer, so each is
    /// copied into an owned [`write::CopyUid`] before the next `read_response`.
    async fn run_write_command(
        &mut self,
        command: &str,
    ) -> Result<RawWriteOutcome, super::write::WriteError> {
        use async_imap::imap_proto::{Response, ResponseCode, Status};
        let id =
            self.session.run_command(command).await.map_err(|e| {
                super::write::WriteError::Provider(super::error::map_write_error(&e))
            })?;
        let mut copyuid: Option<super::write::CopyUid> = None;
        loop {
            let resp = self
                .session
                .read_response()
                .await
                .map_err(|io| {
                    super::write::WriteError::Provider(super::error::map_write_error(
                        &async_imap::error::Error::Io(io),
                    ))
                })?
                .ok_or_else(|| {
                    super::write::WriteError::Provider(super::error::map_write_error(
                        &async_imap::error::Error::ConnectionLost,
                    ))
                })?;
            match resp.parsed() {
                Response::Data {
                    status: Status::Bye,
                    ..
                } => {
                    return Err(super::write::WriteError::Provider(
                        super::error::map_write_error(&async_imap::error::Error::ConnectionLost),
                    ));
                }
                // Untagged data: MOVE's COPYUID arrives here. Keep the first.
                Response::Data { outcome, .. } => {
                    if copyuid.is_none() {
                        if let Some(code) = outcome.code.as_ref() {
                            copyuid = super::write::copyuid_from_code(code);
                        }
                    }
                }
                Response::Done {
                    tag,
                    status,
                    outcome,
                } => {
                    if tag.as_bytes() != id.as_bytes() {
                        continue;
                    }
                    match status {
                        Status::Ok => {
                            if copyuid.is_none() {
                                if let Some(code) = outcome.code.as_ref() {
                                    copyuid = super::write::copyuid_from_code(code);
                                }
                            }
                            return Ok(RawWriteOutcome { copyuid });
                        }
                        Status::No | Status::Bad => {
                            // A TRYCREATE is a distinct, typed outcome.
                            if matches!(outcome.code, Some(ResponseCode::TryCreate)) {
                                return Err(super::write::WriteError::TryCreate(
                                    outcome
                                        .information
                                        .as_deref()
                                        .unwrap_or("TRYCREATE")
                                        .to_string(),
                                ));
                            }
                            return Err(super::write::WriteError::Provider(
                                super::error::classify_write_completion(
                                    status,
                                    outcome.code.as_ref(),
                                    outcome.information.as_deref().unwrap_or_default(),
                                ),
                            ));
                        }
                        _ => {
                            return Err(super::write::WriteError::Provider(
                                ProviderError::InvalidOperation(format!(
                                    "unexpected tagged IMAP status: {status:?}"
                                )),
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Run a raw tagged write command that carries no COPYUID (STORE, EXPUNGE),
    /// mapping any `NO`/`BAD` through the RFC 5530 map. A `TRYCREATE` here would
    /// be unexpected (STORE/EXPUNGE do not create mailboxes), so it is left to
    /// the generic classifier.
    async fn run_write_command_plain(&mut self, command: &str) -> Result<(), ProviderError> {
        match self.run_write_command(command).await {
            Ok(_) => Ok(()),
            Err(error) => Err(error.into_provider_error()),
        }
    }
}

#[async_trait]
impl<T> super::write::ImapWriteSession for AsyncImapSession<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    async fn uid_store_labels(
        &mut self,
        uid_set: &str,
        op: super::write::StoreOp,
        labels: &[String],
    ) -> Result<(), ProviderError> {
        if !self.gmail_message_ids
            || labels.is_empty()
            || labels.iter().any(|l| {
                l.is_empty()
                    || l.chars().any(char::is_control)
                    || (l.starts_with('\\')
                        && !["\\Inbox", "\\Trash", "\\Spam"].contains(&l.as_str()))
                    || l.eq_ignore_ascii_case("INBOX")
            })
            || uid_set.is_empty()
            || uid_set
                .split(',')
                .any(|uid| uid.parse::<u32>().ok().filter(|uid| *uid > 0).is_none())
        {
            return Err(ProviderError::InvalidOperation(
                "Unsupported or invalid IMAP label mutation".into(),
            ));
        }
        let mut arguments = Vec::new();
        for label in labels {
            super::policy::check_mailbox_name_len(label.len())?;
            // Catalog names and X-GM-LABELS are already modified UTF-7 wire
            // names. Quote exactly once, without re-encoding ampersands.
            arguments.push(if label.starts_with('\\') {
                label.clone()
            } else {
                format!("\"{}\"", label.replace('\\', "\\\\").replace('"', "\\\""))
            });
        }
        let item = match op {
            super::write::StoreOp::Add => "+X-GM-LABELS",
            super::write::StoreOp::Remove => "-X-GM-LABELS",
        };
        self.run_write_command_plain(&format!(
            "UID STORE {uid_set} {item} ({})",
            arguments.join(" ")
        ))
        .await
    }
    async fn uid_store(
        &mut self,
        uid_set: &str,
        op: super::write::StoreOp,
        flags: &[String],
    ) -> Result<(), ProviderError> {
        let item = match op {
            super::write::StoreOp::Add => "+FLAGS.SILENT",
            super::write::StoreOp::Remove => "-FLAGS.SILENT",
        };
        let command = format!("UID STORE {uid_set} {item} ({})", flags.join(" "));
        self.run_write_command_plain(&command).await
    }

    async fn uid_copy(
        &mut self,
        uid_set: &str,
        dest: &str,
    ) -> super::write::WriteResult<super::write::CopyOutcome> {
        let outcome = self
            .run_write_command(&format!("UID COPY {uid_set} {dest}"))
            .await?;
        Ok(super::write::CopyOutcome {
            copyuid: outcome.copyuid,
        })
    }

    async fn uid_move(
        &mut self,
        uid_set: &str,
        dest: &str,
    ) -> super::write::WriteResult<super::write::CopyOutcome> {
        let outcome = self
            .run_write_command(&format!("UID MOVE {uid_set} {dest}"))
            .await?;
        Ok(super::write::CopyOutcome {
            copyuid: outcome.copyuid,
        })
    }

    async fn uid_expunge(&mut self, uid_set: &str) -> Result<(), ProviderError> {
        self.run_write_command_plain(&format!("UID EXPUNGE {uid_set}"))
            .await
    }

    async fn create_mailbox_arg(&mut self, arg: &str) -> super::write::WriteResult<()> {
        // `arg` is already an encoded, quoted mailbox token (build_mailbox_arg),
        // so we build the command directly rather than go through async-imap's
        // `create`, which quotes but does not modified-UTF-7-encode. A missing
        // parent surfaces as the typed TryCreate outcome.
        self.run_write_command(&format!("CREATE {arg}")).await?;
        Ok(())
    }

    async fn rename_mailbox_arg(
        &mut self,
        source: &str,
        destination: &str,
    ) -> Result<(), ProviderError> {
        self.run_write_command_plain(&format!("RENAME {source} {destination}"))
            .await
    }

    async fn delete_mailbox_arg(&mut self, arg: &str) -> Result<(), ProviderError> {
        self.run_write_command_plain(&format!("DELETE {arg}")).await
    }

    async fn append(
        &mut self,
        mailbox: &str,
        flags: &[String],
        content: &[u8],
    ) -> super::write::WriteResult<()> {
        // Validate + encode BEFORE any wire I/O. `prepare_append` returns the
        // modified-UTF-7 mailbox name (async-imap quotes it with `quote!`,
        // which only escapes `"`/`\`; the encoded name is ASCII, so a non-ASCII
        // Sent mailbox round trips as modified UTF-7, not raw UTF-8) and the
        // parenthesised flag list.
        let (encoded_mailbox, flag_list) = super::write::prepare_append(mailbox, flags, content)
            .map_err(super::write::WriteError::Provider)?;
        // The library `append` performs the `+`-continuation handshake and
        // writes the literal; a hand-rolled literal desynchronises the stream
        // (Phase 3 run 1). No INTERNALDATE: the server stamps "now".
        self.session
            .append(&encoded_mailbox, Some(&flag_list), None, content)
            .await
            .map_err(|e| super::write::map_append_error(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
    use tokio::task::JoinHandle;

    // Exercise async-imap's actual wire parser and error formatting without
    // a network server. Each response uses the request's real tag.
    fn scripted_client(
        responses: Vec<&'static str>,
    ) -> (async_imap::Client<DuplexStream>, JoinHandle<()>) {
        let (client, server) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move {
            let mut server = BufReader::new(server);
            server
                .get_mut()
                .write_all(b"* OK test server ready\r\n")
                .await
                .unwrap();
            for response in responses {
                let mut command = String::new();
                server.read_line(&mut command).await.unwrap();
                let tag = command.split_whitespace().next().expect("a tagged command");
                let response = format!("{}\r\n", response.replace("{tag}", tag));
                server
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        (async_imap::Client::new(client), task)
    }

    async fn scripted_session(
        response: &'static str,
    ) -> (AsyncImapSession<DuplexStream>, JoinHandle<()>) {
        let (client, task) = scripted_client(vec!["{tag} OK logged in", response]);
        let session = client.login("user", "password").await.unwrap();
        (AsyncImapSession::new(session), task)
    }

    fn rejected_commands() -> Vec<(&'static str, ProviderError)> {
        vec![
            (
                "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials",
                ProviderError::ReauthenticationRequired(String::new()),
            ),
            (
                "{tag} NO [UNAVAILABLE] Backend AUTHENTICATIONFAILED",
                ProviderError::RetryableServer(String::new()),
            ),
            (
                "{tag} NO [INUSE] Mailbox busy",
                ProviderError::RetryableServer(String::new()),
            ),
            (
                "{tag} NO [LIMIT] Too many requests",
                ProviderError::RetryableServer(String::new()),
            ),
            (
                "{tag} NO [OVERQUOTA] Storage exhausted",
                ProviderError::PermanentClientRejection(String::new()),
            ),
            (
                "{tag} NO [TRYCREATE] Missing mailbox",
                ProviderError::TransientTransport(String::new()),
            ),
            (
                "{tag} NO Permission denied",
                ProviderError::InvalidOperation(String::new()),
            ),
            (
                "{tag} BAD Command syntax error",
                ProviderError::InvalidOperation(String::new()),
            ),
        ]
    }

    fn assert_error_category(actual: &ProviderError, expected: &ProviderError, response: &str) {
        assert_eq!(
            std::mem::discriminant(actual),
            std::mem::discriminant(expected),
            "wrong error category for {response}: {actual:?}"
        );
    }

    #[tokio::test]
    async fn raw_commands_map_no_and_bad_completions_to_provider_errors() {
        for (response, expected) in rejected_commands() {
            let (mut session, server) = scripted_session(response).await;
            let err = session
                .run_command_capture_code("UID COPY 1 Archive")
                .await
                .unwrap_err();
            assert_error_category(&err, &expected, response);
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn raw_commands_preserve_successful_uid_response_codes() {
        for (response, expected) in [
            (
                "{tag} OK [COPYUID 7 1 9] copied",
                Some("CopyUid(7, [Uid(1)], [Uid(9)])"),
            ),
            (
                "{tag} OK [APPENDUID 7 9] appended",
                Some("AppendUid(7, [Uid(9)])"),
            ),
            ("{tag} OK complete", None),
            ("other BAD unrelated command\r\n{tag} OK complete", None),
        ] {
            let (mut session, server) = scripted_session(response).await;
            let code = session
                .run_command_capture_code("UID COPY 1 Archive")
                .await
                .unwrap();
            assert_eq!(code.as_deref(), expected, "{response}");
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn raw_commands_fail_when_the_server_sends_bye_or_drops_the_connection() {
        for response in [
            "* BYE [UNAVAILABLE] Shutting down",
            "* OK No command completion",
        ] {
            let (mut session, server) = scripted_session(response).await;
            let err = session
                .run_command_capture_code("UID COPY 1 Archive")
                .await
                .unwrap_err();
            assert!(
                matches!(err, ProviderError::TransientTransport(_)),
                "{err:?}"
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn typed_commands_map_actual_async_imap_error_formats() {
        for (response, expected) in rejected_commands() {
            // LOGOUT uses `code: ..., info: ...`; SELECT uses `outcome: ...`.
            let (mut session, server) = scripted_session(response).await;
            let err = session.logout().await.unwrap_err();
            assert_error_category(&err, &expected, response);
            server.await.unwrap();

            let (mut session, server) = scripted_session(response).await;
            let err = session.select("INBOX").await.unwrap_err();
            assert_error_category(&err, &expected, response);
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn login_maps_actual_async_imap_error_formats() {
        for (response, expected) in rejected_commands() {
            let (client, server) = scripted_client(vec![response]);
            let (err, _) = client.login("user", "password").await.unwrap_err();
            // A LOGIN `NO` without a code says the password was rejected
            // (RFC 3501 section 6.2.3); the other rows are unchanged.
            let expected = if response.contains("NO Permission denied") {
                ProviderError::ReauthenticationRequired(String::new())
            } else {
                expected
            };
            assert_error_category(
                &super::super::error::map_login_error(&err),
                &expected,
                response,
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn mailbox_names_and_diagnostics_do_not_become_response_codes() {
        for response in [
            "{tag} NO [NONEXISTENT] Unknown mailbox: INUSE",
            "{tag} NO [NONEXISTENT] Unknown mailbox: AUTHENTICATIONFAILED",
            "{tag} NO Unknown mailbox: OVERQUOTA",
            "{tag} NO Mailbox doesn't exist: [TRYCREATE]",
            "{tag} NO [UNAVAILABLE-LATER] Unrecognized code",
            "{tag} NO [ALERT] [AUTHENTICATIONFAILED] diagnostic only",
        ] {
            let (mut session, server) = scripted_session(response).await;
            let err = session
                .run_command_capture_code("UID COPY 1 INUSE")
                .await
                .unwrap_err();
            assert!(
                matches!(err, ProviderError::InvalidOperation(_)),
                "{response}: {err:?}"
            );
            server.await.unwrap();

            let (mut session, server) = scripted_session(response).await;
            let err = session.logout().await.unwrap_err();
            assert!(
                matches!(err, ProviderError::InvalidOperation(_)),
                "{response}: {err:?}"
            );
            server.await.unwrap();

            let (mut session, server) = scripted_session(response).await;
            let err = session.select("INUSE").await.unwrap_err();
            assert!(
                matches!(err, ProviderError::InvalidOperation(_)),
                "{response}: {err:?}"
            );
            server.await.unwrap();
        }
    }

    async fn logged_in_session(
        responses: Vec<&'static str>,
    ) -> (AsyncImapSession<DuplexStream>, JoinHandle<()>) {
        let (client, server) = scripted_client(responses);
        let session = client.login("user", "password").await.unwrap();
        (AsyncImapSession::new(session), server)
    }

    #[tokio::test]
    async fn with_session_logs_out_on_success_error_and_early_return() {
        // Success: body value survives and LOGOUT reaches the server.
        let (session, server) = logged_in_session(vec![
            "{tag} OK logged in",
            "* SEARCH 1 2 3\r\n{tag} OK SEARCH completed",
            "{tag} OK logout",
        ])
        .await;
        let result: Result<usize, ProviderError> =
            with_session(session, |mut session| async move {
                let uids = session.uid_search("ALL").await?;
                Ok(uids.len())
            })
            .await;
        assert_eq!(result.unwrap(), 3);
        server.await.unwrap();

        // `?` inside the body: error is preserved AND logout still runs.
        let (session, server) = logged_in_session(vec![
            "{tag} OK logged in",
            "{tag} NO [NONEXISTENT] Missing",
            "{tag} OK logout",
        ])
        .await;
        let result: Result<(), ProviderError> = with_session(session, |mut session| async move {
            session.examine("Missing").await?;
            Ok(())
        })
        .await;
        assert!(result.is_err());
        server.await.unwrap();

        // Early `return` inside the body: logout still runs.
        let (session, server) =
            logged_in_session(vec!["{tag} OK logged in", "{tag} OK logout"]).await;
        let result: Result<u32, ProviderError> = with_session(session, |_session| async move {
            return Ok(99);
        })
        .await;
        assert_eq!(result.unwrap(), 99);
        server.await.unwrap();

        let (session, server) =
            logged_in_session(vec!["{tag} OK logged in", "{tag} OK logout"]).await;
        let result: Result<(), ProviderError> = with_session(session, |_session| async move {
            return Err(ProviderError::NotFound);
        })
        .await;
        assert!(matches!(result, Err(ProviderError::NotFound)));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn with_session_never_lets_logout_failure_replace_the_body_result() {
        let (session, server) = logged_in_session(vec![
            "{tag} OK logged in",
            "{tag} NO [SERVERBUG] logout refused",
        ])
        .await;
        let result: Result<u32, ProviderError> =
            with_session(session, |_session| async move { Ok(42) }).await;
        assert_eq!(result.unwrap(), 42);
        server.await.unwrap();

        let (session, server) = logged_in_session(vec![
            "{tag} OK logged in",
            "{tag} NO [SERVERBUG] logout refused",
        ])
        .await;
        let result: Result<u32, ProviderError> =
            with_session(
                session,
                |_session| async move { Err(ProviderError::NotFound) },
            )
            .await;
        assert!(matches!(result, Err(ProviderError::NotFound)));
        server.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn with_session_bounds_a_stalled_logout_and_drops_the_connection() {
        use tokio::io::AsyncReadExt;

        let (client, server) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move {
            let mut server = BufReader::new(server);
            server
                .get_mut()
                .write_all(b"* OK test server ready\r\n")
                .await
                .unwrap();
            let mut line = String::new();
            server.read_line(&mut line).await.unwrap();
            let tag = line.split_whitespace().next().unwrap().to_string();
            server
                .get_mut()
                .write_all(format!("{tag} OK logged in\r\n").as_bytes())
                .await
                .unwrap();
            line.clear();
            server.read_line(&mut line).await.unwrap();
            assert!(line.to_ascii_uppercase().contains("LOGOUT"));
            // Stall on LOGOUT: read until the client gives up and closes.
            let mut buf = [0u8; 64];
            let mut saw_bytes_after_logout = false;
            loop {
                match server.get_mut().read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => saw_bytes_after_logout = true,
                }
            }
            assert!(
                !saw_bytes_after_logout,
                "no further command should be written after a stalled LOGOUT"
            );
        });
        let client = async_imap::Client::new(client);
        let raw = client.login("user", "password").await.unwrap();
        let session = AsyncImapSession::new(raw);

        let started = tokio::time::Instant::now();
        let result: Result<u32, ProviderError> =
            with_session(session, |_session| async move { Ok(7) }).await;
        assert_eq!(result.unwrap(), 7);
        assert_eq!(
            started.elapsed(),
            super::super::policy::SESSION_LOGOUT_TIMEOUT
        );

        // `with_session` already dropped the session after the timed-out
        // LOGOUT, closing the socket so the stalled server task sees EOF.
        tokio::time::timeout(std::time::Duration::from_secs(1), task)
            .await
            .expect("server should see EOF once with_session returns")
            .unwrap();
    }

    // `MailboxStatus` reads `\*` out of PERMANENTFLAGS as the keyword-storable
    // signal, independent of any live server.
    #[test]
    fn mailbox_status_reads_permanent_keywords_from_the_wildcard_flag() {
        use async_imap::types::Flag;
        let mut mb = Mailbox {
            exists: 3,
            uid_next: Some(42),
            uid_validity: Some(95479608),
            permanent_flags: vec![Flag::Seen, Flag::Flagged],
            ..Default::default()
        };
        let without = MailboxStatus::from_mailbox(&mb);
        assert_eq!(without.exists, 3);
        assert_eq!(without.uid_next, Some(42));
        assert_eq!(without.uid_validity, Some(95479608));
        assert!(!without.permanent_keywords);

        mb.permanent_flags.push(Flag::MayCreate);
        let with = MailboxStatus::from_mailbox(&mb);
        assert!(with.permanent_keywords);
    }
}
