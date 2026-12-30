//! The compose service: powers the composer and runs the send queue,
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
use super::{json, Attachment, Draft, DraftSummary, OutboxItem, OutboxSummary, SchedulingInfo};

const OUTBOX_POLL_INTERVAL: Duration = Duration::from_secs(2);
const OUTBOX_ERROR_INTERVAL: Duration = Duration::from_secs(30);

pub(super) struct DueDeliveries {
    owner: Option<String>,
    pub(super) by_account: HashMap<String, Vec<OutboxItem>>,
}

/// An attachment's fetched content, carried from the provider phase
/// of `fetch_attachment` into its blocking commit phase: either the
/// bytes themselves, or the source message they decode from.
enum FetchedAttachment {
    Bytes(Vec<u8>),
    Source(Box<crate::mime::RawMessage>),
}

fn find_attachment_part(part: &MimePart, attachment: &Attachment) -> Option<String> {
    let matches = if let Some(content_id) = &attachment.content_id {
        header(part, "Content-ID")
            .trim()
            .trim_matches(['<', '>'])
            .eq_ignore_ascii_case(content_id)
    } else {
        crate::attachment_security::normalize_filename(&part.filename) == attachment.name
    };
    if matches {
        return part.body.data.clone();
    }
    part.parts
        .iter()
        .find_map(|p| find_attachment_part(p, attachment))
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
    /// Runs an atomic compose edit on a blocking thread with the edit
    /// lock held by an owned guard moved into the job. Cancelling the
    /// caller cannot release the lock mid-operation: a job that has
    /// not started is aborted, a started job runs to completion with
    /// the guard still held, exactly as the operation would have
    /// under the async lock.
    pub(crate) async fn run_edit_task<T, F>(&self, operation: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> AppResult<T> + Send + 'static,
    {
        self.run_edit_task_guarded(None, operation).await
    }
    /// `run_edit_task` for schedule edits, which also hold the
    /// scheduling lock: the caller's owned scheduling guard moves
    /// into the job beside the edit guard.
    async fn run_edit_task_guarded<T, F>(
        &self,
        scheduling: Option<tokio::sync::OwnedMutexGuard<()>>,
        operation: F,
    ) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> AppResult<T> + Send + 'static,
    {
        let edits = self.edits.clone().lock_owned().await;
        let storage_guards = crate::mail_work::storage_guards().await;
        let job = tokio::task::spawn_blocking(move || {
            let _guards = (scheduling, edits, storage_guards);
            operation()
        });
        let _abort_if_queued = crate::mail_work::AbortIfQueued(job.abort_handle());
        job.await.map_err(|error| {
            AppError::message(format!("Edit task stopped unexpectedly: {error}"))
        })?
    }
    fn listed_outbox(&self) -> AppResult<Vec<OutboxItem>> {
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
        Ok(items)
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
    fn listed_outbox_summaries(&self) -> AppResult<Vec<OutboxSummary>> {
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
        Ok(items)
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
    /// Every database segment runs on a blocking thread; only the
    /// provider fetch (`fetch_message`) waits on the async runtime.
    async fn ensure_source_metadata(&self, id: &str, account: &str) -> AppResult<()> {
        if let Some(outbox_id) = id.strip_prefix("outbox-") {
            let database = self.database.clone();
            let outbox_id = outbox_id.to_string();
            let account = account.to_string();
            let (thread_id, bytes) = crate::run_database_task(move || -> AppResult<_> {
                let item = database
                    .outbox()?
                    .into_iter()
                    .find(|item| {
                        item.id == outbox_id
                            && item.draft.account == account
                            && item.state == "sent"
                    })
                    .ok_or_else(|| {
                        DatabaseError::invalid(
                            "Only a confirmed sent message from this account can be used",
                        )
                    })?;
                let thread_id = item.draft.thread_id;
                let bytes = database.outbox_raw(&outbox_id)?;
                Ok((thread_id, bytes))
            })
            .await?;
            let mut source =
                crate::provider::imap::rfc822::to_raw_message(&bytes, id, vec!["SENT".into()])
                    .map_err(AppError::message)?;
            source.thread_id = thread_id.unwrap_or_else(|| id.to_string());
            let database = self.database.clone();
            let id = id.to_string();
            let raw = json(&source)?;
            crate::run_database_task(move || database.put_message_metadata(&id, &raw)).await?;
            return Ok(());
        }
        let database = self.database.clone();
        let lookup = id.to_string();
        let missing =
            !crate::run_database_task(move || database.has_message_metadata(&lookup)).await?;
        if missing {
            let source = self.provider_for(account).await?.fetch_message(id).await?;
            let database = self.database.clone();
            let id = id.to_string();
            let raw = json(&source)?;
            crate::run_database_task(move || database.put_message_metadata(&id, &raw)).await?;
        }
        Ok(())
    }
    /// The account the compose identity bootstrap runs against. Not the only
    /// account drafts can send from — see `auth_for`.
    async fn primary_auth(&self) -> Option<AccountAuth> {
        let database = self.database.clone();
        let account =
            match crate::run_database_task(move || Ok::<_, String>(database.primary_account_id()))
                .await
            {
                Ok(account) => account,
                Err(_) => return None,
            };
        self.auth_for(&account).await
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
        let database = self.database.clone();
        let has_identity =
            crate::run_database_task(move || database.compose_identity().map(|_| ()))
                .await
                .is_ok();
        if identity_known(&auth.key(), has_identity) {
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
        let provider = {
            let auth = auth.clone();
            let database = self.database.clone();
            crate::run_database_task(move || auth.provider(&database)).await?
        };
        let identity = provider.sender_identity().await?;
        // Recording the identity touches SQLite and the keychain
        // (accept_identity rekeys its entry): run all of it, in the
        // original order, on a blocking thread together.
        {
            let auth = auth.clone();
            let database = self.database.clone();
            let identity = identity.clone();
            crate::run_database_task(move || -> AppResult<()> {
                database.set_compose_identity(&identity)?;
                auth.accept_identity(&identity).map_err(AppError::message)?;
                database.adopt_mail_account(&identity, auth.mail_provider())?;
                Ok(())
            })
            .await?;
        }
        // `accept_identity` rekeyed `auth` onto the real address; move its
        // registry entry so the map is keyed by that address too. Doing it
        // here covers every caller — startup, `connect_google`, and each
        // `sync_account` — rather than each remembering to.
        crate::rekey_placeholder_account(&self.accounts, &identity).await;
        Ok(identity)
    }
    /// Reads one draft with its server-copy status, off the async runtime
    /// and without the compose edit lock. MCP reads drafts through here;
    /// the `get_draft` command is a thin wrapper over it.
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
    /// the `queue_draft` command does. Re-queuing a draft already in the
    /// outbox at this revision returns the existing item.
    pub async fn queue(
        &self,
        id: &str,
        revision: i64,
        archive_on_send: bool,
    ) -> AppResult<OutboxItem> {
        // Take the outbox and draft reads under the same edit guard, so
        // a concurrent queue cannot consume the draft between the reads.
        // An existing outbox revision returns before looking up the provider.
        enum QueueSnapshot {
            Existing(OutboxItem),
            Draft(Draft),
        }
        let service = self.clone();
        let snapshot_id = id.to_string();
        let snapshot = self
            .run_edit_task(move || -> AppResult<QueueSnapshot> {
                if let Some(item) = service
                    .database
                    .outbox()?
                    .into_iter()
                    .find(|o| o.draft.id == snapshot_id && o.draft.revision == revision)
                {
                    return Ok(QueueSnapshot::Existing(item));
                }
                Ok(QueueSnapshot::Draft(service.database.draft(&snapshot_id)?))
            })
            .await?;
        let draft = match snapshot {
            QueueSnapshot::Existing(item) => return Ok(item),
            QueueSnapshot::Draft(draft) => draft,
        };
        // Provider phase (no edit lock, so composing stays
        // responsive during the network reads): resolve the account's
        // sending identities and the Message-ID domain BEFORE building
        // the MIME, so the From is validated against the current
        // identity list and the Message-ID carries the sender's domain
        // (IMAP) or stays `threestrands.local` (Gmail, the provider
        // default). Both come from the draft's own account's provider,
        // not the active one.
        let provider = self.provider_for(&draft.account).await?;
        let identities = provider.identities(&draft.account).await?;
        let message_id_domain = provider.message_id_domain(draft.sender_address())?;
        // Commit phase: the edit guard moves into the blocking job
        // that builds the MIME and queues the send. The database
        // re-reads the draft and re-checks the revision there, so an
        // edit made during the provider phase surfaces as a conflict
        // instead of sending content the user has since changed.
        // Signing runs inside the same job: resolving the OS identity
        // can block on a system prompt, and `queue_with_signing` asks
        // its callers to run it on a blocking thread.
        let service = self.clone();
        let id = id.to_string();
        self.run_edit_task(move || {
            if service.signing_requested(&draft) {
                let store = crate::smime::platform_store();
                service.database.queue_with_signing(
                    &id,
                    revision,
                    archive_on_send,
                    &identities,
                    message_id_domain.as_deref(),
                    &service.root,
                    crate::correspondence::QueueSigning {
                        store: store.as_deref(),
                        now: std::time::SystemTime::now(),
                    },
                )
            } else {
                service.database.queue(
                    &id,
                    revision,
                    archive_on_send,
                    &identities,
                    message_id_domain.as_deref(),
                    &service.root,
                )
            }
        })
        .await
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
    /// lock, authorizing the schedule owner before the body runs.
    /// Re-scheduling a draft already in the outbox at this revision returns
    /// the existing item.
    pub async fn schedule(
        &self,
        id: &str,
        revision: i64,
        selection: &crate::scheduled_send::Selection,
    ) -> AppResult<OutboxItem> {
        // The scheduling lock stays held across the provider phase:
        // it serializes first-time identity creation, so the owner
        // resolved here cannot change under this schedule. The
        // compose edit lock does not: composing stays responsive
        // during the network reads, and the database re-checks the
        // draft revision in the commit phase below.
        let scheduling = self.scheduling.clone().lock_owned().await;
        let (owner, scheduling) = self
            .schedule_owner_for_draft(id, revision, scheduling)
            .await?;
        enum ScheduleSnapshot {
            Existing(OutboxItem),
            Draft(Draft),
        }
        let service = self.clone();
        let snapshot_id = id.to_string();
        let snapshot = self
            .run_edit_task(move || -> AppResult<ScheduleSnapshot> {
                if let Some(item) = service
                    .database
                    .outbox()?
                    .into_iter()
                    .find(|o| o.draft.id == snapshot_id && o.draft.revision == revision)
                {
                    return Ok(ScheduleSnapshot::Existing(item));
                }
                Ok(ScheduleSnapshot::Draft(
                    service.database.draft(&snapshot_id)?,
                ))
            })
            .await?;
        let draft = match snapshot {
            ScheduleSnapshot::Existing(item) => return Ok(item),
            ScheduleSnapshot::Draft(draft) => draft,
        };
        let provider = self.provider_for(&draft.account).await?;
        if !provider.capabilities().send_supported {
            return Err(AppError::message(
                "Scheduled sending is not supported for this account yet",
            ));
        }
        let identities = provider.identities(&draft.account).await?;
        let message_id_domain = provider.message_id_domain(draft.sender_address())?;
        // Commit phase: both owned guards move into the blocking job
        // that builds the MIME (and signs, when asked: signing can
        // block on a system prompt, and the signed bytes are stored
        // for the scheduled send) and inserts the scheduled send.
        // `Database::schedule_draft` re-reads the draft and re-checks
        // the revision there.
        let service = self.clone();
        let id = id.to_string();
        let selection = selection.clone();
        self.run_edit_task_guarded(Some(scheduling), move || {
            if service.signing_requested(&draft) {
                let store = crate::smime::platform_store();
                service.database.schedule_draft_with_signing(
                    &id,
                    revision,
                    &selection,
                    &owner,
                    &identities,
                    message_id_domain.as_deref(),
                    &service.root,
                    unix_millis(),
                    crate::correspondence::QueueSigning {
                        store: store.as_deref(),
                        now: std::time::SystemTime::now(),
                    },
                )
            } else {
                service.database.schedule_draft(
                    &id,
                    revision,
                    &selection,
                    &owner,
                    &identities,
                    message_id_domain.as_deref(),
                    &service.root,
                    unix_millis(),
                )
            }
        })
        .await
    }

    /// Resolve ownership for an existing outbox revision, or obtain the sending
    /// identity for a new schedule. The job retains the scheduling guard
    /// until identity creation finishes, including when the caller cancels.
    async fn schedule_owner_for_draft(
        &self,
        id: &str,
        revision: i64,
        scheduling: tokio::sync::OwnedMutexGuard<()>,
    ) -> AppResult<(String, tokio::sync::OwnedMutexGuard<()>)> {
        let service = self.clone();
        let id = id.to_string();
        crate::run_database_task(move || -> AppResult<_> {
            let owner = if let Some(item) = service
                .database
                .outbox()?
                .into_iter()
                .find(|o| o.draft.id == id && o.draft.revision == revision)
            {
                service.authorize_schedule(&item.id)?
            } else {
                service.schedule_owner(true)?
            };
            Ok((owner, scheduling))
        })
        .await
    }

    pub async fn sender_identity(&self) -> AppResult<String> {
        let service = self.clone();
        crate::run_database_task(move || service.compose_identity()).await
    }

    pub async fn scheduling_info(&self) -> AppResult<SchedulingInfo> {
        let service = self.clone();
        crate::run_database_task(move || service.scheduling_info_sync()).await
    }

    pub async fn schedule_choices(
        &self,
        local_time: &str,
        time_zone: &str,
    ) -> AppResult<Vec<crate::scheduled_send::TimeChoice>> {
        // A pure function of its arguments: no database, no draft
        // state, so no edit lock and no blocking thread are needed.
        Ok(
            crate::scheduled_send::choices(local_time, time_zone)
                .map_err(DatabaseError::invalid)?,
        )
    }

    pub async fn reschedule_send(
        &self,
        id: &str,
        revision: i64,
        selection: &crate::scheduled_send::Selection,
    ) -> AppResult<()> {
        // Keep first-time identity creation serialized through the schedule
        // commit, and never cache this authority: authorize fresh each time
        // so a missing or replaced keychain entry still pauses persisted jobs.
        let scheduling = self.scheduling.clone().lock_owned().await;
        let owner = self.authorize_schedule_async(id).await?;
        let service = self.clone();
        let id = id.to_string();
        let selection = selection.clone();
        self.run_edit_task_guarded(Some(scheduling), move || {
            service.reschedule_locked(&id, revision, &selection, &owner)
        })
        .await
    }

    pub async fn send_scheduled_now(&self, id: &str, revision: i64) -> AppResult<()> {
        let scheduling = self.scheduling.clone().lock_owned().await;
        let owner = self.authorize_schedule_async(id).await?;
        let service = self.clone();
        let id = id.to_string();
        self.run_edit_task_guarded(Some(scheduling), move || {
            service.send_scheduled_now_locked(&id, revision, &owner)
        })
        .await
    }

    pub async fn list_scheduled_summaries(
        &self,
    ) -> AppResult<Vec<crate::scheduled_send::ScheduledSendSummary>> {
        let database = self.database.clone();
        crate::run_database_task(move || database.scheduled_summaries()).await
    }

    pub async fn create_draft(
        &self,
        mode: String,
        source_id: Option<String>,
        account: Option<String>,
    ) -> AppResult<Draft> {
        if !matches!(mode.as_str(), "new" | "reply" | "replyAll" | "forward") {
            return Err(DatabaseError::invalid("Unknown compose mode").into());
        }
        // Prepare phase (no edit lock): resolve the account, learning
        // the compose identity over the provider when a new message
        // needs it, and cache the source message for offline drafting.
        // Both network waits stay off the edit lock; the commit phase
        // below re-reads identities and the existing-reply check
        // fresh, under the lock, so concurrent creates still converge
        // on one reply draft.
        let resolved_account = match account {
            Some(account) => account,
            None if mode == "new" => {
                let database = self.database.clone();
                let known =
                    crate::run_database_task(move || database.compose_identity().map(|_| ()))
                        .await
                        .is_ok();
                if !known {
                    self.refresh_identity().await?;
                }
                let database = self.database.clone();
                crate::run_database_task(move || database.compose_identity()).await?
            }
            None => return Err(DatabaseError::invalid("Reopen the thread before replying").into()),
        };
        if let Some(id) = &source_id {
            self.ensure_source_metadata(id, &resolved_account).await?;
        }
        let service = self.clone();
        self.run_edit_task(move || {
            // Keep new-message defaults and addressed-alias replies local,
            // including while the provider or keychain is unavailable.
            let identities = service
                .database
                .account_sending_identities(&resolved_account)
                .unwrap_or_default();
            let draft =
                service
                    .database
                    .create_draft(&mode, source_id, &resolved_account, &identities)?;
            if mode == "new" {
                let _ = service.database.set_compose_identity(&resolved_account);
            }
            Ok(draft)
        })
        .await
    }

    pub async fn draft_handoff(
        &self,
        handoff_id: &str,
        account: &str,
        mode: &str,
        source_id: Option<String>,
        seed: HandoffSeed,
    ) -> AppResult<crate::db::DraftHandoff> {
        self.open_handoff(handoff_id, account, mode, source_id, seed)
            .await
    }

    pub async fn draft_handoff_status(
        &self,
        handoff_id: &str,
    ) -> AppResult<Option<crate::db::DraftHandoff>> {
        let service = self.clone();
        let handoff_id = handoff_id.to_string();
        crate::run_database_task(move || service.handoff_status(&handoff_id)).await
    }

    pub async fn create_draft_from_sent(&self, source_id: &str, account: &str) -> AppResult<Draft> {
        self.ensure_source_metadata(source_id, account).await?;
        let service = self.clone();
        let source_id = source_id.to_string();
        let account = account.to_string();
        self.run_edit_task(move || {
            let identities = service
                .database
                .account_sending_identities(&account)
                .unwrap_or_default();
            service
                .database
                .create_draft_from_sent(&source_id, &account, &identities)
        })
        .await
    }

    pub async fn set_draft_account(&self, id: &str, account: &str) -> AppResult<Draft> {
        let database = self.database.clone();
        let id = id.to_string();
        let account = account.to_string();
        self.run_edit_task(move || Ok(database.set_draft_account(&id, &account)?))
            .await
    }

    pub async fn list_identities(
        &self,
        account: &str,
    ) -> AppResult<Vec<crate::provider::SendingIdentity>> {
        let database = self.database.clone();
        let account = account.to_string();
        crate::run_database_task(move || database.account_sending_identities(&account)).await
    }

    pub async fn set_draft_from(&self, id: &str, from: Option<&str>) -> AppResult<Draft> {
        let database = self.database.clone();
        let id = id.to_string();
        let from = from.map(str::to_string);
        self.run_edit_task(move || Ok(database.set_draft_from(&id, from.as_deref())?))
            .await
    }

    pub async fn save_draft(&self, draft: Draft) -> AppResult<Draft> {
        let service = self.clone();
        self.run_edit_task(move || service.save_draft_locked(draft))
            .await
    }

    /// Every draft with its server-copy status. Does not take the compose
    /// edit lock: reads must not stall behind a slow or locked edit.
    pub async fn list_drafts(&self) -> AppResult<Vec<Draft>> {
        let database = self.database.clone();
        crate::run_database_task(move || -> AppResult<Vec<Draft>> {
            let mut drafts = database.drafts()?;
            for draft in &mut drafts {
                draft.server_draft = database.server_draft_status(draft)?;
            }
            Ok(drafts)
        })
        .await
    }

    /// Body-free draft projections with server-copy status, without the
    /// compose edit lock (see `list_drafts`).
    pub async fn list_draft_summaries(&self) -> AppResult<Vec<DraftSummary>> {
        let service = self.clone();
        crate::run_database_task(move || -> AppResult<Vec<DraftSummary>> {
            let mut drafts = service.database.draft_summaries()?;
            for draft in &mut drafts {
                draft.server_draft = service.database.server_draft_status_for(
                    &draft.id,
                    &draft.account,
                    draft.revision,
                )?;
            }
            Ok(drafts)
        })
        .await
    }

    pub async fn discard_draft(&self, id: &str) -> AppResult<()> {
        let service = self.clone();
        let id = id.to_string();
        self.run_edit_task(move || service.discard_draft_locked(&id))
            .await
    }

    pub async fn restore_draft(&self, id: &str) -> AppResult<Draft> {
        let service = self.clone();
        let id = id.to_string();
        self.run_edit_task(move || service.restore_draft_locked(&id))
            .await
    }

    /// Makes the draft's server push due now. Touches only the push queue,
    /// so it never waits behind an edit.
    pub async fn push_draft(&self, id: &str) -> AppResult<()> {
        let database = self.database.clone();
        let id = id.to_string();
        crate::run_database_task(move || database.push_drafts_now(Some(&id), unix_millis())).await
    }

    pub async fn resolve_draft_conflict(&self, id: &str, keep_server: bool) -> AppResult<Draft> {
        let database = self.database.clone();
        let id = id.to_string();
        self.run_edit_task(move || Ok(database.resolve_draft_conflict(&id, keep_server)?))
            .await
    }

    /// Every outbox item with its schedule decorated for listing. Does not
    /// take the compose edit lock (see `list_drafts`).
    pub async fn list_outbox(&self) -> AppResult<Vec<OutboxItem>> {
        let service = self.clone();
        crate::run_database_task(move || service.listed_outbox()).await
    }

    /// Body-free outbox projections with scheduled-send summaries, without
    /// the compose edit lock (see `list_drafts`).
    pub async fn list_outbox_summaries(&self) -> AppResult<Vec<OutboxSummary>> {
        let service = self.clone();
        crate::run_database_task(move || service.listed_outbox_summaries()).await
    }

    pub async fn get_outbox_item(&self, id: &str) -> AppResult<OutboxItem> {
        let database = self.database.clone();
        let id = id.to_string();
        crate::run_database_task(move || database.outbox_item(&id)).await
    }

    pub async fn cancel_send(&self, id: &str) -> AppResult<Draft> {
        let scheduling = self.scheduling.clone().lock_owned().await;
        self.authorize_schedule_async(id).await?;
        let service = self.clone();
        let id = id.to_string();
        self.run_edit_task_guarded(Some(scheduling), move || {
            service.cancel_or_recover(&id, false)
        })
        .await
    }

    pub async fn recover_send(&self, id: &str) -> AppResult<Draft> {
        let scheduling = self.scheduling.clone().lock_owned().await;
        self.authorize_schedule_async(id).await?;
        let service = self.clone();
        let id = id.to_string();
        self.run_edit_task_guarded(Some(scheduling), move || {
            service.cancel_or_recover(&id, true)
        })
        .await
    }

    /// Picks attachment files, then attaches them under the compose edit
    /// lock. The picker runs first so choosing files never holds a lock.
    pub async fn attach_files(&self, id: &str) -> AppResult<Draft> {
        #[cfg(desktop)]
        let selected_files = rfd::AsyncFileDialog::new()
            .pick_files()
            .await
            .unwrap_or_default();
        #[cfg(desktop)]
        {
            // Extract plain paths before the lock: the blocking job
            // copies each file under the owned edit guard, removing
            // the copies again if any step fails.
            let files: Vec<(PathBuf, String)> = selected_files
                .iter()
                .map(|file| (file.path().to_path_buf(), file.file_name()))
                .collect();
            let service = self.clone();
            let id = id.to_string();
            self.run_edit_task(move || service.attach_files_with(&id, files))
                .await
        }
        #[cfg(not(desktop))]
        {
            let _ = id;
            Err(AppError::message(
                "Mail attachment selection is unavailable on mobile",
            ))
        }
    }

    pub async fn attach_inline_image(
        &self,
        id: &str,
        name: &str,
        mime: &str,
        data: &str,
    ) -> AppResult<Draft> {
        let service = self.clone();
        let id = id.to_string();
        let name = name.to_string();
        let mime = mime.to_string();
        let data = data.to_string();
        self.run_edit_task(move || service.attach_inline_locked(&id, &name, &mime, &data))
            .await
    }

    pub async fn read_inline_image(&self, id: &str, attachment_id: &str) -> AppResult<String> {
        let service = self.clone();
        let id = id.to_string();
        let attachment_id = attachment_id.to_string();
        self.run_edit_task(move || service.read_inline_locked(&id, &attachment_id))
            .await
    }

    pub async fn remove_attachment(&self, id: &str, attachment_id: &str) -> AppResult<Draft> {
        let service = self.clone();
        let id = id.to_string();
        let attachment_id = attachment_id.to_string();
        self.run_edit_task(move || service.remove_attachment_locked(&id, &attachment_id))
            .await
    }

    pub async fn fetch_attachment(&self, id: &str, attachment_id: &str) -> AppResult<Draft> {
        // Snapshot phase (no edit lock): the attachment's source and
        // this draft's account, read once so the provider phase below
        // needs no draft state.
        struct AttachmentSource {
            account: String,
            message_id: String,
            provider_id: Option<String>,
        }
        let database = self.database.clone();
        let snapshot_id = id.to_string();
        let snapshot_attachment = attachment_id.to_string();
        let source = crate::run_database_task(move || -> AppResult<AttachmentSource> {
            let draft = database.draft(&snapshot_id)?;
            let attachment = draft
                .attachments
                .iter()
                .find(|a| a.id == snapshot_attachment)
                .ok_or(DatabaseError::NotFound("Attachment"))?;
            let message_id = attachment
                .message_id
                .clone()
                .ok_or_else(|| DatabaseError::invalid("No attachment source"))?;
            Ok(AttachmentSource {
                account: draft.account,
                message_id,
                provider_id: attachment.provider_id.clone(),
            })
        })
        .await?;
        // Provider phase (no edit lock): fetch the bytes, or the
        // source message they are decoded from in the commit phase.
        // A sent local copy has all attachment bytes in its prepared
        // MIME; it must never be fetched by its synthetic ID at the
        // provider.
        let fetched = if source.message_id.starts_with("outbox-") {
            self.ensure_source_metadata(&source.message_id, &source.account)
                .await?;
            let database = self.database.clone();
            let message_id = source.message_id.clone();
            crate::run_database_task(move || -> AppResult<FetchedAttachment> {
                let raw = database
                    .message_metadata(&message_id)?
                    .ok_or_else(|| AppError::message("Attachment source unavailable"))?;
                let source = serde_json::from_str(&raw).map_err(AppError::message)?;
                Ok(FetchedAttachment::Source(Box::new(source)))
            })
            .await?
        } else {
            let provider = self.provider_for(&source.account).await?;
            if provider.sender_identity().await? != source.account {
                return Err(AppError::message("Reconnect the draft's account"));
            }
            if let Some(provider_id) = &source.provider_id {
                FetchedAttachment::Bytes(
                    provider
                        .attachment_bytes(&source.message_id, provider_id)
                        .await?,
                )
            } else {
                FetchedAttachment::Source(Box::new(
                    provider.fetch_message(&source.message_id).await?,
                ))
            }
        };
        // Commit phase: a fresh draft read under the owned edit
        // guard, so an edit made during the provider phase merges
        // instead of being overwritten; the file write and the
        // revision-guarded save stay atomic inside the job.
        let service = self.clone();
        let id = id.to_string();
        let attachment_id = attachment_id.to_string();
        self.run_edit_task(move || service.fetch_attachment_commit(&id, &attachment_id, fetched))
            .await
    }

    fn compose_identity(&self) -> AppResult<String> {
        self.database.compose_identity().map_err(|_| {
            AppError::message("Sender identity unavailable. Connect and refresh Gmail first.")
        })
    }

    fn save_draft_locked(&self, draft: Draft) -> AppResult<Draft> {
        let mut saved = self.database.save_draft(draft)?;
        saved.server_draft = self.database.server_draft_status(&saved)?;
        Ok(saved)
    }

    fn restore_draft_locked(&self, id: &str) -> AppResult<Draft> {
        let mut restored = self.database.restore_discarded_draft(id)?;
        restored.server_draft = self.database.server_draft_status(&restored)?;
        Ok(restored)
    }

    fn discard_draft_locked(&self, id: &str) -> AppResult<()> {
        self.database.discard_draft(id)?;
        self.cleanup()
    }

    fn handoff_status(&self, handoff_id: &str) -> AppResult<Option<crate::db::DraftHandoff>> {
        uuid::Uuid::parse_str(handoff_id)
            .map_err(|_| DatabaseError::invalid("Invalid handoff id"))?;
        Ok(self.database.draft_handoff_status(handoff_id)?)
    }

    fn scheduling_info_sync(&self) -> AppResult<SchedulingInfo> {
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
        Ok(SchedulingInfo {
            device_name: label,
            sharing: self.database.cross_device_sync_enrolled()?,
        })
    }

    fn reschedule_locked(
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

    fn send_scheduled_now_locked(&self, id: &str, revision: i64, owner: &str) -> AppResult<()> {
        self.database
            .manage_schedule(id, revision, None, true, owner, unix_millis())?;
        Ok(())
    }

    fn cancel_or_recover(&self, id: &str, recover: bool) -> AppResult<Draft> {
        Ok(self.database.cancel_send(id, recover)?)
    }

    /// Copies the picked files into attachment storage and saves the
    /// draft. Runs inside the blocking edit job: every copied file is
    /// removed again when any step fails, so storage never keeps
    /// files no saved draft references.
    #[cfg(desktop)]
    fn attach_files_with(
        &self,
        id: &str,
        selected_files: Vec<(PathBuf, String)>,
    ) -> AppResult<Draft> {
        let mut d = self.database.draft(id)?;
        if selected_files.is_empty() {
            return Ok(d);
        }
        let mut copied = Vec::new();
        let result = (|| -> AppResult<Draft> {
            for (path, name) in selected_files {
                let metadata = std::fs::metadata(&path).map_err(AppError::message)?;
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
                    name,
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
                std::fs::File::open(&path)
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

    fn attach_inline_locked(
        &self,
        id: &str,
        name: &str,
        mime: &str,
        data: &str,
    ) -> AppResult<Draft> {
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

    fn read_inline_locked(&self, id: &str, attachment_id: &str) -> AppResult<String> {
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

    fn remove_attachment_locked(&self, id: &str, attachment_id: &str) -> AppResult<Draft> {
        let mut d = self.database.draft(id)?;
        d.attachments.retain(|a| a.id != attachment_id);
        let d = self.database.save_attachment_draft(d)?;
        self.cleanup()?;
        Ok(d)
    }

    /// Stores a fetched attachment: fresh draft read, decode when
    /// the provider phase fetched a source message, file write, and
    /// the revision-guarded save, atomic inside the blocking edit
    /// job. The file is written before the save exactly as before;
    /// a failed save leaves the attachment not-ready in the draft,
    /// and the next fetch overwrites the same storage path.
    fn fetch_attachment_commit(
        &self,
        id: &str,
        attachment_id: &str,
        fetched: FetchedAttachment,
    ) -> AppResult<Draft> {
        let mut d = self.database.draft(id)?;
        let a = d
            .attachments
            .iter_mut()
            .find(|a| a.id == attachment_id)
            .ok_or(DatabaseError::NotFound("Attachment"))?;
        let data = match fetched {
            FetchedAttachment::Bytes(bytes) => bytes,
            FetchedAttachment::Source(source) => URL_SAFE_NO_PAD
                .decode(
                    find_attachment_part(&source.payload, a)
                        .ok_or_else(|| AppError::message("Attachment content unavailable"))?
                        .trim_end_matches('='),
                )
                .map_err(AppError::message)?,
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
        // Existing-record and account checks run together on a
        // blocking thread, in the original order: a retry finds its
        // record first, and only a first request needs a known
        // account.
        {
            let database = self.database.clone();
            let handoff_id = handoff_id.to_string();
            let account = account.to_string();
            let existing =
                crate::run_database_task(move || -> AppResult<Option<crate::db::DraftHandoff>> {
                    if let Some(existing) = database.draft_handoff_status(&handoff_id)? {
                        return Ok(Some(existing));
                    }
                    if !database
                        .list_accounts()?
                        .iter()
                        .any(|known| known.email.eq_ignore_ascii_case(&account))
                    {
                        return Err(DatabaseError::invalid(
                            "Choose a mail account on this device to draft from.",
                        )
                        .into());
                    }
                    Ok(None)
                })
                .await?;
            if let Some(existing) = existing {
                return Ok(existing);
            }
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
        // Commit phase: the started-reply check and the insert stay
        // atomic under the owned edit guard in one blocking job, so
        // a follow-up is never written into a reply the user has
        // already started between the check and the insert.
        let service = self.clone();
        let handoff_id = handoff_id.to_string();
        let account = account.to_string();
        let mode = mode.to_string();
        self.run_edit_task(move || -> AppResult<crate::db::DraftHandoff> {
            if let Some(existing) = service.database.draft_handoff_status(&handoff_id)? {
                return Ok(existing);
            }
            if let Some(source) = &source_id {
                // Never write a follow-up into a reply the user already started.
                let thread = service
                    .database
                    .message_metadata(source)
                    .ok()
                    .flatten()
                    .and_then(|raw| serde_json::from_str::<crate::mime::RawMessage>(&raw).ok())
                    .map(|message| message.thread_id);
                let started = service.database.drafts()?.into_iter().any(|draft| {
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
            let identities = service
                .database
                .account_sending_identities(&account)
                .unwrap_or_default();
            let mut draft =
                match service
                    .database
                    .build_draft(&mode, source_id, &account, &identities, false)?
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
            let created = service.database.insert_handoff_draft(&handoff_id, &mut draft)?;
            let mut handoff = service
                .database
                .draft_handoff_status(&handoff_id)?
                .ok_or_else(|| AppError::message("The follow-up draft couldn't be found"))?;
            handoff.created = created;
            if let Some(draft) = &mut handoff.draft {
                draft.server_draft = service.database.server_draft_status(draft)?;
            }
            Ok(handoff)
        })
        .await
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
        let database = self.database.clone();
        let lookup = id.to_string();
        let item = crate::run_database_task(move || -> AppResult<OutboxItem> {
            database
                .outbox()?
                .into_iter()
                .find(|o| o.id == lookup)
                .ok_or(DatabaseError::NotFound("Outbox item").into())
        })
        .await?;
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
            {
                let database = self.database.clone();
                let id = id.clone();
                let provider_message_id = message.provider_message_id.clone();
                crate::run_database_task(move || {
                    database.mark_uncertain_send_sent(
                        &id,
                        &provider_message_id,
                        &owner,
                        unix_millis(),
                    )
                })
                .await?;
            }
            if let Some(thread_id) = message.thread_id.as_deref() {
                let archive = {
                    let database = self.database.clone();
                    let item_id = item.id.clone();
                    crate::run_database_task(move || database.archive_on_send(&item_id)).await?
                };
                if archive {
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
                let database = self.database.clone();
                let account = item.draft.account.clone();
                crate::run_database_task(move || database.upsert_thread(&account, &normalized))
                    .await?;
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
            let database = self.database.clone();
            let id = id.clone();
            crate::run_database_task(move || database.mark_unverifiable(&id)).await?;
        }
        Ok(())
    }
    /// Take a fresh snapshot each round, including while another account
    /// is still delivering. Only accounts with due work get a worker.
    pub(super) async fn due_deliveries(&self) -> AppResult<DueDeliveries> {
        let guard = self.gate.clone().read_owned().await;
        crate::mail_work::with_storage_guard(guard, async {
            let service = self.clone();
            crate::run_database_task(move || service.collect_due_deliveries()).await
        })
        .await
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

    /// Records a schedule block on a blocking thread (background-loop
    /// scheduling failures must not stall an async worker).
    async fn block_schedule_task(
        &self,
        id: &str,
        owner: &str,
        reason: Option<&str>,
        at: i64,
    ) -> AppResult<()> {
        let database = self.database.clone();
        let id = id.to_string();
        let owner = owner.to_string();
        let reason = reason.map(str::to_string);
        crate::run_database_task(move || {
            database.block_schedule(&id, &owner, reason.as_deref(), at)
        })
        .await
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
                    if let Err(error) = self
                        .block_schedule_task(
                            &item.id,
                            owner.unwrap_or(""),
                            Some("account_disconnected"),
                            unix_millis(),
                        )
                        .await
                    {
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
                    if let Err(error) = self
                        .block_schedule_task(
                            &item.id,
                            owner.unwrap_or(""),
                            Some("authorization"),
                            unix_millis(),
                        )
                        .await
                    {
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
                let database = self.database.clone();
                let item_id = item.id.clone();
                if let Err(error) =
                    crate::run_database_task(move || database.pause_send_for_other_sender(&item_id))
                        .await
                {
                    log::warn!(
                        "Outbox item {} failed to pause for mismatched sender: {error}",
                        item.id
                    );
                }
                continue;
            }
            if item.state == "uncertain" {
                if item.deadline <= unix_millis() {
                    let database = self.database.clone();
                    let item_id = item.id.clone();
                    let until = unix_millis() + 60_000;
                    if let Err(error) = crate::run_database_task(move || {
                        database.defer_uncertain_send(&item_id, until)
                    })
                    .await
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
                self.block_schedule_task(&item.id, owner, Some("provider_unavailable"), at)
                    .await?;
                return Ok(());
            }
            Err(e) => {
                // A non-scheduled prepare failure must NOT abort the whole
                // tick (which would wedge every other account's queue).
                self.handle_prepare_failure(item, &e, owner, at).await?;
                return Ok(());
            }
        };
        let mut item = item.clone();
        if item.schedule.is_some() {
            self.block_schedule_task(&item.id, owner, None, at).await?;
            let database = self.database.clone();
            let item_id = item.id.clone();
            item = crate::run_database_task(move || -> AppResult<OutboxItem> {
                database
                    .outbox()?
                    .into_iter()
                    .find(|o| o.id == item_id)
                    .ok_or(DatabaseError::NotFound("Outbox item").into())
            })
            .await?;
        }
        // Keep the guard through this individual claim, delivery, and
        // outcome record, even if the polling loop is cancelled.
        let service = self.clone();
        let dispatch_item = item.clone();
        let seed_sent_copy = provider.capabilities().client_saves_sent_copy;
        let guard = crate::mail_work::current_storage_guard();
        let sent =
            tokio::spawn(crate::mail_work::with_storage_guard(guard, async move {
                service.dispatch_due(&dispatch_item, at, seed_sent_copy, |raw, thread| async move {
                permit.send_once(&raw, thread.as_deref()).await
            }).await
            }))
            .await
            .map_err(|error| {
                AppError::message(format!("Delivery task stopped unexpectedly: {error}"))
            })??;
        if let Some(sent) = sent {
            if let Some(thread_id) = sent.thread_id.as_deref() {
                let archive = {
                    let database = self.database.clone();
                    let item_id = item.id.clone();
                    crate::run_database_task(move || database.archive_on_send(&item_id)).await?
                };
                if archive {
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
                        let database = self.database.clone();
                        let identity = identity.to_string();
                        crate::run_database_task(move || {
                            database.upsert_thread(&identity, &normalized)
                        })
                        .await?;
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
    async fn handle_prepare_failure(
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
                self.fail_prepare(item, owner, at, &message).await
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
            ProviderError::ReauthenticationRequired(_) => self
                .note_prepare_retry(
                    item,
                    owner,
                    at,
                    "The mail server rejected the saved password. Reconnect this account and the message will be sent.",
                )
                .await,
            ProviderError::CertificateChanged(_) => self
                .note_prepare_retry(
                    item,
                    owner,
                    at,
                    "The mail server's security certificate changed. Review it in Settings → Mail Accounts and the message will be sent.",
                )
                .await,
            _ => {
                self.note_prepare_retry(item, owner, at, "Can't reach the mail server. Will retry.")
                    .await
            }
        }
    }

    /// Leave a queued item queued: record a plain-language note and stamp
    /// `last_attempt_at` (NOT `attempts`, NOT `state`) so the retry gate
    /// rate-limits the next probe.
    async fn note_prepare_retry(
        &self,
        item: &OutboxItem,
        owner: &str,
        at: i64,
        message: &str,
    ) -> AppResult<()> {
        let database = self.database.clone();
        let id = item.id.clone();
        let message = message.to_string();
        let owner = owner.to_string();
        crate::run_database_task(move || {
            database.note_send_prepare_retry(&id, &message, &owner, at)
        })
        .await?;
        Ok(())
    }

    /// Move a queued item to `failed` with `message` via a state-guarded
    /// UPDATE (the same path `dispatch_due` uses for a definite send failure),
    /// so the draft stays restorable and a concurrent transition is not
    /// clobbered.
    async fn fail_prepare(
        &self,
        item: &OutboxItem,
        owner: &str,
        at: i64,
        message: &str,
    ) -> AppResult<()> {
        let database = self.database.clone();
        let id = item.id.clone();
        let message = message.to_string();
        let owner = owner.to_string();
        crate::run_database_task(move || database.fail_queued_send(&id, &message, &owner, at))
            .await?;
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
        let guard = self.gate.clone().read_owned().await;
        crate::mail_work::with_storage_guard(guard, async {
            // Resolve availability before applying the work cap. Otherwise a full
            // batch belonging to unavailable accounts can starve every later job.
            let accounts = {
                let database = self.database.clone();
                crate::run_database_task(move || database.sent_copy_job_accounts(at)).await?
            };
            let mut providers = HashMap::new();
            for account in accounts {
                if let Some(provider) = resolve(account.clone()).await {
                    providers.insert(account, provider);
                }
            }
            if providers.is_empty() {
                return Ok(());
            }
            let available: Vec<String> = providers.keys().cloned().collect();
            // Only eligible jobs load raw MIME, still oldest-first and bounded.
            let due = {
                let database = self.database.clone();
                crate::run_database_task(move || {
                    let available: Vec<&str> = available.iter().map(String::as_str).collect();
                    database.due_sent_copy_jobs(
                        at,
                        &available,
                        crate::provider::imap::SENT_COPY_MAX_JOBS_PER_TICK as i64,
                    )
                })
                .await?
            };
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
        })
        .await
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
            let database = self.database.clone();
            let id = id.to_string();
            crate::run_database_task(move || database.mark_sent_copy_append_attempted(&id, at))
                .await?;
        }

        let request = SentCopyRequest {
            raw: raw.to_vec(),
            outbox_id: id.to_string(),
            append_attempted,
            phase,
        };

        match provider.save_sent_copy(&request).await {
            Ok(SentCopyStep::Done) => {
                let database = self.database.clone();
                let id = id.to_string();
                crate::run_database_task(move || database.complete_sent_copy_job(&id, at)).await?;
            }
            Ok(SentCopyStep::Recheck { after }) => {
                let next_at = at + after.as_millis() as i64;
                let database = self.database.clone();
                let id = id.to_string();
                crate::run_database_task(move || database.recheck_sent_copy_job(&id, next_at, at))
                    .await?;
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
                    let database = self.database.clone();
                    let id = id.to_string();
                    let message = message.clone();
                    crate::run_database_task(move || {
                        database.abandon_sent_copy_job(&id, &message, at)
                    })
                    .await?;
                } else {
                    // Transient: count the attempt and reschedule from the
                    // backoff (floored at the settle window), or abandon at the
                    // cap. The state is KEPT (a verify stays verify).
                    let new_attempts = attempts + 1;
                    if new_attempts as u32 >= crate::provider::imap::SENT_COPY_MAX_ATTEMPTS {
                        let database = self.database.clone();
                        let id = id.to_string();
                        let message = message.clone();
                        crate::run_database_task(move || {
                            database.abandon_sent_copy_job_after_attempts(
                                &id,
                                new_attempts,
                                &message,
                                at,
                            )
                        })
                        .await?;
                    } else {
                        let next_at = at
                            + crate::provider::imap::sent_copy_backoff(attempts as u32).as_millis()
                                as i64;
                        let database = self.database.clone();
                        let id = id.to_string();
                        let message = message.clone();
                        crate::run_database_task(move || {
                            database.retry_sent_copy_job(&id, new_attempts, next_at, &message, at)
                        })
                        .await?;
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
        // The raw MIME load, the durable claim, and the outcome
        // recording are separate blocking segments around the
        // provider delivery await: the claim row carries the
        // in-flight state across that await, as before.
        let raw = {
            let database = self.database.clone();
            let item_id = item.id.clone();
            crate::run_database_task(move || database.outbox_raw(&item_id)).await?
        };
        let owner = if item.schedule.is_some() {
            self.authorize_schedule_async(&item.id).await?
        } else {
            String::new()
        };
        let claimed = {
            let database = self.database.clone();
            let item_id = item.id.clone();
            let report_revision = item.schedule.as_ref().map(|s| s.report.report_revision);
            let owner = owner.clone();
            crate::run_database_task(move || {
                database.claim_due_send(
                    &item_id,
                    at,
                    at.saturating_sub(crate::scheduled_send::DISPATCH_GRACE_MS),
                    report_revision,
                    &owner,
                )
            })
            .await?
        };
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
                {
                    let database = self.database.clone();
                    let item_id = item.id.clone();
                    let provider_message_id = sent.provider_message_id.clone();
                    crate::run_database_task(move || {
                        database.record_send_accepted(
                            &item_id,
                            &provider_message_id,
                            sent_copy_next_at,
                            &owner,
                            at,
                        )
                    })
                    .await?;
                }
                Ok(Some(sent))
            }
            Err((definite, message)) => {
                let database = self.database.clone();
                let item_id = item.id.clone();
                crate::run_database_task(move || {
                    database.record_send_failed(&item_id, definite, &message, &owner, at)
                })
                .await?;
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
                            let profile = crate::mail_work::current_storage_guard();
                            workers
                                .spawn(async move {
                                    let guard = service.gate.clone().read_owned().await;
                                    crate::mail_work::with_storage_guard((guard, profile), async {
                                        let provider = provider_for(account).await;
                                        service
                                            .process_due_account(items, owner.as_deref(), provider)
                                            .await;
                                    })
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
pub struct HandoffSeed {
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub body: String,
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
