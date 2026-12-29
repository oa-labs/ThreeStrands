//! The compose service: answers composer requests and runs the send queue,
//! Sent copies, and server-draft upkeep against each account's provider.

use crate::clock::unix_millis;
use crate::{
    auth::AccountAuth,
    db::{Database, DatabaseError},
    limits::MAX_ATTACHMENT_BYTES,
    mime::MimePart,
    provider::{DeliveryReceipt, MailProvider},
    AppError, AppResult,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

use super::mime::header;
use super::{json, Attachment, Draft, OutboxItem, Request};

const OUTBOX_POLL_INTERVAL: Duration = Duration::from_secs(2);
const OUTBOX_ERROR_INTERVAL: Duration = Duration::from_secs(30);

pub(super) struct DueDeliveries {
    owner: Option<String>,
    pub(super) by_account: HashMap<String, Vec<OutboxItem>>,
}

/// A short, plain-language note stored in `sent_copy_error` for a Sent-copy
/// job that failed. The message WAS sent; only the sender's own copy to the
/// Sent folder could not be saved. The transient transport/auth classes get a
/// stable "will retry" phrasing; the PERMANENT classes
/// ([`ProviderError::InvalidOperation`] / [`PermanentClientRejection`]) are
/// rewritten here from the provider's developer wording ("...refusing
/// permanently", APPEND/quota jargon, wire mailbox names) into one plain
/// sentence that states the fact the user needs: the message was sent, a copy
/// could not be saved to the Sent folder, and why in one short clause. Never
/// includes a path, host name, IMAP/Rust jargon, or a folder wire name.
pub(super) fn sent_copy_error_message(err: &crate::provider::ProviderError) -> String {
    use crate::provider::ProviderError;
    match err {
        ProviderError::InvalidOperation(message)
        | ProviderError::OperationRefused(message)
        | ProviderError::PermanentClientRejection(message) => permanent_sent_copy_message(message),
        ProviderError::ReauthenticationRequired(_) | ProviderError::Authentication(_) => {
            "Couldn't sign in to save the sent copy. Will retry.".into()
        }
        _ => "Couldn't save the sent copy yet. Will retry.".into(),
    }
}

/// Classify a PERMANENT Sent-copy failure (the provider's own, developer-worded
/// message) into one plain user sentence. Classification is by stable
/// substring of the provider messages this build produces; an unrecognised
/// permanent message falls back to a generic "couldn't be saved" sentence that
/// still never leaks jargon. Each class is pinned by a Rust test.
pub(super) fn permanent_sent_copy_message(provider_message: &str) -> String {
    const SENT_PREFIX: &str =
        "Your message was sent, but a copy couldn't be saved to your Sent folder";
    let lower = provider_message.to_ascii_lowercase();
    // Every provider message that names "the Sent mailbox" is about it being
    // absent or unreachable ("has no Sent mailbox configured", "the Sent
    // mailbox ... does not exist", "... is not available"), so one test covers
    // all three spellings.
    if lower.contains("sent mailbox") || lower.contains("no sent folder") {
        format!("{SENT_PREFIX} because no Sent folder is set up for this account.")
    } else if lower.contains("append limit") || lower.contains("too large") {
        format!("{SENT_PREFIX} because the message is too large for the Sent folder.")
    } else if lower.contains("over quota") || lower.contains("refused the append") {
        // The server said no without saying why; a full mailbox is the usual
        // cause, but do not claim more than we know.
        format!("{SENT_PREFIX} because your mail server refused to store it (your mailbox may be full).")
    } else if lower.contains("message-id") {
        format!("{SENT_PREFIX} because it is missing a Message-ID.")
    } else {
        format!("{SENT_PREFIX}.")
    }
}

#[derive(Clone)]
pub struct Correspondence {
    pub sending_identity: Arc<crate::scheduled_send::SendingIdentity>,
    pub database: Arc<Database>,
    /// Every connected account, shared with `AppState` in `lib.rs` (the same
    /// `Arc`, so add/remove/reconnect there is immediately visible here).
    /// Lets a draft addressed to any connected account resolve and send
    /// through *that* account's credentials, regardless of which account is
    /// active in the UI.
    pub accounts: crate::AccountRegistry,
    pub root: PathBuf,
    /// Provider work can run concurrently. Account changes and shutdown take
    /// the exclusive side before replacing credentials or purging mail.
    pub gate: Arc<tokio::sync::RwLock<()>>,
    pub edits: Arc<tokio::sync::Mutex<()>>,
    /// Serializes identity creation and schedule edits without blocking compose.
    pub scheduling: Arc<tokio::sync::Mutex<()>>,
    /// Serializes server draft pushes and deletions.
    pub draft_pushes: Arc<tokio::sync::Mutex<()>>,
    /// Tells the frontend when a draft's server copy changes state, or when
    /// a pull changed local drafts.
    pub draft_events: Arc<dyn Fn(crate::draft_push::DraftEvent) + Send + Sync>,
    /// Set to pull server drafts on the worker's next round.
    pub draft_pull_requested: Arc<std::sync::atomic::AtomicBool>,
}
impl Correspondence {
    pub fn resume_schedules(&self) -> AppResult<()> {
        let owner = self.schedule_owner(false).unwrap_or_default();
        Ok(self
            .database
            .overdue_schedules_owned(unix_millis(), true, &owner)?)
    }
    pub fn pause_account_schedules(&self, account: &str) -> AppResult<()> {
        let owner = self.schedule_owner(false).unwrap_or_default();
        Ok(self.database.pause_ready_sends_for_owned(account, &owner)?)
    }
    fn schedule_owner(&self, create: bool) -> AppResult<String> {
        let has_schedules = self.database.has_scheduled_sends()?;
        if !create && !has_schedules {
            return Err(AppError::message("No scheduled messages"));
        }
        (self.sending_identity)(create && !has_schedules).map_err(AppError::message)
    }
    fn authorize_schedule(&self, id: &str) -> AppResult<String> {
        let item = self
            .database
            .outbox()?
            .into_iter()
            .find(|o| o.id == id)
            .ok_or(DatabaseError::NotFound("Outbox item"))?;
        if let Some(schedule) = item.schedule {
            let owner = self.schedule_owner(false)?;
            if schedule.report.owner_installation_id != owner {
                return Err(DatabaseError::invalid(
                    "This message belongs to another sending computer",
                )
                .into());
            }
            Ok(owner)
        } else {
            Ok(String::new())
        }
    }
    async fn authorize_schedule_async(&self, id: &str) -> AppResult<String> {
        let service = self.clone();
        let id = id.to_string();
        crate::run_database_task(move || service.authorize_schedule(&id)).await
    }
    fn listed_outbox(&self) -> AppResult<serde_json::Value> {
        let owner = self.schedule_owner(false).ok();
        if let Some(owner) = &owner {
            self.database
                .refresh_schedule_reports(owner, unix_millis())?;
        }
        let mut items = self.database.outbox()?;
        for item in &mut items {
            if let Some(schedule) = &mut item.schedule {
                self.decorate_listed_schedule(schedule, owner.as_deref())?;
            }
        }
        serde_json::to_value(items).map_err(AppError::message)
    }
    fn decorate_listed_schedule(
        &self,
        schedule: &mut crate::scheduled_send::Schedule,
        owner: Option<&str>,
    ) -> AppResult<()> {
        schedule.can_manage = owner == Some(&schedule.report.owner_installation_id);
        if !schedule.can_manage {
            schedule.report.blocked_reason = Some("owner_unavailable".into());
        }
        schedule.visibility = self.database.schedule_visibility(schedule)?;
        Ok(())
    }
    fn listed_outbox_summaries(&self) -> AppResult<serde_json::Value> {
        let owner = self.schedule_owner(false).ok();
        if let Some(owner) = &owner {
            self.database
                .refresh_schedule_reports(owner, unix_millis())?;
        }
        let mut items = self.database.outbox_summaries()?;
        for item in &mut items {
            if let Some(schedule) = &mut item.schedule {
                self.decorate_listed_schedule(schedule, owner.as_deref())?;
            }
        }
        serde_json::to_value(items).map_err(AppError::message)
    }
    async fn auth_for(&self, account: &str) -> Option<AccountAuth> {
        self.accounts
            .lock()
            .await
            .get(account)
            .map(|connected| connected.auth.clone())
    }
    /// The backend a draft on `account` reads and sends through. Returned as
    /// a trait object so the compose pipeline never names a concrete service.
    pub async fn provider_for(&self, account: &str) -> AppResult<Arc<dyn MailProvider>> {
        let auth = self.auth_for(account).await.ok_or_else(|| {
            AppError::message(format!(
                "{account} is not connected. Reconnect it before continuing."
            ))
        })?;
        let database = self.database.clone();
        crate::run_database_task(move || auth.provider(&database)).await
    }
    /// Caches a draft's source message so drafting from it works offline later.
    async fn ensure_source_metadata(&self, id: &str, account: &str) -> AppResult<()> {
        if let Some(outbox_id) = id.strip_prefix("outbox-") {
            let item = self
                .database
                .outbox()?
                .into_iter()
                .find(|item| {
                    item.id == outbox_id && item.draft.account == account && item.state == "sent"
                })
                .ok_or_else(|| {
                    DatabaseError::invalid(
                        "Only a confirmed sent message from this account can be used",
                    )
                })?;
            let bytes = self.database.outbox_raw(outbox_id)?;
            let mut source =
                crate::provider::imap::rfc822::to_raw_message(&bytes, id, vec!["SENT".into()])
                    .map_err(AppError::message)?;
            source.thread_id = item.draft.thread_id.unwrap_or_else(|| id.to_string());
            self.database.put_message_metadata(id, &json(&source)?)?;
            return Ok(());
        }
        let missing = !self.database.has_message_metadata(id)?;
        if missing {
            let source = self.provider_for(account).await?.fetch_message(id).await?;
            self.database.put_message_metadata(id, &json(&source)?)?;
        }
        Ok(())
    }
    /// Read cached sending addresses without requiring a connected provider.
    /// Gmail discovers these during sync or an explicit settings refresh;
    /// delivery rechecks explicit Gmail aliases before claiming a send.
    async fn source_identities(&self, account: &str) -> Vec<crate::provider::SendingIdentity> {
        self.database
            .account_sending_identities(account)
            .unwrap_or_default()
    }
    /// The account the compose identity bootstrap runs against. Not the only
    /// account drafts can send from — see `auth_for`.
    async fn primary_auth(&self) -> Option<AccountAuth> {
        self.auth_for(&self.database.primary_account_id()).await
    }
    pub async fn is_connected(&self) -> bool {
        let Some(auth) = self.primary_auth().await else {
            return false;
        };
        auth.prime().await;
        auth.available()
    }
    /// Learns the primary account's address only while it is unknown: a
    /// pre-upgrade install, or a connect that never finished. An account's
    /// address doesn't change, so asking the server on every refresh only
    /// spends quota.
    pub async fn refresh_identity_if_unknown(&self) -> AppResult<()> {
        let Some(auth) = self.primary_auth().await else {
            return Ok(());
        };
        if identity_known(&auth.key(), self.database.compose_identity().is_ok()) {
            return Ok(());
        }
        self.refresh_identity().await.map(|_| ())
    }
    pub async fn refresh_identity(&self) -> AppResult<String> {
        let auth = self
            .primary_auth()
            .await
            .ok_or_else(|| AppError::message("No mail account is configured"))?;
        auth.prime().await;
        let identity = auth.provider(&self.database)?.sender_identity().await?;
        self.database.set_compose_identity(&identity)?;
        auth.accept_identity(&identity)?;
        self.database
            .adopt_mail_account(&identity, auth.mail_provider())?;
        // `accept_identity` rekeyed `auth` onto the real address; move its
        // registry entry so the map is keyed by that address too. Doing it
        // here covers every caller — startup, `connect_google`, and each
        // `sync_account` — rather than each remembering to.
        crate::rekey_placeholder_account(&self.accounts, &identity).await;
        Ok(identity)
    }
    /// Reads one draft with its server-copy status, off the async runtime
    /// and without the compose edit lock, exactly as the `GetDraft` request
    /// always has. MCP reads drafts through here instead of round-tripping
    /// JSON through [`Request::GetDraft`].
    pub async fn get_draft(&self, id: &str) -> AppResult<Draft> {
        let service = self.clone();
        let id = id.to_string();
        crate::run_database_task(move || -> AppResult<Draft> {
            let mut draft = service.database.draft(&id)?;
            draft.server_draft = service.database.server_draft_status(&draft)?;
            Ok(draft)
        })
        .await
    }

    /// Queues a draft for sending under the compose edit lock, exactly as
    /// the `Queue` request does. Re-queuing a draft already in the outbox
    /// at this revision returns the existing item.
    pub async fn queue(
        &self,
        id: &str,
        revision: i64,
        archive_on_send: bool,
    ) -> AppResult<OutboxItem> {
        let _edits = self.edits.lock().await;
        // Idempotent re-queue: if this draft is already in the outbox
        // (its editable row removed), return the existing item without
        // touching the provider — mirrors `Database::queue`'s own
        // early return, and avoids `draft(&id)` erroring on a draft
        // that was already consumed.
        if let Some(item) = self
            .database
            .outbox()?
            .into_iter()
            .find(|o| o.draft.id == id && o.draft.revision == revision)
        {
            return Ok(item);
        }
        // Resolve the account's sending identities and the Message-ID
        // domain from the provider BEFORE building the MIME, so the
        // From is validated against the current identity list and the
        // Message-ID carries the sender's domain (IMAP) or stays
        // `threestrands.local` (Gmail, the provider default). Both come
        // from the draft's own account's provider, not the active one.
        let draft = self.database.draft(id)?;
        let provider = self.provider_for(&draft.account).await?;
        let identities = provider.identities(&draft.account).await?;
        let message_id_domain = provider.message_id_domain(draft.sender_address())?;
        if self.signing_requested(&draft) {
            // Signing resolves the OS identity and signs, which can
            // block on a system prompt: run it on a blocking thread.
            // The compose edit lock stays held (it is not the database
            // or accounts lock), so the draft cannot change under the
            // queue; the database re-checks the revision regardless.
            let database = self.database.clone();
            let root = self.root.clone();
            let id = id.to_string();
            return tokio::task::spawn_blocking(move || {
                let store = crate::smime::platform_store();
                database.queue_with_signing(
                    &id,
                    revision,
                    archive_on_send,
                    &identities,
                    message_id_domain.as_deref(),
                    &root,
                    crate::correspondence::QueueSigning {
                        store: store.as_deref(),
                        now: std::time::SystemTime::now(),
                    },
                )
            })
            .await
            .map_err(|error| {
                AppError::message(format!("Signing this message was interrupted: {error}"))
            })?;
        }
        self.database.queue(
            id,
            revision,
            archive_on_send,
            &identities,
            message_id_domain.as_deref(),
            &self.root,
        )
    }

    /// Whether sending `draft` should sign, for choosing the blocking
    /// signing path: the draft's own choice wins, then the sending
    /// identity's sign-by-default preference. A preference read that
    /// fails is treated as "sign" so the signing path's own read
    /// reports the error instead of silently sending unsigned.
    fn signing_requested(&self, draft: &Draft) -> bool {
        if let Some(sign) = draft.sign {
            return sign;
        }
        match self
            .database
            .signing_preference(&draft.account, draft.sender_address())
        {
            Ok(Some(preference)) => preference.sign_by_default,
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// Schedules a draft under the scheduling lock, then the compose edit
    /// lock — the same order the `Schedule` request uses — authorizing the
    /// schedule owner before the body runs. Re-scheduling a draft already
    /// in the outbox at this revision returns the existing item.
    pub async fn schedule(
        &self,
        id: &str,
        revision: i64,
        selection: &crate::scheduled_send::Selection,
    ) -> AppResult<OutboxItem> {
        let _scheduling = self.scheduling.lock().await;
        let owner = self.schedule_owner_for_draft(id, revision).await?;
        let _edits = self.edits.lock().await;
        if let Some(item) = self
            .database
            .outbox()?
            .into_iter()
            .find(|o| o.draft.id == id && o.draft.revision == revision)
        {
            return Ok(item);
        }
        let draft = self.database.draft(id)?;
        let provider = self.provider_for(&draft.account).await?;
        if !provider.capabilities().send_supported {
            return Err(AppError::message(
                "Scheduled sending is not supported for this account yet",
            ));
        }
        let identities = provider.identities(&draft.account).await?;
        let message_id_domain = provider.message_id_domain(draft.sender_address())?;
        if self.signing_requested(&draft) {
            // As in `queue`: signing happens now, on a blocking
            // thread, with no database or accounts lock held; the
            // signed bytes are stored for the scheduled send.
            let database = self.database.clone();
            let root = self.root.clone();
            let id = id.to_string();
            let selection = selection.clone();
            return tokio::task::spawn_blocking(move || {
                let store = crate::smime::platform_store();
                database.schedule_draft_with_signing(
                    &id,
                    revision,
                    &selection,
                    &owner,
                    &identities,
                    message_id_domain.as_deref(),
                    &root,
                    unix_millis(),
                    crate::correspondence::QueueSigning {
                        store: store.as_deref(),
                        now: std::time::SystemTime::now(),
                    },
                )
            })
            .await
            .map_err(|error| {
                AppError::message(format!("Signing this message was interrupted: {error}"))
            })?;
        }
        self.database.schedule_draft(
            id,
            revision,
            selection,
            &owner,
            &identities,
            message_id_domain.as_deref(),
            &self.root,
            unix_millis(),
        )
    }

    /// Resolve ownership for an existing outbox revision, or obtain the sending
    /// identity for a new schedule. The caller holds the scheduling lock.
    async fn schedule_owner_for_draft(&self, id: &str, revision: i64) -> AppResult<String> {
        let service = self.clone();
        let id = id.to_string();
        crate::run_database_task(move || {
            if let Some(item) = service
                .database
                .outbox()?
                .into_iter()
                .find(|o| o.draft.id == id && o.draft.revision == revision)
            {
                return service.authorize_schedule(&item.id);
            }
            service.schedule_owner(true)
        })
        .await
    }

    pub async fn request(&self, request: Request) -> AppResult<serde_json::Value> {
        use Request::*;
        // Reads and reconciliation do not edit browser-owned drafts. In particular,
        // a slow or locked keychain during polling must not stall create/save.
        match &request {
            GetDraft { id } => {
                return serde_json::to_value(self.get_draft(id).await?).map_err(AppError::message);
            }
            Queue {
                id,
                revision,
                archive_on_send,
            } => {
                return serde_json::to_value(self.queue(id, *revision, *archive_on_send).await?)
                    .map_err(AppError::message);
            }
            Schedule {
                id,
                revision,
                selection,
            } => {
                return serde_json::to_value(self.schedule(id, *revision, selection).await?)
                    .map_err(AppError::message);
            }
            ListDraftSummaries | ListOutboxSummaries | GetOutboxItem { .. } => {
                let service = self.clone();
                return crate::run_database_task(move || match request {
                    ListDraftSummaries => {
                        let mut drafts = service.database.draft_summaries()?;
                        for draft in &mut drafts {
                            draft.server_draft = service.database.server_draft_status_for(
                                &draft.id,
                                &draft.account,
                                draft.revision,
                            )?;
                        }
                        serde_json::to_value(drafts).map_err(AppError::message)
                    }
                    ListOutboxSummaries => service.listed_outbox_summaries(),
                    GetOutboxItem { id } => {
                        serde_json::to_value(service.database.outbox_item(&id)?)
                            .map_err(AppError::message)
                    }
                    _ => unreachable!(),
                })
                .await;
            }
            ListOutbox => {
                let service = self.clone();
                return crate::run_database_task(move || service.listed_outbox()).await;
            }
            ListDrafts | ListScheduledSummaries => {
                let database = self.database.clone();
                return crate::run_database_task(move || match request {
                    ListDrafts => {
                        let mut drafts = database.drafts()?;
                        for draft in &mut drafts {
                            draft.server_draft = database.server_draft_status(draft)?;
                        }
                        serde_json::to_value(drafts).map_err(AppError::message)
                    }
                    _ => serde_json::to_value(database.scheduled_summaries()?)
                        .map_err(AppError::message),
                })
                .await;
            }
            Reconcile { id } => {
                self.reconcile(id).await?;
                return Ok(serde_json::Value::Null);
            }
            // Touches only the push queue, so it never waits behind an edit.
            PushDraft { id } => {
                let database = self.database.clone();
                let id = id.clone();
                crate::run_database_task(move || {
                    database.push_drafts_now(Some(&id), unix_millis())
                })
                .await?;
                return Ok(serde_json::Value::Null);
            }
            _ => {}
        }
        // Never hold a data lock while a user is choosing files; undo remains responsive.
        #[cfg(desktop)]
        let selected_files = if matches!(&request, Request::Attach { .. }) {
            rfd::AsyncFileDialog::new()
                .pick_files()
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let schedule_target = match &request {
            Reschedule { id, .. }
            | SendScheduledNow { id, .. }
            | Cancel { id }
            | Recover { id } => Some(id.clone()),
            _ => None,
        };
        // Keep first-time identity creation serialized through the schedule commit.
        // Never cache this authority: a missing/replaced keychain entry must still
        // pause persisted jobs rather than authorize them as a new installation.
        let _scheduling = if schedule_target.is_some() {
            Some(self.scheduling.lock().await)
        } else {
            None
        };
        let schedule_owner = if let Some(id) = schedule_target {
            self.authorize_schedule_async(&id).await?
        } else {
            String::new()
        };
        let _edits = self.edits.lock().await;
        match request {
            Identity => serde_json::to_value(self.compose_identity()?).map_err(AppError::message),
            ListDraftSummaries
            | ListOutboxSummaries
            | GetDraft { .. }
            | GetOutboxItem { .. }
            | ListDrafts
            | ListOutbox
            | ListScheduledSummaries
            | Reconcile { .. }
            | PushDraft { .. }
            | Queue { .. }
            | Schedule { .. } => unreachable!("handled before the compose lock"),
            SchedulingInfo => self.scheduling_info(),
            ScheduleChoices {
                local_time,
                time_zone,
            } => Ok(serde_json::to_value(
                crate::scheduled_send::choices(&local_time, &time_zone)
                    .map_err(DatabaseError::invalid)?,
            )
            .map_err(AppError::message)?),
            Reschedule {
                id,
                revision,
                selection,
            } => {
                self.reschedule(&id, revision, &selection, &schedule_owner)?;
                Ok(serde_json::Value::Null)
            }
            SendScheduledNow { id, revision } => {
                self.send_scheduled_now(&id, revision, &schedule_owner)?;
                Ok(serde_json::Value::Null)
            }
            Create {
                mode,
                source_id,
                account,
            } => serde_json::to_value(self.create_draft(mode, source_id, account).await?)
                .map_err(AppError::message),
            Handoff {
                handoff_id,
                account,
                mode,
                source_id,
                to,
                cc,
                subject,
                body,
            } => {
                let seed = HandoffSeed {
                    to,
                    cc,
                    subject,
                    body,
                };
                let handoff = self
                    .open_handoff(&handoff_id, &account, &mode, source_id, seed)
                    .await?;
                serde_json::to_value(handoff).map_err(AppError::message)
            }
            HandoffStatus { handoff_id } => {
                serde_json::to_value(self.handoff_status(&handoff_id)?).map_err(AppError::message)
            }
            CreateFromSent { source_id, account } => {
                serde_json::to_value(self.create_from_sent(&source_id, &account).await?)
                    .map_err(AppError::message)
            }
            SetAccount { id, account } => Ok(serde_json::to_value(
                self.database.set_draft_account(&id, &account)?,
            )
            .map_err(AppError::message)?),
            Identities { account } => Ok(serde_json::to_value(
                self.database.account_sending_identities(&account)?,
            )
            .map_err(AppError::message)?),
            SetFrom { id, from } => Ok(serde_json::to_value(
                self.database.set_draft_from(&id, from.as_deref())?,
            )
            .map_err(AppError::message)?),
            Save { draft } => {
                serde_json::to_value(self.save_draft(*draft)?).map_err(AppError::message)
            }
            ResolveConflict { id, keep_server } => Ok(serde_json::to_value(
                self.database.resolve_draft_conflict(&id, keep_server)?,
            )
            .map_err(AppError::message)?),
            RestoreDraft { id } => {
                serde_json::to_value(self.restore_draft(&id)?).map_err(AppError::message)
            }
            Discard { id } => {
                self.discard_draft(&id)?;
                Ok(serde_json::Value::Null)
            }
            Cancel { id } => {
                serde_json::to_value(self.cancel_or_recover(&id, false)?).map_err(AppError::message)
            }
            Recover { id } => {
                serde_json::to_value(self.cancel_or_recover(&id, true)?).map_err(AppError::message)
            }
            #[cfg(mobile)]
            Attach { .. } => Err(AppError::message(
                "Mail attachment selection is unavailable on mobile",
            )),
            #[cfg(desktop)]
            Attach { id } => serde_json::to_value(self.attach_files(&id, selected_files).await?)
                .map_err(AppError::message),
            AttachInline {
                id,
                name,
                mime,
                data,
            } => serde_json::to_value(self.attach_inline(&id, &name, &mime, &data)?)
                .map_err(AppError::message),
            ReadInline { id, attachment_id } => Ok(serde_json::Value::String(
                self.read_inline(&id, &attachment_id)?,
            )),
            RemoveAttachment { id, attachment_id } => {
                serde_json::to_value(self.remove_attachment(&id, &attachment_id)?)
                    .map_err(AppError::message)
            }
            FetchAttachment { id, attachment_id } => {
                serde_json::to_value(self.fetch_attachment(&id, &attachment_id).await?)
                    .map_err(AppError::message)
            }
        }
    }
    fn compose_identity(&self) -> AppResult<String> {
        self.database.compose_identity().map_err(|_| {
            AppError::message("Sender identity unavailable. Connect and refresh Gmail first.")
        })
    }

    async fn create_draft(
        &self,
        mode: String,
        source_id: Option<String>,
        account: Option<String>,
    ) -> AppResult<Draft> {
        let resolved_account = match account {
            Some(account) => account,
            None if mode == "new" => {
                if self.database.compose_identity().is_err() {
                    self.refresh_identity().await?;
                }
                self.database.compose_identity()?
            }
            None => return Err(DatabaseError::invalid("Reopen the thread before replying").into()),
        };
        if let Some(id) = &source_id {
            self.ensure_source_metadata(id, &resolved_account).await?;
        }
        // Keep new-message defaults and addressed-alias replies local,
        // including while the provider or keychain is unavailable.
        let identities = self.source_identities(&resolved_account).await;
        let draft = self
            .database
            .create_draft(&mode, source_id, &resolved_account, &identities)?;
        if mode == "new" {
            let _ = self.database.set_compose_identity(&resolved_account);
        }
        Ok(draft)
    }

    async fn create_from_sent(&self, source_id: &str, account: &str) -> AppResult<Draft> {
        self.ensure_source_metadata(source_id, account).await?;
        let identities = self.source_identities(account).await;
        self.database
            .create_draft_from_sent(source_id, account, &identities)
    }

    fn save_draft(&self, draft: Draft) -> AppResult<Draft> {
        let mut saved = self.database.save_draft(draft)?;
        saved.server_draft = self.database.server_draft_status(&saved)?;
        Ok(saved)
    }

    fn restore_draft(&self, id: &str) -> AppResult<Draft> {
        let mut restored = self.database.restore_discarded_draft(id)?;
        restored.server_draft = self.database.server_draft_status(&restored)?;
        Ok(restored)
    }

    fn discard_draft(&self, id: &str) -> AppResult<()> {
        self.database.discard_draft(id)?;
        self.cleanup()
    }

    fn handoff_status(&self, handoff_id: &str) -> AppResult<Option<crate::db::DraftHandoff>> {
        uuid::Uuid::parse_str(handoff_id)
            .map_err(|_| DatabaseError::invalid("Invalid handoff id"))?;
        Ok(self.database.draft_handoff_status(handoff_id)?)
    }

    fn scheduling_info(&self) -> AppResult<serde_json::Value> {
        let label = self
            .database
            .device_roster()?
            .into_iter()
            .find(|d| d.is_self)
            .and_then(|d| d.label)
            .unwrap_or_else(|| {
                gethostname::gethostname()
                    .to_string_lossy()
                    .chars()
                    .take(60)
                    .collect()
            });
        Ok(
            serde_json::json!({"deviceName":label,"sharing":self.database.cross_device_sync_enrolled()?}),
        )
    }

    fn reschedule(
        &self,
        id: &str,
        revision: i64,
        selection: &crate::scheduled_send::Selection,
        owner: &str,
    ) -> AppResult<()> {
        self.database.manage_schedule(
            id,
            revision,
            Some(selection),
            false,
            owner,
            unix_millis(),
        )?;
        Ok(())
    }

    fn send_scheduled_now(&self, id: &str, revision: i64, owner: &str) -> AppResult<()> {
        self.database
            .manage_schedule(id, revision, None, true, owner, unix_millis())?;
        Ok(())
    }

    fn cancel_or_recover(&self, id: &str, recover: bool) -> AppResult<Draft> {
        Ok(self.database.cancel_send(id, recover)?)
    }

    #[cfg(desktop)]
    async fn attach_files(
        &self,
        id: &str,
        selected_files: Vec<rfd::FileHandle>,
    ) -> AppResult<Draft> {
        let mut d = self.database.draft(id)?;
        if selected_files.is_empty() {
            return Ok(d);
        }
        let mut copied = Vec::new();
        let result = (|| -> AppResult<Draft> {
            for file in selected_files {
                let metadata = std::fs::metadata(file.path()).map_err(AppError::message)?;
                if !metadata.is_file() {
                    return Err(DatabaseError::invalid("Choose a regular file").into());
                }
                let size = metadata.len();
                if size + d.attachments.iter().map(|a| a.size).sum::<u64>()
                    > MAX_ATTACHMENT_BYTES as u64
                {
                    return Err(
                        DatabaseError::invalid("Attachments exceed the 18 MB local limit").into(),
                    );
                }
                let attachment = Attachment {
                    id: Uuid::new_v4().to_string(),
                    name: file.file_name(),
                    size,
                    mime: "application/octet-stream".into(),
                    ready: true,
                    message_id: None,
                    provider_id: None,
                    inline: false,
                    content_id: None,
                };
                let target = self.root.join(&attachment.id);
                copied.push(target.clone());
                // Limit the read even if the source grows after the metadata check.
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(file.path())
                    .map_err(AppError::message)?
                    .take((MAX_ATTACHMENT_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(AppError::message)?;
                if bytes.len() as u64 != size {
                    return Err(DatabaseError::conflict(
                        "File changed while attaching; select it again",
                    )
                    .into());
                }
                std::fs::write(target, bytes).map_err(AppError::message)?;
                d.attachments.push(attachment);
            }
            Ok(self.database.save_attachment_draft(d)?)
        })();
        if result.is_err() {
            for path in copied {
                let _ = std::fs::remove_file(path);
            }
        }
        result
    }

    fn attach_inline(&self, id: &str, name: &str, mime: &str, data: &str) -> AppResult<Draft> {
        let mime = mime.to_ascii_lowercase();
        if !crate::image_format::is_supported_raster_mime(&mime) {
            return Err(DatabaseError::invalid("Paste a supported image format").into());
        }
        let bytes = STANDARD
            .decode(data)
            .map_err(|_| DatabaseError::invalid("Pasted image data is invalid"))?;
        if bytes.is_empty() {
            return Err(DatabaseError::invalid("Pasted image is empty").into());
        }
        let mut d = self.database.draft(id)?;
        if bytes.len() as u64
            + d.attachments
                .iter()
                .map(|attachment| attachment.size)
                .sum::<u64>()
            > MAX_ATTACHMENT_BYTES as u64
        {
            return Err(DatabaseError::invalid("Attachments exceed the 18 MB local limit").into());
        }
        let attachment_id = Uuid::new_v4().to_string();
        let content_id = format!("{attachment_id}@threestrands.local");
        let safe_name = Path::new(name)
            .file_name()
            .and_then(|value| value.to_str())
            .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
            .unwrap_or("pasted-image")
            .to_string();
        let attachment = Attachment {
            id: attachment_id.clone(),
            name: safe_name,
            size: bytes.len() as u64,
            mime,
            ready: true,
            message_id: None,
            provider_id: None,
            inline: true,
            content_id: Some(content_id),
        };
        let target = self.root.join(&attachment_id);
        std::fs::write(&target, bytes).map_err(AppError::message)?;
        d.attachments.push(attachment);
        match self.database.save_attachment_draft(d) {
            Ok(saved) => Ok(saved),
            Err(error) => {
                let _ = std::fs::remove_file(target);
                Err(error.into())
            }
        }
    }

    fn read_inline(&self, id: &str, attachment_id: &str) -> AppResult<String> {
        // Queueing removes the editable draft row, but the UI keeps
        // rendering its reply optimistically during undo/delivery.
        // Resolve inline images from the outbox payload in that gap.
        let d = match self.database.draft(id) {
            Ok(draft) => draft,
            Err(draft_error) => self
                .database
                .outbox()?
                .into_iter()
                .find(|item| item.draft.id == id && item.state != "canceled")
                .map(|item| item.draft)
                .ok_or(draft_error)?,
        };
        let attachment = d
            .attachments
            .iter()
            .find(|attachment| attachment.id == attachment_id && attachment.inline)
            .ok_or(DatabaseError::NotFound("Inline image"))?;
        if !attachment.ready {
            return Err(AppError::message("Inline image is unavailable"));
        }
        let bytes = std::fs::read(self.root.join(&attachment.id))
            .map_err(|_| AppError::message("Inline image data is unavailable"))?;
        if bytes.len() as u64 != attachment.size {
            return Err(AppError::message("Inline image data is incomplete"));
        }
        Ok(format!(
            "data:{};base64,{}",
            attachment.mime,
            STANDARD.encode(bytes)
        ))
    }

    fn remove_attachment(&self, id: &str, attachment_id: &str) -> AppResult<Draft> {
        let mut d = self.database.draft(id)?;
        d.attachments.retain(|a| a.id != attachment_id);
        let d = self.database.save_attachment_draft(d)?;
        self.cleanup()?;
        Ok(d)
    }

    async fn fetch_attachment(&self, id: &str, attachment_id: &str) -> AppResult<Draft> {
        let mut d = self.database.draft(id)?;
        let a = d
            .attachments
            .iter_mut()
            .find(|a| a.id == attachment_id)
            .ok_or(DatabaseError::NotFound("Attachment"))?;
        let message = a
            .message_id
            .as_ref()
            .ok_or_else(|| DatabaseError::invalid("No attachment source"))?;
        // A sent local copy has all attachment bytes in its prepared MIME.
        // It must never be fetched using its synthetic ID at the provider.
        let local_source = if message.starts_with("outbox-") {
            self.ensure_source_metadata(message, &d.account).await?;
            Some(
                serde_json::from_str::<crate::mime::RawMessage>(
                    &self
                        .database
                        .message_metadata(message)?
                        .ok_or_else(|| AppError::message("Attachment source unavailable"))?,
                )
                .map_err(AppError::message)?,
            )
        } else {
            None
        };
        let provider = if local_source.is_none() {
            let provider = self.provider_for(&d.account).await?;
            if provider.sender_identity().await? != d.account {
                return Err(AppError::message("Reconnect the draft's account"));
            }
            Some(provider)
        } else {
            None
        };
        let data = if let (Some(provider), Some(provider_id)) = (&provider, &a.provider_id) {
            provider.attachment_bytes(message, provider_id).await?
        } else {
            let source = match local_source {
                Some(source) => source,
                None => {
                    provider
                        .as_ref()
                        .ok_or_else(|| AppError::message("Attachment source unavailable"))?
                        .fetch_message(message)
                        .await?
                }
            };
            fn find(part: &MimePart, attachment: &Attachment) -> Option<String> {
                let matches = if let Some(content_id) = &attachment.content_id {
                    header(part, "Content-ID")
                        .trim()
                        .trim_matches(['<', '>'])
                        .eq_ignore_ascii_case(content_id)
                } else {
                    crate::attachment_security::normalize_filename(&part.filename)
                        == attachment.name
                };
                if matches {
                    return part.body.data.clone();
                }
                part.parts.iter().find_map(|p| find(p, attachment))
            }
            URL_SAFE_NO_PAD
                .decode(
                    find(&source.payload, a)
                        .ok_or_else(|| AppError::message("Attachment content unavailable"))?
                        .trim_end_matches('='),
                )
                .map_err(AppError::message)?
        };
        if data.len() > MAX_ATTACHMENT_BYTES {
            return Err(DatabaseError::invalid("Attachment exceeds the 18 MB local limit").into());
        }
        std::fs::write(self.root.join(&a.id), &data).map_err(AppError::message)?;
        a.ready = true;
        a.size = data.len() as u64;
        Ok(self.database.save_attachment_draft(d)?)
    }

    /// The draft of a follow-up handoff. The first request creates it with
    /// the reviewed values, together with the handoff's record; every later
    /// one, including a retry after a lost response, finds that record and
    /// returns where the draft stands without making another. Nothing is
    /// queued or sent: the user sends from the composer as usual.
    async fn open_handoff(
        &self,
        handoff_id: &str,
        account: &str,
        mode: &str,
        source_id: Option<String>,
        seed: HandoffSeed,
    ) -> AppResult<crate::db::DraftHandoff> {
        uuid::Uuid::parse_str(handoff_id)
            .map_err(|_| DatabaseError::invalid("Invalid handoff id"))?;
        if let Some(existing) = self.database.draft_handoff_status(handoff_id)? {
            return Ok(existing);
        }
        if !self
            .database
            .list_accounts()?
            .iter()
            .any(|known| known.email.eq_ignore_ascii_case(account))
        {
            return Err(DatabaseError::invalid(
                "Choose a mail account on this device to draft from.",
            )
            .into());
        }
        seed.validate().map_err(DatabaseError::invalid)?;
        let source_id = match mode {
            "new" => None,
            "reply" | "replyAll" => {
                let source = source_id
                    .ok_or_else(|| DatabaseError::invalid("Choose the conversation to reply to"))?;
                self.ensure_source_metadata(&source, account).await?;
                Some(source)
            }
            _ => return Err(DatabaseError::invalid("Unknown compose mode").into()),
        };
        if let Some(source) = &source_id {
            // Never write a follow-up into a reply the user already started.
            let thread = self
                .database
                .message_metadata(source)
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str::<crate::mime::RawMessage>(&raw).ok())
                .map(|message| message.thread_id);
            let started = self.database.drafts()?.into_iter().any(|draft| {
                draft.account == account
                    && matches!(draft.mode.as_str(), "reply" | "replyAll")
                    && (draft.source_id.as_deref() == Some(source.as_str())
                        || (thread.is_some() && draft.thread_id == thread))
            });
            if started {
                return Err(DatabaseError::conflict(
                    "A reply to this conversation is already in Drafts. Open it there, or choose New Message.",
                )
                .into());
            }
        }
        let identities = self.source_identities(account).await;
        let mut draft =
            match self
                .database
                .build_draft(mode, source_id, account, &identities, false)?
            {
                super::model::BuiltDraft::New(draft) => draft,
                super::model::BuiltDraft::Existing(_) => {
                    return Err(DatabaseError::conflict(
                        "A reply to this conversation is already in Drafts.",
                    )
                    .into());
                }
            };
        seed.apply(&mut draft);
        let created = self.database.insert_handoff_draft(handoff_id, &mut draft)?;
        let mut handoff = self
            .database
            .draft_handoff_status(handoff_id)?
            .ok_or_else(|| AppError::message("The follow-up draft couldn't be found"))?;
        handoff.created = created;
        if let Some(draft) = &mut handoff.draft {
            draft.server_draft = self.database.server_draft_status(draft)?;
        }
        Ok(handoff)
    }

    pub fn cleanup(&self) -> AppResult<()> {
        self.database.purge_discarded_drafts(unix_millis())?;
        let mut retained: HashSet<String> = self
            .database
            .drafts()?
            .iter()
            .flat_map(|d| d.attachments.iter().map(|a| a.id.clone()))
            .collect();
        // Undo brings a discarded draft back with its files.
        retained.extend(self.database.discarded_draft_attachments()?);
        for item in self.database.outbox()? {
            if item.state != "canceled" {
                retained.extend(item.draft.attachments.iter().map(|a| a.id.clone()));
            }
        }
        for entry in std::fs::read_dir(&self.root).map_err(AppError::message)? {
            let entry = entry.map_err(AppError::message)?;
            let name = entry.file_name().to_string_lossy().to_string();
            if Uuid::parse_str(&name).is_ok() && !retained.contains(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
    pub async fn reconcile(&self, id: &str) -> AppResult<()> {
        let item = self
            .database
            .outbox()?
            .into_iter()
            .find(|o| o.id == id)
            .ok_or(DatabaseError::NotFound("Outbox item"))?;
        if item.state != "uncertain" {
            return Ok(());
        }
        self.authorize_schedule_async(id).await?;
        let provider = self.provider_for(&item.draft.account).await?;
        self.reconcile_with_provider(&item, provider.as_ref()).await
    }

    pub(super) async fn reconcile_with_provider(
        &self,
        item: &OutboxItem,
        provider: &dyn MailProvider,
    ) -> AppResult<()> {
        let id = &item.id;
        if provider.sender_identity().await? != item.draft.account {
            return Err(AppError::message("Reconnect the original sender account"));
        }
        if let Some(message) = provider
            .find_sent_copy(id, item.draft.sender_address())
            .await?
        {
            let owner = self.authorize_schedule_async(id).await?;
            self.database.mark_uncertain_send_sent(
                id,
                &message.provider_message_id,
                &owner,
                unix_millis(),
            )?;
            if let Some(thread_id) = message.thread_id.as_deref() {
                if self.database.archive_on_send(&item.id)? {
                    let _ = provider
                        .modify_thread(thread_id, &[], &["INBOX".to_string()])
                        .await;
                }
                let messages = provider.fetch_thread(thread_id).await?;
                let normalized = messages
                    .iter()
                    .filter(|message| !crate::sync::is_draft_message(message))
                    .map(crate::mime::normalize)
                    .collect::<Result<Vec<_>, _>>()?;
                self.database
                    .upsert_thread(&item.draft.account, &normalized)?;
            }
        } else if provider.capabilities().verifiable_delivery {
            return Err(AppError::message("Delivery is still uncertain. No automatic retry was made. Check Sent Mail before composing another message."));
        } else {
            // The provider keeps no server-side sent copy to confirm against
            // (`docs/imap-design.md`, "Sending": an uncertain SMTP result
            // can't be checked against the server because only we would have
            // `APPEND`ed the copy). `find_sent_copy` returning nothing is the
            // expected terminal outcome here, not an error — resolve to the
            // design's `Unverifiable` state so the send stops being re-checked
            // and is shown as "may have been sent" rather than retried.
            self.database.mark_unverifiable(id)?;
        }
        Ok(())
    }
    /// Take a fresh snapshot each round, including while another account
    /// is still delivering. Only accounts with due work get a worker.
    pub(super) async fn due_deliveries(&self) -> AppResult<DueDeliveries> {
        let _guard = self.gate.read().await;
        let service = self.clone();
        crate::run_database_task(move || service.collect_due_deliveries()).await
    }

    fn collect_due_deliveries(&self) -> AppResult<DueDeliveries> {
        let owner = self.schedule_owner(false).ok();
        let at = unix_millis();
        self.database
            .overdue_schedules_owned(at, false, owner.as_deref().unwrap_or(""))?;
        if let Some(owner) = &owner {
            self.database.refresh_schedule_reports(owner, at)?;
        }
        self.database
            .fail_sends_for_removed_accounts(owner.as_deref().unwrap_or(""))?;
        let mut by_account: HashMap<String, Vec<OutboxItem>> = HashMap::new();
        for item in self.database.due_outbox(at)? {
            // Only retry a failed preparation after its retry interval. The
            // first attempt and the existing scheduled-send policy are unaffected.
            if item.schedule.is_none()
                && matches!(item.state.as_str(), "undo_pending" | "ready")
                && !crate::provider::imap::smtp_prepare_retry_due(item.last_attempt_at, at)
            {
                continue;
            }
            by_account
                .entry(item.draft.account.clone())
                .or_default()
                .push(item);
        }
        Ok(DueDeliveries { owner, by_account })
    }

    pub(super) async fn process_due_account(
        &self,
        items: Vec<OutboxItem>,
        owner: Option<&str>,
        provider: AppResult<Arc<dyn MailProvider>>,
    ) {
        let Ok(provider) = provider else {
            for item in &items {
                if item.schedule.is_some() {
                    if let Err(error) = self.database.block_schedule(
                        &item.id,
                        owner.unwrap_or(""),
                        Some("account_disconnected"),
                        unix_millis(),
                    ) {
                        log::warn!(
                            "Outbox item {} failed to record disconnected schedule block: {error}",
                            item.id
                        );
                    }
                }
            }
            return;
        };
        let Ok(identity) = provider.sender_identity().await else {
            for item in &items {
                if item.schedule.is_some() {
                    if let Err(error) = self.database.block_schedule(
                        &item.id,
                        owner.unwrap_or(""),
                        Some("authorization"),
                        unix_millis(),
                    ) {
                        log::warn!(
                            "Outbox item {} failed to record authorization schedule block: {error}",
                            item.id
                        );
                    }
                }
            }
            return;
        };
        for item in items {
            if item
                .schedule
                .as_ref()
                .is_some_and(|s| Some(s.report.owner_installation_id.as_str()) != owner)
            {
                continue;
            }
            if item.draft.account != identity {
                if let Err(error) = self.database.pause_send_for_other_sender(&item.id) {
                    log::warn!(
                        "Outbox item {} failed to pause for mismatched sender: {error}",
                        item.id
                    );
                }
                continue;
            }
            if item.state == "uncertain" {
                if item.deadline <= unix_millis() {
                    if let Err(error) = self
                        .database
                        .defer_uncertain_send(&item.id, unix_millis() + 60_000)
                    {
                        log::warn!(
                            "Outbox item {} failed to defer uncertain send: {error}",
                            item.id
                        );
                        continue;
                    }
                    let _ = self.reconcile(&item.id).await;
                }
                continue;
            }
            if !["undo_pending", "ready", "scheduled"].contains(&item.state.as_str())
                || item.deadline > unix_millis()
            {
                continue;
            }
            if let Err(error) = self
                .send_due_item(
                    &item,
                    provider.as_ref(),
                    &identity,
                    owner.unwrap_or(""),
                    unix_millis(),
                )
                .await
            {
                log::warn!("Outbox item {} failed during tick: {error}", item.id);
            }
        }
    }

    /// Attempt one due, non-uncertain outbox item against `provider`: obtain a
    /// delivery permit, dispatch, and (on success) re-assert the archive and
    /// refetch the thread. Tests can inject a fake provider.
    ///
    /// Preparation happens before the durable delivery claim. A transient
    /// preparation failure leaves the item queued for a later attempt. A
    /// permanent failure leaves a restorable draft, and a scheduled send
    /// keeps its own blocking policy.
    pub(super) async fn send_due_item(
        &self,
        item: &OutboxItem,
        provider: &dyn MailProvider,
        identity: &str,
        owner: &str,
        at: i64,
    ) -> AppResult<()> {
        // Obtain authorization before claiming delivery; transport errors
        // after the claim are uncertain.
        let permit = match async {
            provider
                .validate_sending_identity(&item.draft.account, item.draft.sender_address())
                .await?;
            provider.prepare_delivery().await
        }
        .await
        {
            Ok(permit) => permit,
            Err(_) if item.schedule.is_some() => {
                self.database
                    .block_schedule(&item.id, owner, Some("provider_unavailable"), at)?;
                return Ok(());
            }
            Err(e) => {
                // A non-scheduled prepare failure must NOT abort the whole
                // tick (which would wedge every other account's queue).
                self.handle_prepare_failure(item, &e, owner, at)?;
                return Ok(());
            }
        };
        let mut item = item.clone();
        if item.schedule.is_some() {
            self.database.block_schedule(&item.id, owner, None, at)?;
            item = self
                .database
                .outbox()?
                .into_iter()
                .find(|o| o.id == item.id)
                .ok_or(DatabaseError::NotFound("Outbox item"))?;
        }
        let sent = self
            .dispatch_due(
                &item,
                at,
                provider.capabilities().client_saves_sent_copy,
                |raw, thread| async move { permit.send_once(&raw, thread.as_deref()).await },
            )
            .await?;
        if let Some(sent) = sent {
            if let Some(thread_id) = sent.thread_id.as_deref() {
                if self.database.archive_on_send(&item.id)? {
                    // Gmail attaches INBOX to the thread when the sent message
                    // lands, which would otherwise silently undo the archive
                    // done at queue time. Re-assert it here, before the refetch
                    // below, so the upserted thread reflects the archived state
                    // regardless of timing.
                    let _ = provider
                        .modify_thread(thread_id, &[], &["INBOX".to_string()])
                        .await;
                }
                if let Ok(messages) = provider.fetch_thread(thread_id).await {
                    // Server-draft cleanup is asynchronous; a saved draft may
                    // still accompany the sent copy in this provider response.
                    if let Ok(normalized) = messages
                        .iter()
                        .filter(|message| !crate::sync::is_draft_message(message))
                        .map(crate::mime::normalize)
                        .collect::<Result<Vec<_>, _>>()
                    {
                        self.database.upsert_thread(identity, &normalized)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Record a NON-scheduled item's `prepare_delivery` failure without
    /// claiming the row or bumping `attempts`. A transient failure leaves the
    /// item queued with a short retry note; a definite permanent failure moves
    /// it to `failed` (draft restorable) via a state-guarded UPDATE.
    fn handle_prepare_failure(
        &self,
        item: &OutboxItem,
        error: &crate::provider::ProviderError,
        owner: &str,
        at: i64,
    ) -> AppResult<()> {
        use crate::provider::ProviderError;
        match error {
            // Only an explicitly PERMANENT class fails the row: nothing was
            // sent, so the draft stays restorable. Guarded on the queued state
            // so a concurrent transition is not clobbered.
            ProviderError::InvalidOperation(_)
            | ProviderError::OperationRefused(_)
            | ProviderError::PermanentClientRejection(_) => {
                let message = error.to_string();
                self.fail_prepare(item, owner, at, &message)
            }
            // EVERYTHING ELSE stays queued with a plain note and is retried
            // behind the rate limiter, without claiming the row or bumping
            // `attempts`. That deliberately includes `ReauthenticationRequired`,
            // `Authentication`, `RateLimited`-style and `Other` errors: Gmail's
            // `prepare_delivery` fetches/refreshes an OAuth access token, so it
            // CAN fail with any of them, and until now such an item simply
            // stayed queued and sent once the account was reconnected. Failing
            // it would discard a send that used to survive. For an IMAP
            // account with a rejected password the same rule means the message
            // goes out after the user reconnects, instead of needing to be
            // restored and re-sent.
            ProviderError::ReauthenticationRequired(_) => self.note_prepare_retry(
                item,
                owner,
                at,
                "The mail server rejected the saved password. Reconnect this account and the message will be sent.",
            ),
            ProviderError::CertificateChanged(_) => self.note_prepare_retry(
                item,
                owner,
                at,
                "The mail server's security certificate changed. Review it in Settings → Mail Accounts and the message will be sent.",
            ),
            _ => self.note_prepare_retry(item, owner, at, "Can't reach the mail server. Will retry."),
        }
    }

    /// Leave a queued item queued: record a plain-language note and stamp
    /// `last_attempt_at` (NOT `attempts`, NOT `state`) so the retry gate
    /// rate-limits the next probe.
    fn note_prepare_retry(
        &self,
        item: &OutboxItem,
        owner: &str,
        at: i64,
        message: &str,
    ) -> AppResult<()> {
        self.database
            .note_send_prepare_retry(&item.id, message, owner, at)?;
        Ok(())
    }

    /// Move a queued item to `failed` with `message` via a state-guarded
    /// UPDATE (the same path `dispatch_due` uses for a definite send failure),
    /// so the draft stays restorable and a concurrent transition is not
    /// clobbered.
    fn fail_prepare(
        &self,
        item: &OutboxItem,
        owner: &str,
        at: i64,
        message: &str,
    ) -> AppResult<()> {
        self.database
            .fail_queued_send(&item.id, message, owner, at)?;
        Ok(())
    }
    /// Process due Sent-copy jobs oldest-first, even when there are no
    /// pending deliveries. The dedicated worker is their only automatic caller.
    /// Unavailable accounts are skipped without counting an attempt.
    pub(super) async fn process_sent_copy_jobs_with<F, Fut>(
        &self,
        at: i64,
        mut resolve: F,
    ) -> AppResult<()>
    where
        F: FnMut(String) -> Fut,
        Fut: std::future::Future<Output = Option<Arc<dyn MailProvider>>>,
    {
        let _guard = self.gate.read().await;
        // Resolve availability before applying the work cap. Otherwise a full
        // batch belonging to unavailable accounts can starve every later job.
        let accounts = self.database.sent_copy_job_accounts(at)?;
        let mut providers = HashMap::new();
        for account in accounts {
            if let Some(provider) = resolve(account.clone()).await {
                providers.insert(account, provider);
            }
        }
        if providers.is_empty() {
            return Ok(());
        }
        let available: Vec<&str> = providers.keys().map(String::as_str).collect();
        // Only eligible jobs load raw MIME, still oldest-first and bounded.
        let due = self.database.due_sent_copy_jobs(
            at,
            &available,
            crate::provider::imap::SENT_COPY_MAX_JOBS_PER_TICK as i64,
        )?;
        for job in due {
            if let Some(provider) = providers.get(&job.account) {
                self.run_sent_copy_job(
                    provider.as_ref(),
                    &job.id,
                    &job.raw,
                    &job.state,
                    job.attempts,
                    job.append_attempted,
                    at,
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Run ONE Sent-copy job against `provider` and persist its outcome. Taken
    /// as `&dyn MailProvider` (like `send_due_item`) so a test injects a fake.
    /// Translates the provider's `SentCopyStep`/error into job state:
    ///
    /// * `Ok(Done)`             -> 'done'.
    /// * `Ok(Recheck{after})`   -> 'verify', next_at = now + after.
    /// * transient error        -> attempts+1, next_at from the backoff
    ///   schedule (never earlier than the settle window), state kept, a short
    ///   `sent_copy_error`; at MAX attempts -> 'abandoned'.
    /// * permanent error        -> 'abandoned' immediately with a plain error.
    ///
    /// A write-ahead flag (`sent_copy_append_attempted=1`) is set BEFORE the
    /// provider call so a crash mid-APPEND is remembered. The outbox `state`
    /// and `provider_id` are NEVER touched here.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_sent_copy_job(
        &self,
        provider: &dyn MailProvider,
        id: &str,
        raw: &[u8],
        state: &str,
        attempts: i64,
        append_attempted: bool,
        at: i64,
    ) -> AppResult<()> {
        use crate::provider::{ProviderError, SentCopyPhase, SentCopyRequest, SentCopyStep};

        let phase = if state == "verify" {
            SentCopyPhase::Verify
        } else {
            SentCopyPhase::Pending
        };

        // Write-ahead: in the pending phase, a copy may be APPENDed, so remember
        // the attempt BEFORE calling the provider. A crash mid-APPEND then has
        // append_attempted=1 recorded, so a resumed job never counts a found
        // copy as the server's own (the evidence rule). The verify phase never
        // appends, so it does not re-flag.
        if phase == SentCopyPhase::Pending && !append_attempted {
            self.database.mark_sent_copy_append_attempted(id, at)?;
        }

        let request = SentCopyRequest {
            raw: raw.to_vec(),
            outbox_id: id.to_string(),
            append_attempted,
            phase,
        };

        match provider.save_sent_copy(&request).await {
            Ok(SentCopyStep::Done) => {
                self.database.complete_sent_copy_job(id, at)?;
            }
            Ok(SentCopyStep::Recheck { after }) => {
                let next_at = at + after.as_millis() as i64;
                self.database.recheck_sent_copy_job(id, next_at, at)?;
            }
            Err(err) => {
                let permanent = matches!(
                    err,
                    ProviderError::InvalidOperation(_)
                        | ProviderError::OperationRefused(_)
                        | ProviderError::PermanentClientRejection(_)
                );
                let message = sent_copy_error_message(&err);
                if permanent {
                    self.database.abandon_sent_copy_job(id, &message, at)?;
                } else {
                    // Transient: count the attempt and reschedule from the
                    // backoff (floored at the settle window), or abandon at the
                    // cap. The state is KEPT (a verify stays verify).
                    let new_attempts = attempts + 1;
                    if new_attempts as u32 >= crate::provider::imap::SENT_COPY_MAX_ATTEMPTS {
                        self.database.abandon_sent_copy_job_after_attempts(
                            id,
                            new_attempts,
                            &message,
                            at,
                        )?;
                    } else {
                        let next_at = at
                            + crate::provider::imap::sent_copy_backoff(attempts as u32).as_millis()
                                as i64;
                        self.database.retry_sent_copy_job(
                            id,
                            new_attempts,
                            next_at,
                            &message,
                            at,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) async fn dispatch_due<F, Fut>(
        &self,
        item: &OutboxItem,
        at: i64,
        seed_sent_copy: bool,
        deliver: F,
    ) -> AppResult<Option<DeliveryReceipt>>
    where
        F: FnOnce(Vec<u8>, Option<String>) -> Fut,
        Fut: std::future::Future<Output = Result<DeliveryReceipt, (bool, String)>>,
    {
        let raw = self.database.outbox_raw(&item.id)?;
        let owner = if item.schedule.is_some() {
            self.authorize_schedule_async(&item.id).await?
        } else {
            String::new()
        };
        let claimed = self.database.claim_due_send(
            &item.id,
            at,
            at.saturating_sub(crate::scheduled_send::DISPATCH_GRACE_MS),
            item.schedule.as_ref().map(|s| s.report.report_revision),
            &owner,
        )?;
        if claimed != 1 {
            return Ok(None);
        }
        match deliver(raw, item.draft.thread_id.clone()).await {
            Ok(sent) => {
                // Record the send accepted. When the provider saves its own
                // Sent copy as a durable job (IMAP: `seed_sent_copy` is the
                // `client_saves_sent_copy` capability read at the call site),
                // seed that job in the SAME UPDATE so no window exists where a
                // send is 'sent' but its Sent-copy job is lost. The job's first
                // attempt is scheduled `sent_at + SENT_COPY_SETTLE` (millis), so
                // a server that saves its own copy is given the settle window to
                // do so before first-send detection looks. Gmail-like providers
                // pass `seed_sent_copy=false` and every sent_copy_* column stays
                // NULL/default.
                let sent_copy_next_at = seed_sent_copy
                    .then(|| at + crate::provider::imap::SENT_COPY_SETTLE.as_millis() as i64);
                self.database.record_send_accepted(
                    &item.id,
                    &sent.provider_message_id,
                    sent_copy_next_at,
                    &owner,
                    at,
                )?;
                Ok(Some(sent))
            }
            Err((definite, message)) => {
                self.database
                    .record_send_failed(&item.id, definite, &message, &owner, at)?;
                Ok(None)
            }
        }
    }
    pub async fn run(self) {
        let service = self.clone();
        self.run_with(move |account| {
            let service = service.clone();
            async move { service.provider_for(&account).await }
        })
        .await;
    }

    pub(super) async fn run_with<F, Fut>(&self, provider_for: F)
    where
        F: Fn(String) -> Fut + Clone + Send + Sync + 'static,
        Fut: std::future::Future<Output = AppResult<Arc<dyn MailProvider>>> + Send + 'static,
    {
        tokio::join!(
            self.run_deliveries(provider_for.clone()),
            self.run_sent_copies(provider_for),
        );
    }

    async fn run_deliveries<F, Fut>(&self, provider_for: F)
    where
        F: Fn(String) -> Fut + Clone + Send + Sync + 'static,
        Fut: std::future::Future<Output = AppResult<Arc<dyn MailProvider>>> + Send + 'static,
    {
        let mut workers = tokio::task::JoinSet::new();
        let mut active = HashMap::new();
        loop {
            while let Some(result) = workers.try_join_next_with_id() {
                let id = match result {
                    Ok((id, ())) => id,
                    Err(error) => {
                        log::warn!("Outbox delivery worker stopped: {error}");
                        error.id()
                    }
                };
                active.retain(|_, worker| *worker != id);
            }
            let mut delay = OUTBOX_POLL_INTERVAL;
            match self.due_deliveries().await {
                Ok(DueDeliveries { owner, by_account }) => {
                    for (account, items) in by_account {
                        active.entry(account.clone()).or_insert_with(|| {
                            let service = self.clone();
                            let provider_for = provider_for.clone();
                            let owner = owner.clone();
                            workers
                                .spawn(async move {
                                    let _guard = service.gate.read().await;
                                    let provider = provider_for(account).await;
                                    service
                                        .process_due_account(items, owner.as_deref(), provider)
                                        .await;
                                })
                                .id()
                        });
                    }
                }
                Err(error) => {
                    log::warn!("Could not check for due Outbox messages: {error}");
                    delay = OUTBOX_ERROR_INTERVAL;
                }
            }
            tokio::time::sleep(delay).await;
        }
    }

    async fn run_sent_copies<F, Fut>(&self, provider_for: F)
    where
        F: Fn(String) -> Fut,
        Fut: std::future::Future<Output = AppResult<Arc<dyn MailProvider>>>,
    {
        loop {
            let result = self
                .process_sent_copy_jobs_with(unix_millis(), |account| async {
                    provider_for(account).await.ok()
                })
                .await;
            let delay = match result {
                Ok(()) => OUTBOX_POLL_INTERVAL,
                Err(error) => {
                    log::warn!("Could not process Sent-folder copies: {error}");
                    OUTBOX_ERROR_INTERVAL
                }
            };
            tokio::time::sleep(delay).await;
        }
    }
}

/// Whether the primary account's address is already established: its key is
/// a real address and a sending identity has been recorded.
/// The reviewed values a follow-up draft starts with.
struct HandoffSeed {
    to: String,
    cc: String,
    subject: String,
    body: String,
}

impl HandoffSeed {
    fn validate(&self) -> Result<(), String> {
        use crate::meeting_policy::{
            MAX_FOLLOW_UP_BODY_BYTES, MAX_FOLLOW_UP_RECIPIENTS, MAX_FOLLOW_UP_SUBJECT_CHARS,
        };
        if self.subject.chars().count() > MAX_FOLLOW_UP_SUBJECT_CHARS
            || self.subject.contains(['\r', '\n'])
        {
            return Err(format!(
                "Shorten the subject to {MAX_FOLLOW_UP_SUBJECT_CHARS} characters on one line."
            ));
        }
        if self.body.len() > MAX_FOLLOW_UP_BODY_BYTES {
            return Err("The follow-up is too long to start a draft with. Shorten it.".into());
        }
        let recipients = super::addresses(&self.to)?.len() + super::addresses(&self.cc)?.len();
        if recipients > MAX_FOLLOW_UP_RECIPIENTS {
            return Err(format!(
                "A follow-up can start with at most {MAX_FOLLOW_UP_RECIPIENTS} recipients."
            ));
        }
        Ok(())
    }

    /// A new message takes the reviewed recipients and subject; a reply keeps
    /// its own, as any reply does. Either way the reviewed text comes first,
    /// with the signature after it, and nothing goes in Bcc.
    fn apply(self, draft: &mut super::Draft) {
        if draft.mode == "new" {
            draft.to = self.to;
            draft.cc = self.cc;
            draft.subject = self.subject;
        }
        draft.bcc = String::new();
        let authored = self.body.encode_utf16().count();
        draft.body = format!("{}{}", self.body, draft.body);
        if let Some(signature) = &mut draft.signature {
            signature.text_offset = authored;
        }
    }
}

fn identity_known(key: &str, has_compose_identity: bool) -> bool {
    !crate::auth::is_placeholder_key(key) && has_compose_identity
}

#[cfg(test)]
mod identity_refresh_tests {
    use super::identity_known;

    #[test]
    fn the_address_is_learned_only_while_unknown() {
        assert!(identity_known("you@example.com", true));
        assert!(!identity_known("default", true), "a pre-upgrade install");
        assert!(
            !identity_known("pending", true),
            "a connect that never finished"
        );
        assert!(
            !identity_known("you@example.com", false),
            "no sending identity yet"
        );
    }
}

#[cfg(test)]
mod handoff_seed_tests {
    use super::HandoffSeed;
    use crate::meeting_policy::{MAX_FOLLOW_UP_BODY_BYTES, MAX_FOLLOW_UP_SUBJECT_CHARS};

    fn seed(subject: &str, body: &str) -> HandoffSeed {
        HandoffSeed {
            to: "ann@example.org, Bo <bo@example.org>".into(),
            cc: String::new(),
            subject: subject.into(),
            body: body.into(),
        }
    }

    fn draft(mode: &str) -> super::Draft {
        serde_json::from_value(serde_json::json!({
            "id": "d", "revision": 0, "account": "me@example.com", "mode": mode,
            "sourceId": null, "threadId": null, "replyId": null, "references": [],
            "to": "cy@example.org", "cc": "", "bcc": "x@example.org", "subject": "Re: Plan",
            "body": "\n\nOn Monday, Cy wrote:\n> hi", "attachments": [], "updatedAt": 0,
            "signature": {"id": "s", "name": "S", "html": "<p>S</p>", "text": "S", "automatic": true, "htmlOffset": 0, "textOffset": 0}
        }))
        .unwrap()
    }

    #[test]
    fn limits_hold_below_at_and_above() {
        assert!(seed(&"s".repeat(MAX_FOLLOW_UP_SUBJECT_CHARS), "b")
            .validate()
            .is_ok());
        assert!(seed(&"s".repeat(MAX_FOLLOW_UP_SUBJECT_CHARS + 1), "b")
            .validate()
            .is_err());
        assert!(seed("Line\nbreak", "b").validate().is_err());
        assert!(seed("s", &"b".repeat(MAX_FOLLOW_UP_BODY_BYTES))
            .validate()
            .is_ok());
        assert!(seed("s", &"b".repeat(MAX_FOLLOW_UP_BODY_BYTES + 1))
            .validate()
            .is_err());
    }

    #[test]
    fn a_new_message_takes_the_reviewed_values_and_a_reply_keeps_its_own_recipients() {
        let mut new = draft("new");
        seed("Follow-up: Sync", "Decided: ship.").apply(&mut new);
        assert_eq!(new.to, "ann@example.org, Bo <bo@example.org>");
        assert_eq!(new.subject, "Follow-up: Sync");
        assert_eq!(new.bcc, "", "nothing goes in Bcc");
        assert!(new.body.starts_with("Decided: ship."));
        assert_eq!(new.signature.unwrap().text_offset, "Decided: ship.".len());

        let mut reply = draft("replyAll");
        seed("Ignored", "Thanks — notes below.").apply(&mut reply);
        assert_eq!(reply.to, "cy@example.org");
        assert_eq!(reply.subject, "Re: Plan");
        assert_eq!(
            reply.body,
            "Thanks — notes below.\n\nOn Monday, Cy wrote:\n> hi"
        );
        assert_eq!(
            reply.signature.unwrap().text_offset,
            "Thanks — notes below.".encode_utf16().count()
        );
    }
}
