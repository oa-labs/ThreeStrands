//! Expiring share links for received mail attachments, uploaded to the
//! user's own S3-compatible publishing destination. Links are presigned
//! (1, 3, or 7 days), so signing happens on the device and reissuing a
//! link never re-uploads the file. Device-local like publishing: the
//! share rows and privacy-check result stay out of sync and transfers.
//! See `docs/attachment-share-links-design.md`.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{Manager, State};
use uuid::Uuid;

use crate::attachment_security;
use crate::db::shared_links::{
    PrivacyCheckRecord, SharedAttachmentLink, PRIVACY_STATE_FAILED, PRIVACY_STATE_READY,
    SOURCE_KIND_MAIL_ATTACHMENT,
};
use crate::db::Database;
use crate::note_publishing::{read_credentials, Destination, PublishingCredentials};
use crate::s3_transport::{
    LinkDownloadName, S3PublicationTransport, MAX_SHARED_OBJECT_BYTES, SESSION_TOKEN_SHARE_MESSAGE,
};
use crate::{run_database_task, AppError, AppResult, AppState};

/// The one-click share lifetime: three days.
const SHARE_EXPIRY_SECONDS: u64 = 3 * 86_400;
const DAY_SECONDS: u64 = 86_400;
/// How often the launch/hourly cleanup pass runs.
const CLEANUP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How long a deleted row stays listed after its copy is gone.
const DELETED_ROW_RETENTION_DAYS: i64 = 30;

const FILEBASE_MESSAGE: &str = "Share links need an S3-compatible publishing destination. \
    Filebase copies live on IPFS and cannot expire, so they can't be shared as links. \
    Set up an S3 destination in Settings → Notes → Publishing.";
const UNCONFIGURED_MESSAGE: &str =
    "Set up a publishing destination in Settings → Notes → Publishing before sharing files.";
const CREDENTIALS_MESSAGE: &str =
    "Save your publishing credentials again in Settings → Notes → Publishing.";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SharingStatus {
    state: &'static str,
    message: Option<String>,
}

/// One issued link. `link_expires_at` is when this link stops working;
/// `stored_until` is when the stored copy itself is deleted (the latest
/// expiry of any link issued for it).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SharedLink {
    id: String,
    filename: String,
    size: u64,
    url: String,
    link_expires_at: String,
    stored_until: String,
}

/// The URL carries a SigV4 signature, so `Debug` (test failures, stray
/// logs) must never print it.
impl std::fmt::Debug for SharedLink {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedLink")
            .field("id", &self.id)
            .field("filename", &self.filename)
            .field("size", &self.size)
            .field("url", &"<signed url>")
            .field("link_expires_at", &self.link_expires_at)
            .field("stored_until", &self.stored_until)
            .finish()
    }
}

/// A row in the Shared Links list. Carries no URL: copying from the list
/// reissues a fresh link instead of reviving an old one.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SharedLinkSummary {
    id: String,
    filename: String,
    size: u64,
    created_at: String,
    stored_until: String,
    deleted_at: Option<String>,
}

impl SharedLinkSummary {
    fn from_row(row: &SharedAttachmentLink) -> Self {
        Self {
            id: row.id.clone(),
            filename: row.filename.clone(),
            size: stored_size(row.size),
            created_at: row.created_at.clone(),
            stored_until: row.expires_at.clone(),
            deleted_at: row.deleted_at.clone(),
        }
    }
}

fn stored_size(size: i64) -> u64 {
    u64::try_from(size).unwrap_or(0)
}

/// The one timestamp format stored in share rows: whole-second RFC 3339
/// UTC, so SQL text comparison is chronological.
fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse_rfc3339(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|parsed| parsed.with_timezone(&Utc))
}

fn plus_seconds(at: DateTime<Utc>, seconds: u64) -> DateTime<Utc> {
    let delta = TimeDelta::seconds(i64::try_from(seconds).unwrap_or(i64::MAX));
    at.checked_add_signed(delta).unwrap_or(at)
}

fn minus_days(at: DateTime<Utc>, days: i64) -> DateTime<Utc> {
    at.checked_sub_signed(TimeDelta::days(days)).unwrap_or(at)
}

/// What ties a stored privacy check to the current destination and
/// credentials. The fingerprint is a SHA-256 of the serialized
/// credentials, so rotating the secret (same destination, same keychain
/// id) also invalidates the old result. Only the fingerprint is stored,
/// never the credentials themselves.
fn credential_fingerprint(credentials: &PublishingCredentials) -> String {
    let serialized = serde_json::to_string(credentials).unwrap_or_default();
    Sha256::digest(serialized.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn destination_json(destination: &Destination) -> String {
    serde_json::to_string(destination).unwrap_or_default()
}

/// The publishing destination and its credentials as loaded from the
/// database and keychain, with the stored privacy check beside them.
/// Credentials are `Err(message)` when the keychain read failed, so the
/// status command can report that instead of failing outright.
struct LoadedDestination {
    destination: Destination,
    credential_id: String,
    credentials: Option<Result<PublishingCredentials, String>>,
    privacy: Option<PrivacyCheckRecord>,
}

/// The values a stored privacy check must match to count for the current
/// destination and credentials.
#[derive(Clone)]
struct PrivacyIdentity {
    destination_json: String,
    credential_id: String,
    fingerprint: String,
    public_base_url: String,
}

fn privacy_identity(loaded: &LoadedDestination) -> Option<PrivacyIdentity> {
    let credentials = loaded.credentials.as_ref()?.as_ref().ok()?;
    Some(PrivacyIdentity {
        destination_json: destination_json(&loaded.destination),
        credential_id: loaded.credential_id.clone(),
        fingerprint: credential_fingerprint(credentials),
        public_base_url: loaded.destination.public_base_url().to_string(),
    })
}

/// Whether sharing can proceed against the loaded destination, before
/// any privacy check runs.
enum Readiness {
    Unconfigured,
    Unsupported(String),
    CredentialsFailed(String),
    Unchecked,
    Ready,
    Failed(String),
}

fn readiness(loaded: Option<&LoadedDestination>) -> Readiness {
    let Some(loaded) = loaded else {
        return Readiness::Unconfigured;
    };
    if loaded.destination.is_filebase() {
        return Readiness::Unsupported(FILEBASE_MESSAGE.to_string());
    }
    let credentials = match loaded.credentials.as_ref() {
        Some(Ok(credentials)) => credentials,
        Some(Err(message)) => return Readiness::CredentialsFailed(message.clone()),
        None => return Readiness::CredentialsFailed(CREDENTIALS_MESSAGE.to_string()),
    };
    match credentials {
        PublishingCredentials::S3(credentials) => {
            if credentials.has_session_token() {
                return Readiness::Unsupported(SESSION_TOKEN_SHARE_MESSAGE.to_string());
            }
        }
        PublishingCredentials::Filebase { .. } => {
            return Readiness::CredentialsFailed(
                "Enter credentials for the selected publishing destination.".to_string(),
            );
        }
    }
    let identity = PrivacyIdentity {
        destination_json: destination_json(&loaded.destination),
        credential_id: loaded.credential_id.clone(),
        fingerprint: credential_fingerprint(credentials),
        public_base_url: loaded.destination.public_base_url().to_string(),
    };
    match loaded.privacy.as_ref().filter(|record| {
        record.matches(
            &identity.destination_json,
            &identity.credential_id,
            &identity.fingerprint,
        )
    }) {
        Some(record) if record.state == PRIVACY_STATE_FAILED => Readiness::Failed(
            record
                .message
                .clone()
                .unwrap_or_else(|| "The sharing privacy check failed.".to_string()),
        ),
        Some(record) if record.state == PRIVACY_STATE_READY => Readiness::Ready,
        _ => Readiness::Unchecked,
    }
}

fn load_destination(database: &Database) -> AppResult<Option<LoadedDestination>> {
    let Some((destination, credential_id)) = database.note_publishing_destination()? else {
        return Ok(None);
    };
    let credentials = if destination.is_filebase() {
        None
    } else {
        Some(read_credentials(&credential_id).map_err(|error| error.to_string()))
    };
    Ok(Some(LoadedDestination {
        privacy: database.shared_link_privacy_check()?,
        destination,
        credential_id,
        credentials,
    }))
}

async fn load_destination_async(database: &Arc<Database>) -> AppResult<Option<LoadedDestination>> {
    let database = database.clone();
    run_database_task(move || load_destination(&database)).await
}

fn transport_for_loaded(loaded: &LoadedDestination) -> AppResult<S3PublicationTransport> {
    if loaded.destination.is_filebase() {
        return Err(AppError::message(FILEBASE_MESSAGE));
    }
    let credentials = match loaded.credentials.as_ref() {
        Some(Ok(credentials)) => credentials,
        Some(Err(message)) => return Err(AppError::message(message.clone())),
        None => return Err(AppError::message(CREDENTIALS_MESSAGE)),
    };
    loaded.destination.s3_transport(credentials)
}

fn privacy_record(
    identity: &PrivacyIdentity,
    state: &str,
    message: Option<String>,
    link_download_name: Option<LinkDownloadName>,
    now: DateTime<Utc>,
) -> PrivacyCheckRecord {
    PrivacyCheckRecord {
        destination_json: identity.destination_json.clone(),
        credential_id: identity.credential_id.clone(),
        credential_fingerprint: identity.fingerprint.clone(),
        state: state.to_string(),
        message,
        checked_at: rfc3339(now),
        link_download_name: link_download_name.map(|name| name.as_str().to_string()),
    }
}

/// How links for the loaded destination carry the download name, from
/// a stored privacy check that passed for these exact destination and
/// credentials. Anything less certain keeps the name in the link.
fn recorded_download_name(loaded: &LoadedDestination) -> LinkDownloadName {
    let Some(identity) = privacy_identity(loaded) else {
        return LinkDownloadName::InLink;
    };
    loaded
        .privacy
        .as_ref()
        .filter(|record| {
            record.state == PRIVACY_STATE_READY
                && record.matches(
                    &identity.destination_json,
                    &identity.credential_id,
                    &identity.fingerprint,
                )
        })
        .and_then(|record| record.link_download_name.as_deref())
        .and_then(LinkDownloadName::parse)
        .unwrap_or(LinkDownloadName::InLink)
}

/// Runs the privacy check when it has not passed for this destination and
/// credentials yet, and stores the outcome either way. A stored failure
/// refuses the share with the step that failed; sharing is never made
/// public as a fallback. A pass recorded before the check learned how
/// links carry the download name runs the check again. Returns how
/// links carry the name.
async fn ensure_privacy_ready(
    database: &Database,
    transport: &S3PublicationTransport,
    identity: &PrivacyIdentity,
    privacy: &Option<PrivacyCheckRecord>,
    now: DateTime<Utc>,
) -> AppResult<LinkDownloadName> {
    let matching = privacy.as_ref().filter(|record| {
        record.matches(
            &identity.destination_json,
            &identity.credential_id,
            &identity.fingerprint,
        )
    });
    match matching {
        Some(record) if record.state == PRIVACY_STATE_READY => {
            if let Some(name) = record
                .link_download_name
                .as_deref()
                .and_then(LinkDownloadName::parse)
            {
                return Ok(name);
            }
        }
        Some(record) if record.state == PRIVACY_STATE_FAILED => {
            return Err(AppError::message(record.message.clone().unwrap_or_else(
                || "The sharing privacy check failed.".to_string(),
            )));
        }
        _ => {}
    }
    match transport
        .privacy_check(Some(&identity.public_base_url))
        .await
    {
        Ok(name) => {
            database.store_shared_link_privacy_check(&privacy_record(
                identity,
                PRIVACY_STATE_READY,
                None,
                Some(name),
                now,
            ))?;
            Ok(name)
        }
        Err(failure) => {
            let message = failure.to_string();
            // Persisting the failure is best-effort: the share is refused
            // either way, and the next attempt rechecks.
            let _ = database.store_shared_link_privacy_check(&privacy_record(
                identity,
                PRIVACY_STATE_FAILED,
                Some(message.clone()),
                None,
                now,
            ));
            Err(AppError::message(message))
        }
    }
}

/// The core of `share_attachment`, over already-loaded bytes so tests can
/// drive it against the fake S3 server. Enforces the blocked-file and
/// size rules, runs or reuses the privacy check, reuses a still-stored
/// copy of the same attachment without uploading again, and issues a
/// fresh three-day link.
#[allow(clippy::too_many_arguments)]
async fn share_bytes(
    database: &Database,
    transport: &S3PublicationTransport,
    identity: &PrivacyIdentity,
    privacy: &Option<PrivacyCheckRecord>,
    message_id: &str,
    attachment_id: &str,
    filename: &str,
    bytes: &[u8],
    now: DateTime<Utc>,
) -> AppResult<SharedLink> {
    if let Some(reason) = attachment_security::share_block_reason(filename, bytes) {
        return Err(AppError::message(reason));
    }
    if bytes.len() as u64 > MAX_SHARED_OBJECT_BYTES {
        return Err(AppError::message(format!(
            "This file is too large to share as a link. Share links are limited to {} MiB.",
            MAX_SHARED_OBJECT_BYTES / 1024 / 1024
        )));
    }
    let download_name = ensure_privacy_ready(database, transport, identity, privacy, now).await?;

    let link_expiry = plus_seconds(now, SHARE_EXPIRY_SECONDS);
    if let Some(existing) =
        database.stored_shared_link_for_mail_attachment(message_id, attachment_id)?
    {
        let url = transport.presign_shared(
            &existing.object_key,
            &existing.filename,
            SHARE_EXPIRY_SECONDS,
            download_name,
        )?;
        let stored_until = parse_rfc3339(&existing.expires_at)
            .unwrap_or(link_expiry)
            .max(link_expiry);
        database.raise_shared_link_expiry(&existing.id, &rfc3339(stored_until))?;
        return Ok(SharedLink {
            id: existing.id,
            filename: existing.filename,
            size: stored_size(existing.size),
            url: url.to_string(),
            link_expires_at: rfc3339(link_expiry),
            stored_until: rfc3339(stored_until),
        });
    }

    let object_id = Uuid::new_v4();
    let object_key = transport.upload_shared(object_id, bytes, filename).await?;
    let url = match transport.presign_shared(
        &object_key,
        filename,
        SHARE_EXPIRY_SECONDS,
        download_name,
    ) {
        Ok(url) => url,
        Err(error) => {
            let _ = transport.delete_shared(&object_key).await;
            return Err(error.into());
        }
    };
    let row = SharedAttachmentLink {
        id: object_id.to_string(),
        object_key: object_key.clone(),
        filename: attachment_security::normalize_filename(filename),
        size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        source_kind: SOURCE_KIND_MAIL_ATTACHMENT.to_string(),
        source_message_id: Some(message_id.to_string()),
        source_attachment_id: Some(attachment_id.to_string()),
        source_note_attachment_id: None,
        created_at: rfc3339(now),
        expires_at: rfc3339(link_expiry),
        deleted_at: None,
    };
    if let Err(error) = database.insert_shared_link(&row) {
        let _ = transport.delete_shared(&object_key).await;
        return Err(error.into());
    }
    Ok(SharedLink {
        id: row.id,
        filename: row.filename,
        size: stored_size(row.size),
        url: url.to_string(),
        link_expires_at: rfc3339(link_expiry),
        stored_until: rfc3339(link_expiry),
    })
}

fn expiry_seconds_for_days(days: u32) -> Option<u64> {
    match days {
        1 | 3 | 7 => Some(u64::from(days) * DAY_SECONDS),
        _ => None,
    }
}

/// The core of `reissue_share_link`: presigns a fresh link for a stored
/// copy without uploading again. `days` is 1, 3, or 7, or `None` for a
/// link valid until the copy's current expiry (the list's Copy Link).
/// A chosen lifetime that outlives the stored expiry raises it, so
/// cleanup keeps the copy while any issued link still works.
/// `download_name` comes from the stored privacy check.
async fn reissue_with_transport(
    database: &Database,
    transport: &S3PublicationTransport,
    id: &str,
    days: Option<u32>,
    download_name: LinkDownloadName,
    now: DateTime<Utc>,
) -> AppResult<SharedLink> {
    let requested_seconds = match days {
        None => None,
        Some(days) => Some(
            expiry_seconds_for_days(days)
                .ok_or_else(|| AppError::message("Choose a link lifetime of 1, 3, or 7 days."))?,
        ),
    };
    let row = database
        .shared_link(id)?
        .ok_or_else(|| AppError::message("That shared link no longer exists."))?;
    if row.deleted_at.is_some() {
        return Err(AppError::message(
            "This copy has been stopped, so it no longer has a share link. Share the file again to create a new one.",
        ));
    }
    let stored_expiry = parse_rfc3339(&row.expires_at)
        .ok_or_else(|| AppError::message("This shared link has expired."))?;
    if stored_expiry <= now {
        return Err(AppError::message("This shared link has expired."));
    }
    let (seconds, link_expiry) = match requested_seconds {
        Some(seconds) => (seconds, plus_seconds(now, seconds)),
        None => {
            let seconds = u64::try_from((stored_expiry - now).num_seconds())
                .map_err(|_| AppError::message("This shared link has expired."))?;
            (seconds, stored_expiry)
        }
    };
    let url = transport.presign_shared(&row.object_key, &row.filename, seconds, download_name)?;
    let stored_until = stored_expiry.max(link_expiry);
    if days.is_some() {
        database.raise_shared_link_expiry(&row.id, &rfc3339(stored_until))?;
    }
    Ok(SharedLink {
        id: row.id,
        filename: row.filename,
        size: stored_size(row.size),
        url: url.to_string(),
        link_expires_at: rfc3339(link_expiry),
        stored_until: rfc3339(stored_until),
    })
}

/// The core of `stop_sharing`: deletes the stored copy and marks its row.
/// Returns whether a live copy was stopped; an unknown or already
/// stopped id is a no-op so stopping is safe to retry.
async fn stop_with_transport(
    database: &Database,
    transport: &S3PublicationTransport,
    id: &str,
    now: DateTime<Utc>,
) -> AppResult<bool> {
    let Some(row) = database.shared_link(id)? else {
        return Ok(false);
    };
    if row.deleted_at.is_some() {
        return Ok(false);
    }
    transport.delete_shared(&row.object_key).await?;
    database.mark_shared_link_deleted(&row.id, &rfc3339(now))?;
    Ok(true)
}

/// How stopping every stored copy ended: how many rows were stopped and
/// how many copies could not be deleted.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct StopAllOutcome {
    pub stopped: usize,
    pub failed: usize,
}

/// Stops every still-stored copy through `transport`, marking each row
/// as its copy is deleted. Every copy is attempted, so a failure leaves
/// only the failed copies live; a caller that must switch nothing on
/// failure (changing the publishing destination) checks `failed` and
/// refuses, and a retry stops just the copies that remain.
pub(crate) async fn stop_all_stored_shared_links(
    database: &Database,
    transport: &S3PublicationTransport,
    now: DateTime<Utc>,
) -> AppResult<StopAllOutcome> {
    let mut outcome = StopAllOutcome::default();
    for row in database.stored_shared_links()? {
        match stop_with_transport(database, transport, &row.id, now).await {
            Ok(_) => outcome.stopped += 1,
            Err(error) => {
                outcome.failed += 1;
                log::warn!(target: "attachment_sharing", "could not stop shared link {} while changing destination: {error}", row.id);
            }
        }
    }
    Ok(outcome)
}

#[derive(Default)]
struct CleanupOutcome {
    deleted: usize,
    pending: usize,
    purged: usize,
}

/// One cleanup pass: purge rows deleted more than 30 days ago, then
/// delete the stored copy of every row whose latest link has expired.
/// A failed delete (or no transport to delete through) leaves the row
/// live so the next hourly pass retries it.
async fn cleanup_expired(
    database: &Database,
    transport: Option<&S3PublicationTransport>,
    now: DateTime<Utc>,
) -> CleanupOutcome {
    let mut outcome = CleanupOutcome::default();
    let now_text = rfc3339(now);
    let purge_before = rfc3339(minus_days(now, DELETED_ROW_RETENTION_DAYS));
    match database.purge_shared_links_deleted_before(&purge_before) {
        Ok(purged) => outcome.purged = purged,
        Err(error) => {
            log::warn!(target: "attachment_sharing", "could not purge old shared links: {error}");
        }
    }
    let expired = match database.expired_shared_links(&now_text) {
        Ok(rows) => rows,
        Err(error) => {
            log::warn!(target: "attachment_sharing", "could not list expired shared links: {error}");
            return outcome;
        }
    };
    for row in expired {
        let Some(transport) = transport else {
            outcome.pending += 1;
            continue;
        };
        match transport.delete_shared(&row.object_key).await {
            Ok(()) => match database.mark_shared_link_deleted(&row.id, &now_text) {
                Ok(_) => outcome.deleted += 1,
                Err(error) => {
                    log::warn!(target: "attachment_sharing", "could not mark shared link {} deleted: {error}", row.id);
                    outcome.pending += 1;
                }
            },
            Err(error) => {
                log::warn!(target: "attachment_sharing", "could not delete expired shared file {}: {error}", row.id);
                outcome.pending += 1;
            }
        }
    }
    outcome
}

async fn cleanup_once(state: &AppState) -> AppResult<CleanupOutcome> {
    let _guard = state.note_publishing_lock.lock().await;
    let loaded = load_destination_async(&state.database).await?;
    let transport = loaded
        .as_ref()
        .and_then(|loaded| transport_for_loaded(loaded).ok());
    Ok(cleanup_expired(&state.database, transport.as_ref(), Utc::now()).await)
}

/// Deletes expired stored copies on launch and then hourly, following
/// the other background loops in `lib.rs`. The first pass runs as soon
/// as `AppState` is available.
pub(crate) fn spawn_shared_link_cleanup(handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            if let Some(state) = handle.try_state::<AppState>() {
                match cleanup_once(&state).await {
                    Ok(outcome) => {
                        if outcome.deleted > 0 || outcome.purged > 0 {
                            log::info!(target: "attachment_sharing", "shared link cleanup deleted {} expired cop{} and purged {} old row{}", outcome.deleted, if outcome.deleted == 1 { "y" } else { "ies" }, outcome.purged, if outcome.purged == 1 { "" } else { "s" });
                        }
                        if outcome.pending > 0 {
                            log::warn!(target: "attachment_sharing", "shared link cleanup left {} expired cop{} for the next run", outcome.pending, if outcome.pending == 1 { "y" } else { "ies" });
                        }
                    }
                    Err(error) => {
                        log::warn!(target: "attachment_sharing", "shared link cleanup failed: {error}");
                    }
                }
            }
            tokio::time::sleep(CLEANUP_INTERVAL).await;
        }
    });
}

#[tauri::command]
pub(crate) async fn attachment_sharing_status(
    state: State<'_, AppState>,
) -> AppResult<SharingStatus> {
    let loaded = load_destination_async(&state.database).await?;
    Ok(match readiness(loaded.as_ref()) {
        Readiness::Unconfigured => SharingStatus {
            state: "unconfigured",
            message: None,
        },
        Readiness::Unsupported(message) => SharingStatus {
            state: "unsupported",
            message: Some(message),
        },
        Readiness::CredentialsFailed(message) | Readiness::Failed(message) => SharingStatus {
            state: "failed",
            message: Some(message),
        },
        Readiness::Unchecked => SharingStatus {
            state: "unchecked",
            message: None,
        },
        Readiness::Ready => SharingStatus {
            state: "ready",
            message: None,
        },
    })
}

/// Refuses destinations sharing cannot use at all. A failed privacy
/// check also lands here only via `share_bytes`, which re-derives it
/// from the stored record and names the failing step.
fn refuse_unsupported_destination(loaded: &LoadedDestination) -> AppResult<()> {
    match readiness(Some(loaded)) {
        Readiness::Unsupported(message) => Err(AppError::message(message)),
        Readiness::CredentialsFailed(message) => Err(AppError::message(message)),
        _ => Ok(()),
    }
}

#[tauri::command]
pub(crate) async fn share_attachment(
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<SharedLink> {
    let _guard = state.note_publishing_lock.lock().await;
    // The same loader Save uses: cached payload bytes, with the provider
    // as fallback. `commands::attachments::load_attachment` is a thin
    // forward to this service, kept in `services` so this module needs
    // no desktop-only command module.
    let (filename, _, bytes) = crate::services::load_attachment(
        state.database.clone(),
        &state.correspondence,
        &message_id,
        &attachment_id,
    )
    .await?;
    let loaded = load_destination_async(&state.database)
        .await?
        .ok_or_else(|| AppError::message(UNCONFIGURED_MESSAGE))?;
    refuse_unsupported_destination(&loaded)?;
    let transport = transport_for_loaded(&loaded)?;
    let identity =
        privacy_identity(&loaded).ok_or_else(|| AppError::message(CREDENTIALS_MESSAGE))?;
    share_bytes(
        &state.database,
        &transport,
        &identity,
        &loaded.privacy,
        &message_id,
        &attachment_id,
        &filename,
        &bytes,
        Utc::now(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn reissue_share_link(
    id: String,
    days: Option<u32>,
    state: State<'_, AppState>,
) -> AppResult<SharedLink> {
    let _guard = state.note_publishing_lock.lock().await;
    let loaded = load_destination_async(&state.database)
        .await?
        .ok_or_else(|| AppError::message(UNCONFIGURED_MESSAGE))?;
    let transport = transport_for_loaded(&loaded)?;
    let download_name = recorded_download_name(&loaded);
    reissue_with_transport(
        &state.database,
        &transport,
        &id,
        days,
        download_name,
        Utc::now(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn stop_sharing(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let _guard = state.note_publishing_lock.lock().await;
    // Already stopped (or never existed): nothing to delete, so no
    // destination is needed to agree.
    let database = state.database.clone();
    let stop_id = id.clone();
    let existing = run_database_task(move || database.shared_link(&stop_id)).await?;
    match existing {
        None => return Ok(()),
        Some(row) if row.deleted_at.is_some() => return Ok(()),
        Some(_) => {}
    }
    let loaded = match load_destination_async(&state.database).await? {
        Some(loaded) => loaded,
        None => {
            return Err(AppError::message(
                "The publishing destination is missing, so the stored copy can't be deleted from storage.",
            ));
        }
    };
    let transport = transport_for_loaded(&loaded)?;
    stop_with_transport(&state.database, &transport, &id, Utc::now()).await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_shared_links(
    state: State<'_, AppState>,
) -> AppResult<Vec<SharedLinkSummary>> {
    let database = state.database.clone();
    let retained_after = rfc3339(minus_days(Utc::now(), DELETED_ROW_RETENTION_DAYS));
    run_database_task(move || -> AppResult<Vec<SharedLinkSummary>> {
        Ok(database
            .list_shared_links(&retained_after)?
            .iter()
            .map(SharedLinkSummary::from_row)
            .collect())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3_transport::fake_server::{self, FakeS3Server};
    use crate::s3_transport::S3Credentials;

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn expected(at: DateTime<Utc>) -> String {
        at.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    fn transport(server: &FakeS3Server, credentials: &S3Credentials) -> S3PublicationTransport {
        S3PublicationTransport::for_test(&server.config("notes"), credentials).unwrap()
    }

    fn identity(server: &FakeS3Server, fingerprint: &str) -> PrivacyIdentity {
        PrivacyIdentity {
            destination_json: "dest".to_string(),
            credential_id: "cred".to_string(),
            fingerprint: fingerprint.to_string(),
            // Point the derived public address at the fake server, as a
            // custom-domain public base would resolve in production.
            public_base_url: format!("{}/{}/notes", server.endpoint(), fake_server::BUCKET),
        }
    }

    fn assert_no_secrets(text: &str, token: Option<&str>) {
        assert!(
            !text.contains(fake_server::SECRET_KEY),
            "secret leaked: {text}"
        );
        assert!(!text.contains("Signature="), "signature leaked: {text}");
        if let Some(token) = token {
            assert!(!text.contains(token), "session token leaked: {text}");
        }
    }

    #[tokio::test]
    async fn second_share_of_a_stored_copy_issues_a_new_link_without_uploading() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();

        let first = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap();
        assert_eq!(first.filename, "report.pdf");
        assert_eq!(first.size, 11);
        assert_eq!(first.link_expires_at, expected(now + TimeDelta::days(3)));
        assert_eq!(first.stored_until, first.link_expires_at);
        assert!(first.url.contains("X-Amz-Expires=259200"), "{}", first.url);
        // The fake provider serves the stored header, so the link leaves
        // the download name out.
        assert!(
            !first.url.contains("response-content-disposition"),
            "{}",
            first.url
        );
        let stored = database.shared_link_privacy_check().unwrap().unwrap();
        assert_eq!(stored.state, PRIVACY_STATE_READY);
        assert_eq!(stored.credential_fingerprint, "fp-1");
        assert_eq!(stored.link_download_name.as_deref(), Some("stored"));

        let later = now + TimeDelta::days(1);
        let second = share_bytes(
            &database,
            &transport,
            &identity,
            &Some(stored),
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            later,
        )
        .await
        .unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!(second.link_expires_at, expected(now + TimeDelta::days(4)));
        assert_eq!(second.stored_until, second.link_expires_at);
        // One stored object: the second share only signed a new link.
        assert_eq!(server.state().objects.len(), 1);
        let row = database.shared_link(&first.id).unwrap().unwrap();
        assert_eq!(row.expires_at, expected(now + TimeDelta::days(4)));
        assert_eq!(row.object_key, format!("notes-shared-files/{}", first.id));
    }

    #[tokio::test]
    async fn share_refuses_blocked_and_oversize_files_before_uploading() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();

        let blocked = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a1",
            "invoice.exe",
            b"plain bytes",
            now,
        )
        .await
        .unwrap_err();
        assert!(
            blocked.to_string().contains("can't be shared as links"),
            "{blocked}"
        );

        let renamed = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a2",
            "notes.txt",
            b"#!/bin/sh\nrm -rf /\n",
            now,
        )
        .await
        .unwrap_err();
        assert!(
            renamed.to_string().contains("file contents identify"),
            "{renamed}"
        );

        let oversize = vec![7u8; (MAX_SHARED_OBJECT_BYTES + 1) as usize];
        let too_big = share_bytes(
            &database, &transport, &identity, &None, "m1", "a3", "big.bin", &oversize, now,
        )
        .await
        .unwrap_err();
        assert!(
            too_big.to_string().contains("too large to share"),
            "{too_big}"
        );

        assert!(server.state().objects.is_empty());
        assert!(database.shared_link_privacy_check().unwrap().is_none());
    }

    #[tokio::test]
    async fn failed_privacy_check_is_named_stored_and_refuses_the_share() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.serve_unsigned_object_gets = true;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();

        let error = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap_err();
        let text = error.to_string();
        assert!(
            text.contains(
                "Privacy check failed while checking that the test file is not public \
                 at the storage endpoint"
            ),
            "{text}"
        );
        assert_no_secrets(&text, None);
        // Neither the test object nor the real file remains stored.
        assert!(server.state().objects.is_empty());

        let stored = database.shared_link_privacy_check().unwrap().unwrap();
        assert_eq!(stored.state, PRIVACY_STATE_FAILED);
        assert!(stored
            .message
            .as_deref()
            .unwrap()
            .contains("storage endpoint"));

        // The stored failure refuses the next share the same way.
        let again = share_bytes(
            &database,
            &transport,
            &identity,
            &Some(stored),
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap_err();
        assert!(
            again.to_string().contains("Privacy check failed"),
            "{again}"
        );
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn a_stale_privacy_result_is_rechecked() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let stale_identity = identity(&server, "fp-old");
        let identity = identity(&server, "fp-new");
        let now = fixed_now();

        // A failure recorded for other credentials must not block, or
        // vouch for, this destination: the check runs again.
        let stale = privacy_record(
            &stale_identity,
            PRIVACY_STATE_FAILED,
            Some(
                "Privacy check failed while uploading the privacy-check test file: old".to_string(),
            ),
            None,
            now,
        );
        database.store_shared_link_privacy_check(&stale).unwrap();

        let link = share_bytes(
            &database,
            &transport,
            &identity,
            &Some(stale),
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap();
        assert_eq!(link.filename, "report.pdf");
        let stored = database.shared_link_privacy_check().unwrap().unwrap();
        assert_eq!(stored.state, PRIVACY_STATE_READY);
        assert_eq!(stored.credential_fingerprint, "fp-new");
    }

    #[tokio::test]
    async fn a_pass_recorded_before_link_names_were_checked_is_rechecked() {
        let server = FakeS3Server::spawn().await;
        server.state().faults.ignore_stored_content_disposition = true;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();

        // A ready result from before the upgrade has no link name.
        let legacy = privacy_record(&identity, PRIVACY_STATE_READY, None, None, now);
        database.store_shared_link_privacy_check(&legacy).unwrap();

        let link = share_bytes(
            &database,
            &transport,
            &identity,
            &Some(legacy),
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap();
        // This provider ignores the stored header, so the link keeps it.
        assert!(
            link.url.contains("response-content-disposition"),
            "{}",
            link.url
        );
        let stored = database.shared_link_privacy_check().unwrap().unwrap();
        assert_eq!(stored.state, PRIVACY_STATE_READY);
        assert_eq!(stored.link_download_name.as_deref(), Some("in_link"));
        assert_eq!(
            server.state().objects.len(),
            1,
            "only the shared file remains"
        );
    }

    #[test]
    fn reissued_links_follow_only_a_matching_ready_check() {
        let credentials = Some(Ok(PublishingCredentials::S3(FakeS3Server::credentials())));
        let destination = s3_destination();
        let fingerprint = match credentials.as_ref() {
            Some(Ok(credentials)) => credential_fingerprint(credentials),
            _ => unreachable!(),
        };
        let with = |state: &str, fingerprint: &str, name: Option<&str>| {
            let mut record = record_for(&destination, "cred-1", fingerprint, state, None);
            record.link_download_name = name.map(str::to_string);
            loaded(destination.clone(), credentials.clone(), Some(record))
        };

        assert_eq!(
            recorded_download_name(&with(PRIVACY_STATE_READY, &fingerprint, Some("stored"))),
            LinkDownloadName::Stored
        );
        assert_eq!(
            recorded_download_name(&with(PRIVACY_STATE_READY, &fingerprint, Some("in_link"))),
            LinkDownloadName::InLink
        );
        assert_eq!(
            recorded_download_name(&with(PRIVACY_STATE_READY, &fingerprint, None)),
            LinkDownloadName::InLink
        );
        // A result for other credentials, or a failed one, vouches for nothing.
        assert_eq!(
            recorded_download_name(&with(PRIVACY_STATE_READY, "fp-other", Some("stored"))),
            LinkDownloadName::InLink
        );
        assert_eq!(
            recorded_download_name(&with(PRIVACY_STATE_FAILED, &fingerprint, Some("stored"))),
            LinkDownloadName::InLink
        );
        assert_eq!(
            recorded_download_name(&loaded(destination.clone(), credentials.clone(), None)),
            LinkDownloadName::InLink
        );
    }

    #[tokio::test]
    async fn temporary_credentials_are_refused_without_leaking_secrets() {
        const TOKEN: &str = "session-token-abc";
        let server = FakeS3Server::spawn().await;
        server.state().session_token = Some(TOKEN.to_string());
        let mut credentials = FakeS3Server::credentials();
        credentials.session_token = Some(TOKEN.to_string());
        let database = Database::open_memory();
        let transport = transport(&server, &credentials);
        let identity = identity(&server, "fp-1");

        let error = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            fixed_now(),
        )
        .await
        .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("long-lived"), "{text}");
        assert_no_secrets(&text, Some(TOKEN));
        assert!(server.state().objects.is_empty());
    }

    #[tokio::test]
    async fn reissue_validates_lifetime_raises_expiry_and_refuses_dead_rows() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();
        let shared = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap();
        let id = shared.id.clone();

        // Seven days outlives the stored three-day expiry: it raises.
        let week = reissue_with_transport(
            &database,
            &transport,
            &id,
            Some(7),
            LinkDownloadName::InLink,
            now,
        )
        .await
        .unwrap();
        assert_eq!(week.link_expires_at, expected(now + TimeDelta::days(7)));
        assert_eq!(week.stored_until, week.link_expires_at);
        assert_eq!(
            database.shared_link(&id).unwrap().unwrap().expires_at,
            expected(now + TimeDelta::days(7))
        );

        // One day from day 1 ends sooner; the stored copy still lives
        // until the seven-day link it issued earlier.
        let day = reissue_with_transport(
            &database,
            &transport,
            &id,
            Some(1),
            LinkDownloadName::InLink,
            now + TimeDelta::days(1),
        )
        .await
        .unwrap();
        assert_eq!(day.link_expires_at, expected(now + TimeDelta::days(2)));
        assert_eq!(day.stored_until, expected(now + TimeDelta::days(7)));
        assert!(day.url.contains("X-Amz-Expires=86400"), "{}", day.url);

        // No lifetime: valid until the row's current expiry.
        let until_expiry = reissue_with_transport(
            &database,
            &transport,
            &id,
            None,
            LinkDownloadName::InLink,
            now + TimeDelta::days(2),
        )
        .await
        .unwrap();
        assert_eq!(
            until_expiry.link_expires_at,
            expected(now + TimeDelta::days(7))
        );
        assert!(
            until_expiry.url.contains("X-Amz-Expires=432000"),
            "{}",
            until_expiry.url
        );

        let invalid = reissue_with_transport(
            &database,
            &transport,
            &id,
            Some(2),
            LinkDownloadName::InLink,
            now,
        )
        .await
        .unwrap_err();
        assert!(invalid.to_string().contains("1, 3, or 7"), "{invalid}");

        let missing = reissue_with_transport(
            &database,
            &transport,
            "missing",
            None,
            LinkDownloadName::InLink,
            now,
        )
        .await
        .unwrap_err();
        assert!(
            missing.to_string().contains("no longer exists"),
            "{missing}"
        );

        let expired = reissue_with_transport(
            &database,
            &transport,
            &id,
            Some(7),
            LinkDownloadName::InLink,
            now + TimeDelta::days(8),
        )
        .await
        .unwrap_err();
        assert!(expired.to_string().contains("expired"), "{expired}");

        stop_with_transport(&database, &transport, &id, now)
            .await
            .unwrap();
        let stopped = reissue_with_transport(
            &database,
            &transport,
            &id,
            None,
            LinkDownloadName::InLink,
            now,
        )
        .await
        .unwrap_err();
        assert!(stopped.to_string().contains("stopped"), "{stopped}");
    }

    #[tokio::test]
    async fn stop_sharing_deletes_the_object_and_marks_the_row() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();
        let shared = share_bytes(
            &database,
            &transport,
            &identity,
            &None,
            "m1",
            "a1",
            "report.pdf",
            b"hello share",
            now,
        )
        .await
        .unwrap();
        assert_eq!(server.state().objects.len(), 1);

        let stopped_at = now + TimeDelta::hours(1);
        assert!(
            stop_with_transport(&database, &transport, &shared.id, stopped_at)
                .await
                .unwrap()
        );
        assert!(server.state().objects.is_empty());
        let row = database.shared_link(&shared.id).unwrap().unwrap();
        assert_eq!(
            row.deleted_at.as_deref(),
            Some(expected(stopped_at).as_str())
        );

        // Stopping again, or an unknown id, is a harmless no-op.
        assert!(!stop_with_transport(&database, &transport, &shared.id, now)
            .await
            .unwrap());
        assert!(!stop_with_transport(&database, &transport, "missing", now)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn stopping_every_stored_copy_counts_failures_and_retries_the_rest() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let identity = identity(&server, "fp-1");
        let now = fixed_now();
        for (message, attachment) in [("m1", "a1"), ("m2", "a2")] {
            share_bytes(
                &database,
                &transport,
                &identity,
                &None,
                message,
                attachment,
                "report.pdf",
                b"hello share",
                now,
            )
            .await
            .unwrap();
        }
        assert_eq!(server.state().objects.len(), 2);

        server.state().faults.deny_delete = true;
        let refused = stop_all_stored_shared_links(&database, &transport, now)
            .await
            .unwrap();
        assert_eq!(
            refused,
            StopAllOutcome {
                stopped: 0,
                failed: 2
            }
        );
        assert_eq!(database.stored_shared_links().unwrap().len(), 2);

        server.state().faults.deny_delete = false;
        let stopped_at = now + TimeDelta::hours(1);
        let stopped = stop_all_stored_shared_links(&database, &transport, stopped_at)
            .await
            .unwrap();
        assert_eq!(
            stopped,
            StopAllOutcome {
                stopped: 2,
                failed: 0
            }
        );
        assert!(server.state().objects.is_empty());
        assert!(database.stored_shared_links().unwrap().is_empty());
    }

    fn cleanup_row(
        id: &str,
        object_key: &str,
        expires_at: DateTime<Utc>,
        deleted_at: Option<DateTime<Utc>>,
    ) -> SharedAttachmentLink {
        SharedAttachmentLink {
            id: id.to_string(),
            object_key: object_key.to_string(),
            filename: "file.txt".to_string(),
            size: 1,
            source_kind: SOURCE_KIND_MAIL_ATTACHMENT.to_string(),
            source_message_id: Some(format!("m-{id}")),
            source_attachment_id: Some("a1".to_string()),
            source_note_attachment_id: None,
            created_at: expected(fixed_now() - TimeDelta::days(40)),
            expires_at: expected(expires_at),
            deleted_at: deleted_at.map(expected),
        }
    }

    #[tokio::test]
    async fn cleanup_deletes_only_expired_copies_retries_failures_and_purges_old_rows() {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let transport = transport(&server, &FakeS3Server::credentials());
        let now = fixed_now();

        let expired_id = Uuid::new_v4();
        let expired_key = transport
            .upload_shared(expired_id, b"a", "a.txt")
            .await
            .unwrap();
        database
            .insert_shared_link(&cleanup_row(
                &expired_id.to_string(),
                &expired_key,
                now - TimeDelta::days(1),
                None,
            ))
            .unwrap();

        let live_id = Uuid::new_v4();
        let live_key = transport
            .upload_shared(live_id, b"b", "b.txt")
            .await
            .unwrap();
        database
            .insert_shared_link(&cleanup_row(
                &live_id.to_string(),
                &live_key,
                now + TimeDelta::days(3),
                None,
            ))
            .unwrap();

        let purged_id = Uuid::new_v4();
        database
            .insert_shared_link(&cleanup_row(
                &purged_id.to_string(),
                &transport.shared_key(purged_id),
                now - TimeDelta::days(31),
                Some(now - TimeDelta::days(31)),
            ))
            .unwrap();

        let recent_deleted_id = Uuid::new_v4();
        database
            .insert_shared_link(&cleanup_row(
                &recent_deleted_id.to_string(),
                &transport.shared_key(recent_deleted_id),
                now - TimeDelta::days(1),
                Some(now - TimeDelta::days(1)),
            ))
            .unwrap();

        // Deletes fail: the expired copy stays for the next run, and the
        // old deleted row is still purged.
        server.state().faults.deny_delete = true;
        let first = cleanup_expired(&database, Some(&transport), now).await;
        assert_eq!((first.deleted, first.pending, first.purged), (0, 1, 1));
        assert!(server.state().objects.contains_key(&expired_key));
        assert!(database
            .shared_link(&expired_id.to_string())
            .unwrap()
            .unwrap()
            .deleted_at
            .is_none());
        assert!(database
            .shared_link(&purged_id.to_string())
            .unwrap()
            .is_none());

        // Deletes work again: only the expired copy goes.
        server.state().faults.deny_delete = false;
        let second = cleanup_expired(&database, Some(&transport), now).await;
        assert_eq!((second.deleted, second.pending, second.purged), (1, 0, 0));
        assert!(!server.state().objects.contains_key(&expired_key));
        assert!(server.state().objects.contains_key(&live_key));
        assert_eq!(
            database
                .shared_link(&expired_id.to_string())
                .unwrap()
                .unwrap()
                .deleted_at
                .as_deref(),
            Some(expected(now).as_str())
        );
        assert!(database
            .shared_link(&recent_deleted_id.to_string())
            .unwrap()
            .is_some());
        assert!(database
            .shared_link(&live_id.to_string())
            .unwrap()
            .unwrap()
            .deleted_at
            .is_none());

        // Without a transport nothing is deleted, and the expired row
        // stays pending for a later run that has one.
        let stranded_id = Uuid::new_v4();
        database
            .insert_shared_link(&cleanup_row(
                &stranded_id.to_string(),
                &transport.shared_key(stranded_id),
                now - TimeDelta::days(1),
                None,
            ))
            .unwrap();
        let third = cleanup_expired(&database, None, now).await;
        assert_eq!((third.deleted, third.pending, third.purged), (0, 1, 0));
        assert!(database
            .shared_link(&stranded_id.to_string())
            .unwrap()
            .unwrap()
            .deleted_at
            .is_none());
    }

    fn s3_destination() -> Destination {
        serde_json::from_value(serde_json::json!({
            "storage": {
                "endpoint": "https://s3.example.com",
                "region": "us-east-1",
                "bucket": "sync-bucket",
                "prefix": "notes",
                "pathStyle": true
            },
            "publicBaseUrl": "https://pub.example/notes"
        }))
        .unwrap()
    }

    fn filebase_destination() -> Destination {
        serde_json::from_value(serde_json::json!({
            "provider": "filebase",
            "publicBaseUrl": "https://ipfs.example.org"
        }))
        .unwrap()
    }

    fn s3_credentials() -> PublishingCredentials {
        PublishingCredentials::S3(S3Credentials {
            access_key_id: "AKIAEXAMPLE".to_string(),
            secret_access_key: "secret".to_string(),
            session_token: None,
        })
    }

    fn loaded(
        destination: Destination,
        credentials: Option<Result<PublishingCredentials, String>>,
        privacy: Option<PrivacyCheckRecord>,
    ) -> LoadedDestination {
        LoadedDestination {
            destination,
            credential_id: "cred-1".to_string(),
            credentials,
            privacy,
        }
    }

    fn record_for(
        destination: &Destination,
        credential_id: &str,
        fingerprint: &str,
        state: &str,
        message: Option<String>,
    ) -> PrivacyCheckRecord {
        PrivacyCheckRecord {
            destination_json: destination_json(destination),
            credential_id: credential_id.to_string(),
            credential_fingerprint: fingerprint.to_string(),
            state: state.to_string(),
            message,
            checked_at: expected(fixed_now()),
            link_download_name: None,
        }
    }

    #[test]
    fn readiness_names_each_state() {
        assert!(matches!(readiness(None), Readiness::Unconfigured));

        let filebase = loaded(filebase_destination(), None, None);
        match readiness(Some(&filebase)) {
            Readiness::Unsupported(message) => assert!(message.contains("Filebase"), "{message}"),
            _ => panic!("Filebase must be unsupported"),
        }

        let mut temporary = FakeS3Server::credentials();
        temporary.session_token = Some("session-token-abc".to_string());
        let with_token = loaded(
            s3_destination(),
            Some(Ok(PublishingCredentials::S3(temporary))),
            None,
        );
        match readiness(Some(&with_token)) {
            Readiness::Unsupported(message) => {
                assert!(message.contains("long-lived"), "{message}")
            }
            _ => panic!("temporary credentials must be unsupported"),
        }

        let unreadable = loaded(
            s3_destination(),
            Some(Err("Save your publishing credentials again.".to_string())),
            None,
        );
        assert!(matches!(
            readiness(Some(&unreadable)),
            Readiness::CredentialsFailed(_)
        ));

        let credentials = s3_credentials();
        let fingerprint = credential_fingerprint(&credentials);
        let unchecked = loaded(s3_destination(), Some(Ok(credentials.clone())), None);
        assert!(matches!(readiness(Some(&unchecked)), Readiness::Unchecked));

        let destination = s3_destination();
        let ready_record = record_for(
            &destination,
            "cred-1",
            &fingerprint,
            PRIVACY_STATE_READY,
            None,
        );
        let ready = loaded(
            destination.clone(),
            Some(Ok(credentials.clone())),
            Some(ready_record),
        );
        assert!(matches!(readiness(Some(&ready)), Readiness::Ready));

        let failed_record = record_for(
            &destination,
            "cred-1",
            &fingerprint,
            PRIVACY_STATE_FAILED,
            Some("Privacy check failed while uploading: boom".to_string()),
        );
        let failed = loaded(
            destination.clone(),
            Some(Ok(credentials.clone())),
            Some(failed_record),
        );
        match readiness(Some(&failed)) {
            Readiness::Failed(message) => {
                assert!(
                    message.contains("Privacy check failed while uploading"),
                    "{message}"
                )
            }
            _ => panic!("matching failed record must be Failed"),
        }

        // Changed credentials (different fingerprint) or a different
        // credential id: the stored result no longer counts.
        let rotated = record_for(
            &destination,
            "cred-1",
            "other-fingerprint",
            PRIVACY_STATE_READY,
            None,
        );
        let rotated = loaded(
            destination.clone(),
            Some(Ok(credentials.clone())),
            Some(rotated),
        );
        assert!(matches!(readiness(Some(&rotated)), Readiness::Unchecked));

        let other_credential = record_for(
            &destination,
            "cred-2",
            &fingerprint,
            PRIVACY_STATE_READY,
            None,
        );
        let other_credential = loaded(destination, Some(Ok(credentials)), Some(other_credential));
        assert!(matches!(
            readiness(Some(&other_credential)),
            Readiness::Unchecked
        ));
    }
}
