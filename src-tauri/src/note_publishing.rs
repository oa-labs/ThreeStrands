//! Explicitly publish a rendered snapshot to a user-owned publishing destination.
//! Publishing and its credentials are device-local, independent of note sync.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tauri::State;
use threestrands_sync_transport::TransportError;
use url::Url;
use uuid::Uuid;

use crate::db::Database;
use crate::ipfs_note_page::note_page_car;
use crate::ipfs_transport::IpfsRpcTransport;
use crate::models::{Note, NoteAttachment};
use crate::s3_transport::{S3Config, S3Credentials, S3PublicationTransport};
use crate::transport_limits::MAX_OBJECT_BYTES;
use crate::{run_database_task, AppError, AppResult, AppState};

const KEYCHAIN_SERVICE: &str = "app.threestrands.note-publishing";
const MAX_ATTACHMENT_BYTES: u64 = 5 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 100;
const MANAGED_PAGES_MESSAGE: &str =
    "Unpublish all managed pages before changing the publishing destination.";
const STORED_SHARED_LINKS_MESSAGE: &str =
    "Stop sharing every shared file in Shared Links before changing the publishing destination.";

// Untagged preserves existing S3 destination and credential records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Destination {
    Filebase(FilebaseDestination),
    S3(S3Destination),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FilebaseProvider {
    Filebase,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FilebaseDestination {
    provider: FilebaseProvider,
    public_base_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct S3Destination {
    storage: S3Config,
    public_base_url: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum PublishingCredentials {
    Filebase { token: String },
    S3(S3Credentials),
}

enum PublishingTransport {
    S3(S3PublicationTransport),
    Filebase(IpfsRpcTransport),
}

impl Destination {
    fn validate(&mut self) -> AppResult<()> {
        let base_url = match self {
            Self::S3(destination) => {
                S3PublicationTransport::validate_destination(&mut destination.storage)?;
                &mut destination.public_base_url
            }
            Self::Filebase(destination) => &mut destination.public_base_url,
        };
        let public = Url::parse(base_url.trim())
            .map_err(|_| "Enter a public HTTPS address for published notes.")?;
        if public.scheme() != "https"
            || public.host().is_none()
            || !public.username().is_empty()
            || public.password().is_some()
            || public.query().is_some()
            || public.fragment().is_some()
        {
            return Err(
                "Enter a public HTTPS URL without credentials, a query, or a fragment.".into(),
            );
        }
        *base_url = public.as_str().trim_end_matches('/').to_owned();
        Ok(())
    }

    fn reserved_url(&self, page_id: Uuid) -> String {
        match self {
            Self::S3(destination) => format!("{}/{page_id}.html", destination.public_base_url),
            Self::Filebase(_) => String::new(),
        }
    }

    pub(crate) fn is_filebase(&self) -> bool {
        matches!(self, Self::Filebase(_))
    }

    pub(crate) fn public_base_url(&self) -> &str {
        match self {
            Self::S3(destination) => &destination.public_base_url,
            Self::Filebase(destination) => &destination.public_base_url,
        }
    }

    /// The S3 transport for this destination, or the reason its
    /// credentials do not belong to it. Sharing builds on this; note
    /// publishing keeps using `transport` for both destination kinds.
    pub(crate) fn s3_transport(
        &self,
        credentials: &PublishingCredentials,
    ) -> AppResult<S3PublicationTransport> {
        match self.transport(credentials)? {
            PublishingTransport::S3(transport) => Ok(transport),
            PublishingTransport::Filebase(_) => {
                Err("Share links need an S3-compatible publishing destination.".into())
            }
        }
    }

    fn transport(&self, credentials: &PublishingCredentials) -> AppResult<PublishingTransport> {
        match (self, credentials) {
            (Self::S3(destination), PublishingCredentials::S3(credentials)) => {
                Ok(PublishingTransport::S3(S3PublicationTransport::new(
                    &destination.storage,
                    credentials,
                )?))
            }
            (Self::Filebase(_), PublishingCredentials::Filebase { token }) => Ok(
                PublishingTransport::Filebase(IpfsRpcTransport::for_filebase_publishing(token)?),
            ),
            _ => Err("Enter credentials for the selected publishing destination.".into()),
        }
    }
}

impl FilebaseDestination {
    fn page_url(&self, name: &str) -> String {
        format!("{}/ipns/{name}/index.html", self.public_base_url)
    }

    fn confirm_key(&self, publication: &Publication, name: &str) -> AppResult<()> {
        if publication.url.is_empty() || publication.url == self.page_url(name) {
            Ok(())
        } else {
            Err("The Filebase token does not have this note’s IPNS key. Check the publishing bucket.".into())
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Publication {
    pub note_id: String,
    #[serde(skip)]
    pub page_id: String,
    pub url: String,
    pub title: String,
    /// Absent when a first upload has no confirmed outcome. The page ID is
    /// retained so retry and removal can address the same object.
    pub published_at: Option<String>,
    #[serde(skip)]
    pub filebase_pins: Vec<String>,
}

impl Publication {
    fn ipns_label(&self) -> AppResult<String> {
        Ok(format!("threestrands-note-{}", self.page_id()?))
    }

    fn page_id(&self) -> AppResult<Uuid> {
        Uuid::parse_str(&self.page_id).map_err(|_| "The saved published page ID is invalid.".into())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishingSettings {
    destination: Option<Destination>,
    publications: Vec<Publication>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishingPreview {
    note: Note,
    destination: Option<Destination>,
    publication: Option<Publication>,
    attachments: Vec<NoteAttachment>,
    max_attachment_bytes: u64,
    max_attachments: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishRequest {
    note_id: String,
    expected_updated_at: String,
    destination: Destination,
    // Fragment produced by the same allowlisted renderer used for Preview.
    body_html: String,
    attachment_ids: Vec<String>,
}

fn keychain(credential_id: &str) -> AppResult<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, credential_id).map_err(|_| {
        "Could not access note publishing credentials in the system credential store.".into()
    })
}

pub(crate) fn read_credentials(credential_id: &str) -> AppResult<PublishingCredentials> {
    let secret = keychain(credential_id)?
        .get_password()
        .map_err(|_| "Save your publishing credentials again in Settings → Notes.")?;
    serde_json::from_str(&secret)
        .map_err(|_| "The stored note publishing credentials are invalid.".into())
}

fn settings(database: &Database) -> AppResult<PublishingSettings> {
    Ok(PublishingSettings {
        destination: database
            .note_publishing_destination()?
            .map(|(destination, _)| destination),
        publications: database.note_publications()?,
    })
}

#[tauri::command]
pub(crate) async fn note_publishing_settings(
    state: State<'_, AppState>,
) -> AppResult<PublishingSettings> {
    let database = state.database.clone();
    run_database_task(move || settings(&database)).await
}

#[tauri::command]
pub(crate) async fn preview_note_publication(
    note_id: String,
    state: State<'_, AppState>,
) -> AppResult<PublishingPreview> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<PublishingPreview> {
        let note = database
            .get_note(&note_id)?
            .filter(|note| !note.trashed)
            .ok_or("This note is no longer available to publish.")?;
        Ok(PublishingPreview {
            note,
            destination: database
                .note_publishing_destination()?
                .map(|(destination, _)| destination),
            publication: database.note_publication(&note_id)?,
            attachments: database.note_attachments_for_publishing(&note_id)?,
            max_attachment_bytes: MAX_ATTACHMENT_BYTES,
            max_attachments: MAX_ATTACHMENTS,
        })
    })
    .await
}

/// Whether saving a destination must discard the stored sharing privacy
/// check: the destination changed, or the credentials written for the
/// same destination differ from the ones already stored. A stored check
/// is tied to its destination and credentials, so either change means
/// the next share checks again instead of trusting the old result.
fn privacy_check_invalidated(
    same_destination: bool,
    previous_secret: Option<&str>,
    new_secret: &str,
) -> bool {
    !same_destination || previous_secret != Some(new_secret)
}

/// Whether a destination save may proceed, stopping stored shared copies
/// first when the destination changes and stopping them was confirmed.
/// Same-destination saves (including credential rotation) are unaffected,
/// and the managed-pages guard refuses before anything is deleted. With
/// `stop_shared_links` set, every stored copy is deleted through the old
/// destination (the caller built `previous_transport` from it and its
/// stored credentials); if any copy cannot be deleted this refuses
/// without touching the destination or its credentials, naming how many
/// copies remain, so saving again retries just those.
async fn prepare_destination_change(
    database: &Database,
    new_destination: &Destination,
    previous: Option<&Destination>,
    previous_transport: Option<&S3PublicationTransport>,
    stop_shared_links: bool,
    now: DateTime<Utc>,
) -> AppResult<()> {
    let same_destination = previous.is_some_and(|stored| stored == new_destination);
    if same_destination {
        return Ok(());
    }
    if !database.note_publications()?.is_empty() {
        return Err(MANAGED_PAGES_MESSAGE.into());
    }
    if database.stored_shared_links()?.is_empty() {
        return Ok(());
    }
    if !stop_shared_links {
        return Err(STORED_SHARED_LINKS_MESSAGE.into());
    }
    if previous.is_none() {
        return Err(
            "The publishing destination is missing, so stored copies can't be deleted from storage."
                .into(),
        );
    }
    let Some(transport) = previous_transport else {
        return Err("Save your publishing credentials again in Settings → Notes.".into());
    };
    let outcome =
        crate::attachment_sharing::stop_all_stored_shared_links(database, transport, now).await?;
    if outcome.failed > 0 {
        let copies = if outcome.failed == 1 {
            "copy"
        } else {
            "copies"
        };
        return Err(AppError::message(format!(
            "{} stored {copies} couldn't be deleted from the old destination, so the publishing destination wasn't changed. Try saving again to delete the remaining {copies}.",
            outcome.failed
        )));
    }
    Ok(())
}

/// Writes the new credentials and destination, discarding the stored
/// sharing privacy check when either changed. Callers have already run
/// `prepare_destination_change`; the guards here recheck under the same
/// lock so a save can never store over managed pages or live shared
/// copies.
fn persist_saved_destination(
    database: &Database,
    destination: &Destination,
    credentials: &PublishingCredentials,
) -> AppResult<PublishingSettings> {
    let previous = database.note_publishing_destination()?;
    let same_destination = previous
        .as_ref()
        .is_some_and(|(stored, _)| stored == destination);
    if !same_destination && !database.note_publications()?.is_empty() {
        return Err(MANAGED_PAGES_MESSAGE.into());
    }
    if !same_destination && database.has_stored_shared_links()? {
        return Err(STORED_SHARED_LINKS_MESSAGE.into());
    }
    let credential_id = match &previous {
        Some((_, id)) if same_destination => id.clone(),
        _ => Uuid::new_v4().to_string(),
    };
    let previous_secret = if same_destination {
        keychain(&credential_id)
            .ok()
            .and_then(|entry| entry.get_password().ok())
    } else {
        None
    };
    let entry = keychain(&credential_id)?;
    let secret = serde_json::to_string(credentials).map_err(AppError::message)?;
    entry
        .set_password(&secret)
        .map_err(|_| "Could not save the publishing access key in the system credential store.")?;
    if !same_destination {
        if let Err(error) = database.store_note_publishing_destination(destination, &credential_id)
        {
            let _ = entry.delete_credential();
            return Err(error.into());
        }
        if let Some((_, old_id)) = previous {
            if let Err(error) =
                keychain(&old_id).and_then(|old| old.delete_credential().map_err(AppError::message))
            {
                log::warn!("Could not remove replaced note publishing credentials: {error}");
            }
        }
    }
    if privacy_check_invalidated(same_destination, previous_secret.as_deref(), &secret) {
        database.clear_shared_link_privacy_check()?;
    }
    settings(database)
}

#[tauri::command]
pub(crate) async fn save_note_publishing_destination(
    mut destination: Destination,
    credentials: PublishingCredentials,
    stop_shared_links: Option<bool>,
    state: State<'_, AppState>,
) -> AppResult<PublishingSettings> {
    let _guard = state.note_publishing_lock.lock().await;
    destination.validate()?;
    destination.transport(&credentials)?;
    let stop_shared_links = stop_shared_links.unwrap_or(false);
    let database = state.database.clone();
    // Loads the stored destination and, only when stopping stored copies
    // may be needed, a transport through it from its stored credentials:
    // a save that never has to delete through the old destination must
    // not fail on unreadable credentials.
    let loaded_database = database.clone();
    let new_destination = destination.clone();
    let (previous, previous_transport) = run_database_task(
        move || -> AppResult<(Option<(Destination, String)>, Option<S3PublicationTransport>)> {
            let previous = loaded_database.note_publishing_destination()?;
            let needs_previous_transport = previous
                .as_ref()
                .is_some_and(|(stored, _)| stored != &new_destination)
                && stop_shared_links
                && loaded_database.note_publications()?.is_empty()
                && loaded_database.has_stored_shared_links()?;
            let previous_transport = match (&previous, needs_previous_transport) {
                (Some((stored, credential_id)), true) => {
                    Some(stored.s3_transport(&read_credentials(credential_id)?)?)
                }
                _ => None,
            };
            Ok((previous, previous_transport))
        },
    )
    .await?;
    prepare_destination_change(
        &database,
        &destination,
        previous.as_ref().map(|(stored, _)| stored),
        previous_transport.as_ref(),
        stop_shared_links,
        Utc::now(),
    )
    .await?;
    run_database_task(move || persist_saved_destination(&database, &destination, &credentials))
        .await
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn note_title(note: &Note) -> &str {
    note.daily_date
        .as_deref()
        .or(note.authored_title.as_deref())
        .unwrap_or(&note.title)
}

fn render_page(database: &Database, title: &str, request: &PublishRequest) -> AppResult<String> {
    if request.body_html.len() as u64 > MAX_OBJECT_BYTES {
        return Err("The published note is too large.".into());
    }
    if request.attachment_ids.len() > MAX_ATTACHMENTS {
        return Err(format!("Choose at most {MAX_ATTACHMENTS} attachments.").into());
    }
    let title = escape_html(title);
    let mut html = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="referrer" content="no-referrer">
<meta name="robots" content="noindex">
<title>{title}</title>
<style>
:root {{ color-scheme: light dark; }}
body {{ max-width: 44rem; margin: 3rem auto; padding: 0 1rem; font: 1rem/1.6 system-ui, sans-serif; overflow-wrap: anywhere; }}
pre {{ overflow: auto; padding: .75rem; background: color-mix(in srgb, CanvasText 8%, Canvas); }}
blockquote {{ border-inline-start: .2rem solid GrayText; padding-inline-start: 1rem; margin-inline: 0; }}
table {{ border-collapse: collapse; }}
td, th {{ border: 1px solid GrayText; padding: .3rem .6rem; }}
</style></head><body><main><h1>{title}</h1>
{}"#,
        request.body_html,
    );
    if !request.attachment_ids.is_empty() {
        html.push_str("<h2>Attachments</h2><ul>");
        let mut seen = HashSet::new();
        let mut bytes_total = 0_u64;
        for id in &request.attachment_ids {
            if !seen.insert(id) || !crate::db::note_attachments::is_attachment_id(id) {
                return Err("The attachment selection is invalid.".into());
            }
            let attachment = database
                .note_attachment(id)?
                .filter(|attachment| attachment.note_id == request.note_id && attachment.available)
                .ok_or("A selected attachment is no longer available on this device.")?;
            bytes_total = bytes_total.saturating_add(attachment.size);
            if bytes_total > MAX_ATTACHMENT_BYTES {
                return Err("Choose attachments totaling no more than 5 MiB.".into());
            }
            let (current, bytes) = database
                .note_attachment_bytes(id)?
                .filter(|(current, bytes)| {
                    current == &attachment && bytes.len() as u64 == attachment.size
                })
                .ok_or("A selected attachment changed. Reopen the preview and select it again.")?;
            let name = escape_html(&current.name);
            // A single HTML object keeps the page and its downloads together
            // through updates, failed uploads, and unpublishing.
            write!(
                html,
                r#"<li><a download="{name}" href="data:application/octet-stream;base64,{}">{name}</a></li>"#,
                STANDARD.encode(bytes),
            ).map_err(AppError::message)?;
        }
        html.push_str("</ul>");
    }
    html.push_str("</main></body></html>");
    if html.len() as u64 > MAX_OBJECT_BYTES {
        return Err("The published page is too large. Try selecting fewer attachments.".into());
    }
    Ok(html)
}

fn prepare_upload(
    database: &Database,
    request: &PublishRequest,
) -> AppResult<(Destination, PublishingTransport, Publication, String, bool)> {
    let (destination, credential_id) = database
        .note_publishing_destination()?
        .ok_or("Choose a publishing destination in Settings → Notes.")?;
    if destination != request.destination {
        return Err("The destination changed. Reopen the publishing preview.".into());
    }
    let note = database
        .get_note(&request.note_id)?
        .filter(|note| !note.trashed && note.updated_at == request.expected_updated_at)
        .ok_or("This note changed. Reopen the publishing preview.")?;
    let title = note_title(&note);
    let html = render_page(database, title, request)?;
    let transport = destination.transport(&read_credentials(&credential_id)?)?;
    let existing = database.note_publication(&request.note_id)?;
    let newly_reserved = existing.is_none();
    let mut publication = match existing {
        Some(publication) => publication,
        None => {
            let page_id = Uuid::new_v4();
            let publication = Publication {
                note_id: request.note_id.clone(),
                page_id: page_id.to_string(),
                url: destination.reserved_url(page_id),
                title: title.to_owned(),
                published_at: None,
                filebase_pins: Vec::new(),
            };
            database.reserve_note_publication(&publication)?;
            publication
        }
    };
    publication.title = title.to_owned();
    Ok((destination, transport, publication, html, newly_reserved))
}

#[tauri::command]
pub(crate) async fn publish_note(
    request: PublishRequest,
    state: State<'_, AppState>,
) -> AppResult<Publication> {
    let _guard = state.note_publishing_lock.lock().await;
    let database = state.database.clone();
    let (destination, transport, mut publication, html, newly_reserved) =
        run_database_task(move || prepare_upload(&database, &request)).await?;
    match (destination, transport) {
        (Destination::Filebase(destination), PublishingTransport::Filebase(transport)) => {
            let result = publish_to_filebase(
                &state.database,
                &destination,
                &transport,
                &mut publication,
                &html,
            )
            .await;
            if let Err(error) = result {
                // A rejected credential before assigning a key leaves a new
                // page empty and lets the user edit or switch destinations.
                if newly_reserved
                    && publication.url.is_empty()
                    && matches!(
                        &error,
                        AppError::Transport(TransportError::Authentication(_))
                    )
                {
                    let database = state.database.clone();
                    run_database_task(move || {
                        database.remove_note_publication(&publication.note_id)
                    })
                    .await?;
                }
                return Err(error);
            }
        }
        (Destination::S3(_), PublishingTransport::S3(transport)) => {
            if let Err(error) = transport
                .publish(publication.page_id()?, html.as_bytes())
                .await
            {
                // A definite rejection of a new page leaves nothing to manage.
                if newly_reserved
                    && matches!(
                        error,
                        TransportError::Authentication(_)
                            | TransportError::Permanent(_)
                            | TransportError::NotFound
                    )
                {
                    let database = state.database.clone();
                    run_database_task(move || {
                        database.remove_note_publication(&publication.note_id)
                    })
                    .await?;
                }
                return Err(error.into());
            }
        }
        _ => return Err("The publishing destination did not match its credentials.".into()),
    }
    publication.published_at = Some(Utc::now().to_rfc3339());
    let database = state.database.clone();
    run_database_task(move || -> AppResult<Publication> {
        database.complete_note_publication(&publication)?;
        Ok(publication)
    })
    .await
}

#[tauri::command]
pub(crate) async fn unpublish_note(note_id: String, state: State<'_, AppState>) -> AppResult<()> {
    let _guard = state.note_publishing_lock.lock().await;
    let database = state.database.clone();
    let prepared = run_database_task(move || -> AppResult<_> {
        let Some(publication) = database.note_publication(&note_id)? else {
            return Ok(None);
        };
        let (destination, credential_id) = database
            .note_publishing_destination()?
            .ok_or("The publishing destination is missing.")?;
        let transport = destination.transport(&read_credentials(&credential_id)?)?;
        Ok(Some((destination, transport, publication)))
    })
    .await?;
    if let Some((destination, transport, mut publication)) = prepared {
        match (destination, transport) {
            (Destination::Filebase(destination), PublishingTransport::Filebase(transport)) => {
                unpublish_from_filebase(
                    &state.database,
                    &destination,
                    &transport,
                    &mut publication,
                )
                .await?;
            }
            (Destination::S3(_), PublishingTransport::S3(transport)) => {
                transport.unpublish(publication.page_id()?).await?;
            }
            _ => return Err("The publishing destination did not match its credentials.".into()),
        }
        let database = state.database.clone();
        run_database_task(move || database.remove_note_publication(&publication.note_id)).await?;
    }
    Ok(())
}

async fn publish_to_filebase(
    database: &Arc<Database>,
    destination: &FilebaseDestination,
    transport: &IpfsRpcTransport,
    publication: &mut Publication,
    html: &str,
) -> AppResult<()> {
    let label = publication.ipns_label()?;
    let name = match transport.find_ipns_key(&label).await? {
        Some(name) => name,
        None if publication.url.is_empty() => transport.create_ipns_key(&label).await?,
        None => {
            return Err(
                "Filebase could not find this note’s IPNS key. Check the publishing bucket.".into(),
            )
        }
    };
    destination.confirm_key(publication, &name)?;
    // Give each note its own root, even when other published notes have
    // identical titles, text and attachments in the same bucket.
    let owned_html = format!("{html}<!-- {label} -->");
    let (cid, car) = note_page_car(owned_html.as_bytes()).await?;
    publication.url = destination.page_url(&name);
    if !publication.filebase_pins.contains(&cid) {
        publication.filebase_pins.push(cid.clone());
    }
    save_filebase_progress(database, publication).await?;

    transport.import_pinned_car(&cid, car).await?;
    transport.point_ipns_key(&label, &name, &cid).await?;

    // A lost response from an earlier attempt can leave extra pins. Keep
    // failed removals in the ledger so a future update or unpublish retries.
    let mut retained = Vec::new();
    for pin in &publication.filebase_pins {
        if pin == &cid || transport.unpin_publication(pin).await.is_err() {
            retained.push(pin.clone());
        }
    }
    publication.filebase_pins = retained;
    save_filebase_progress(database, publication).await
}

async fn save_filebase_progress(
    database: &Arc<Database>,
    publication: &Publication,
) -> AppResult<()> {
    let database = database.clone();
    let publication = publication.clone();
    run_database_task(move || database.store_filebase_publication_progress(&publication)).await
}

async fn unpublish_from_filebase(
    database: &Arc<Database>,
    destination: &FilebaseDestination,
    transport: &IpfsRpcTransport,
    publication: &mut Publication,
) -> AppResult<()> {
    let label = publication.ipns_label()?;
    let Some(name) = transport.find_ipns_key(&label).await? else {
        if publication.filebase_pins.is_empty() {
            // No upload began, or a previous cleanup already removed the key.
            return Ok(());
        }
        return Err(
            "Filebase could not find this note’s IPNS key. Check the publishing bucket.".into(),
        );
    };
    destination.confirm_key(publication, &name)?;
    if !publication.filebase_pins.is_empty() {
        // Move the public name away from the note before removing its pins.
        // The same content-free tombstone can serve every name in a bucket.
        let (cid, car) = note_page_car(b"<!doctype html><meta charset=utf-8><meta name=robots content=noindex><title>Note unpublished</title><h1>Note unpublished</h1>").await?;
        transport.import_pinned_car(&cid, car).await?;
        transport.point_ipns_key(&label, &name, &cid).await?;
        for pin in &publication.filebase_pins {
            transport.unpin_publication(pin).await?;
        }
        publication.filebase_pins.clear();
        save_filebase_progress(database, publication).await?;
    }
    transport.remove_ipns_key(&label).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_s3_config_and_credentials_keep_their_wire_shape() {
        let settings = serde_json::json!({
            "storage": {"endpoint":"https://example.org","region":"auto","bucket":"public-pages","prefix":"notes","pathStyle":true},
            "publicBaseUrl":"https://notes.example.org"
        });
        let credentials =
            serde_json::json!({"accessKeyId":"test-key","secretAccessKey":"test-secret"});
        let destination: Destination = serde_json::from_value(settings.clone()).unwrap();
        let decoded_credentials: PublishingCredentials =
            serde_json::from_value(credentials.clone()).unwrap();
        assert!(matches!(
            destination.transport(&decoded_credentials).unwrap(),
            PublishingTransport::S3(_)
        ));
        assert_eq!(serde_json::to_value(destination).unwrap(), settings);
        assert_eq!(
            serde_json::to_value(decoded_credentials).unwrap(),
            credentials
        );
    }

    #[tokio::test]
    async fn filebase_updates_and_withdraws_one_stable_name_across_failed_requests() {
        use crate::ipfs_transport::fake_server::FakeKuboServer;

        let server = FakeKuboServer::spawn().await;
        server.faults().faults.required_token = Some("publishing-test-token".into());
        let transport = IpfsRpcTransport::new(
            "test",
            &server.base_url(),
            Some("publishing-test-token".into()),
            &[],
        )
        .unwrap();
        let database = Arc::new(Database::open_memory());
        let destination = FilebaseDestination {
            provider: FilebaseProvider::Filebase,
            public_base_url: "https://ipfs.example.org".into(),
        };
        let mut page = Publication {
            note_id: "test-note".into(),
            page_id: Uuid::new_v4().to_string(),
            url: String::new(),
            title: "A shared recipe".into(),
            published_at: None,
            filebase_pins: Vec::new(),
        };
        database.reserve_note_publication(&page).unwrap();
        publish_to_filebase(
            &database,
            &destination,
            &transport,
            &mut page,
            "<h1>First recipe</h1>",
        )
        .await
        .unwrap();
        let url = page.url.clone();
        let name = url.split('/').nth(4).unwrap().to_owned();
        let original = page.filebase_pins[0].clone();
        assert_eq!(
            url,
            format!("https://ipfs.example.org/ipns/{name}/index.html")
        );

        server.faults().faults.fail_ipns_publish = true;
        assert!(publish_to_filebase(
            &database,
            &destination,
            &transport,
            &mut page,
            "<h1>Revised recipe</h1>"
        )
        .await
        .is_err());
        assert_eq!(
            server.faults().ipns_records[&name],
            format!("/ipfs/{original}")
        );
        let mut page = database.note_publication(&page.note_id).unwrap().unwrap();
        assert_eq!(page.filebase_pins.len(), 2);
        assert_eq!(page.url, url);

        server.faults().faults.fail_ipns_publish = false;
        publish_to_filebase(
            &database,
            &destination,
            &transport,
            &mut page,
            "<h1>Revised recipe</h1>",
        )
        .await
        .unwrap();
        assert_eq!(page.url, url);
        assert_eq!(page.filebase_pins.len(), 1);
        assert_eq!(server.faults().ipns_keys.len(), 1);
        assert!(!server.faults().pins.contains_key(&original));
        let updated = page.filebase_pins[0].clone();

        server.faults().faults.empty_missing_pin_list = true;
        server.faults().faults.lose_key_removal_reply = true;
        assert!(
            unpublish_from_filebase(&database, &destination, &transport, &mut page)
                .await
                .is_err()
        );
        let mut page = database.note_publication(&page.note_id).unwrap().unwrap();
        assert!(page.filebase_pins.is_empty());
        unpublish_from_filebase(&database, &destination, &transport, &mut page)
            .await
            .unwrap();
        let state = server.faults();
        assert!(state.ipns_keys.is_empty());
        assert!(!state.pins.contains_key(&updated));
        assert_ne!(state.ipns_records[&name], format!("/ipfs/{updated}"));
        assert_eq!(state.pins.len(), 1); // Only the content-free tombstone.
    }

    #[test]
    fn saving_a_changed_destination_or_credentials_discards_the_privacy_check() {
        // Same destination, identical credentials: the stored check stands.
        assert!(!privacy_check_invalidated(
            true,
            Some("secret-a"),
            "secret-a"
        ));
        // Same destination, rotated credentials: check again.
        assert!(privacy_check_invalidated(
            true,
            Some("secret-a"),
            "secret-b"
        ));
        // Stored credentials unreadable: check again rather than trust.
        assert!(privacy_check_invalidated(true, None, "secret-a"));
        // A new destination always discards the old destination's check.
        assert!(privacy_check_invalidated(false, None, "secret-a"));
        assert!(privacy_check_invalidated(
            false,
            Some("secret-a"),
            "secret-a"
        ));
    }

    fn destination() -> Destination {
        Destination::S3(S3Destination {
            storage: S3Config {
                endpoint: "https://objects.example.com".into(),
                region: "auto".into(),
                bucket: "public-pages".into(),
                prefix: "notes/".into(),
                path_style: true,
                label: None,
            },
            public_base_url: "https://notes.example.org/shared/".into(),
        })
    }

    fn request(note: &Note) -> PublishRequest {
        PublishRequest {
            note_id: note.id.clone(),
            expected_updated_at: note.updated_at.clone(),
            destination: destination(),
            body_html: "<p>Fresh bread</p>".into(),
            attachment_ids: Vec::new(),
        }
    }

    #[test]
    fn publishing_uses_separate_https_addresses_and_refuses_sync_folders() {
        let mut settings = destination();
        settings.validate().unwrap();
        assert!(matches!(&settings, Destination::S3(value) if value.storage.prefix == "notes"));
        assert_eq!(
            settings.reserved_url(Uuid::nil()),
            "https://notes.example.org/shared/00000000-0000-0000-0000-000000000000.html"
        );
        for url in [
            "http://notes.example.org",
            "https://user:secret@notes.example.org",
            "https://notes.example.org/?auth=token",
            "https://notes.example.org/#section",
        ] {
            let mut settings = destination();
            if let Destination::S3(config) = &mut settings {
                config.public_base_url = url.into();
            }
            assert!(settings.validate().is_err(), "{url}");
        }
        for prefix in [
            "",
            "../other",
            "notes/threestrands-sync",
            "threestrands-sync/nested",
        ] {
            let mut settings = destination();
            if let Destination::S3(config) = &mut settings {
                config.storage.prefix = prefix.into();
            }
            assert!(settings.validate().is_err(), "{prefix}");
        }
        let mut settings = destination();
        if let Destination::S3(config) = &mut settings {
            config.storage.endpoint = "http://localhost:12345".into();
        }
        assert!(settings.validate().is_err());
    }

    #[test]
    fn publication_embeds_only_opted_in_files_owned_by_the_note() {
        let database = Database::open_memory();
        let note = database.create_note("Bake & share", "Recipe").unwrap();
        let other = database.create_note("Other", "Other").unwrap();
        let included = database
            .add_note_attachment(&note.id, "mix & stir.txt", "text/plain", b"MIX")
            .unwrap();
        let omitted = database
            .add_note_attachment(&note.id, "private.txt", "text/plain", b"leave out")
            .unwrap();
        let unrelated = database
            .add_note_attachment(&other.id, "unrelated.txt", "text/plain", b"leave out")
            .unwrap();
        let mut request = request(&note);
        assert!(!render_page(&database, &note.title, &request)
            .unwrap()
            .contains("Attachments"));
        request.attachment_ids = vec![included.id.clone()];
        let html = render_page(&database, &note.title, &request).unwrap();
        assert!(html.contains("<h1>Bake &amp; share</h1>"));
        assert!(html.contains("<p>Fresh bread</p>"));
        assert!(html.contains(
            "download=\"mix &amp; stir.txt\" href=\"data:application/octet-stream;base64,TUlY\""
        ));
        assert!(html.contains("default-src 'none'"));
        assert!(!html.contains(&omitted.name));
        for selection in [vec![unrelated.id], vec![included.id.clone(), included.id]] {
            request.attachment_ids = selection;
            assert!(render_page(&database, &note.title, &request).is_err());
        }
    }

    #[test]
    fn attachment_total_is_checked_before_upload_at_the_byte_limit() {
        let database = Database::open_memory();
        let note = database.create_note("Recipes", "Bread").unwrap();
        let mut request = request(&note);
        for (size, allowed) in [
            (MAX_ATTACHMENT_BYTES - 1, true),
            (MAX_ATTACHMENT_BYTES, true),
            (MAX_ATTACHMENT_BYTES + 1, false),
        ] {
            let file = database
                .add_note_attachment(
                    &note.id,
                    "test.txt",
                    "text/plain",
                    &vec![b'a'; size as usize],
                )
                .unwrap();
            request.attachment_ids = vec![file.id];
            assert_eq!(
                render_page(&database, &note.title, &request).is_ok(),
                allowed
            );
        }
    }

    #[test]
    fn preview_revision_and_destination_are_checked_before_accessing_storage() {
        let database = Database::open_memory();
        let note = database.create_note("Recipes", "Bread").unwrap();
        let mut request = request(&note);
        database
            .store_note_publishing_destination(&request.destination, "unused-test-credential")
            .unwrap();
        if let Destination::S3(config) = &mut request.destination {
            config.public_base_url = "https://other.example.org".into();
        }
        assert!(prepare_upload(&database, &request)
            .err()
            .unwrap()
            .to_string()
            .contains("destination changed"));
        request.destination = destination();
        database.trash_note(&note.id).unwrap();
        assert!(prepare_upload(&database, &request)
            .err()
            .unwrap()
            .to_string()
            .contains("note changed"));
        assert!(database.note_publications().unwrap().is_empty());
    }

    #[test]
    fn published_list_and_search_require_a_completed_publication_and_active_note() {
        use crate::models::NoteSearchScope;

        let database = Database::open_memory();
        let note = database.create_note("Recipes", "Bread").unwrap();
        database
            .create_note("Unpublished recipes", "Bread")
            .unwrap();
        let page_id = Uuid::new_v4();
        let mut publication = Publication {
            note_id: note.id.clone(),
            page_id: page_id.to_string(),
            url: destination().reserved_url(page_id),
            title: note.title,
            published_at: None,
            filebase_pins: Vec::new(),
        };
        database.reserve_note_publication(&publication).unwrap();
        let search = || {
            database
                .search_notes_in_scope("bread", 1, NoteSearchScope::Published)
                .unwrap()
        };
        assert!(database.list_published_notes(1).unwrap().is_empty());
        assert!(search().is_empty());

        publication.published_at = Some(Utc::now().to_rfc3339());
        database.complete_note_publication(&publication).unwrap();
        assert_eq!(database.list_published_notes(1).unwrap()[0].id, note.id);
        assert_eq!(search()[0].id, note.id);

        database.trash_note(&note.id).unwrap();
        assert!(database.list_published_notes(1).unwrap().is_empty());
        assert!(search().is_empty());

        database.restore_note(&note.id).unwrap();
        assert_eq!(database.list_published_notes(1).unwrap()[0].id, note.id);
        database.remove_note_publication(&note.id).unwrap();
        assert!(database.list_published_notes(1).unwrap().is_empty());
        assert!(search().is_empty());
    }

    #[test]
    fn public_copy_can_still_be_managed_after_the_source_note_is_deleted() {
        let database = Database::open_memory();
        let note = database.create_note("Recipes", "Bread").unwrap();
        let destination = destination();
        let page_id = Uuid::new_v4();
        let mut publication = Publication {
            note_id: note.id.clone(),
            page_id: page_id.to_string(),
            url: destination.reserved_url(page_id),
            title: note.title,
            published_at: None,
            filebase_pins: Vec::new(),
        };
        database.reserve_note_publication(&publication).unwrap();
        assert!(database.note_publications().unwrap()[0]
            .published_at
            .is_none());
        publication.published_at = Some(Utc::now().to_rfc3339());
        database.complete_note_publication(&publication).unwrap();
        database.trash_note(&note.id).unwrap();
        database.delete_note(&note.id).unwrap();

        let page = database.note_publication(&note.id).unwrap().unwrap();
        assert_eq!(page.url, publication.url);
        assert_eq!(page.published_at, publication.published_at);
        database.remove_note_publication(&note.id).unwrap();
        assert!(database.note_publications().unwrap().is_empty());
    }

    use crate::s3_transport::fake_server::FakeS3Server;

    fn change_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn shared_copy_row(id: Uuid) -> crate::db::shared_links::SharedAttachmentLink {
        crate::db::shared_links::SharedAttachmentLink {
            id: id.to_string(),
            object_key: format!("notes-shared-files/{id}"),
            filename: "report.pdf".to_string(),
            size: 12,
            source_kind: crate::db::shared_links::SOURCE_KIND_MAIL_ATTACHMENT.to_string(),
            source_message_id: Some("m1".to_string()),
            source_attachment_id: Some(format!("a-{id}")),
            source_note_attachment_id: None,
            created_at: "2025-12-31T00:00:00Z".to_string(),
            expires_at: "2026-01-03T00:00:00Z".to_string(),
            deleted_at: None,
        }
    }

    /// An S3 destination on the fake server holding two stored shared
    /// copies, plus the changed destination a save would switch to.
    async fn destination_change_fixture(
    ) -> (FakeS3Server, Database, Destination, Destination, Vec<Uuid>) {
        let server = FakeS3Server::spawn().await;
        let database = Database::open_memory();
        let previous = Destination::S3(S3Destination {
            storage: server.config("notes"),
            public_base_url: "https://notes.example.org".into(),
        });
        database
            .store_note_publishing_destination(&previous, "old-credential-id")
            .unwrap();
        let mut changed = previous.clone();
        if let Destination::S3(config) = &mut changed {
            config.public_base_url = "https://other.example.org".into();
        }
        let ids = vec![Uuid::new_v4(), Uuid::new_v4()];
        for id in &ids {
            database.insert_shared_link(&shared_copy_row(*id)).unwrap();
            server
                .state()
                .objects
                .insert(format!("notes-shared-files/{id}"), b"shared bytes".to_vec());
        }
        (server, database, previous, changed, ids)
    }

    fn old_transport(previous: &Destination) -> S3PublicationTransport {
        match previous {
            Destination::S3(destination) => {
                S3PublicationTransport::for_test(&destination.storage, &FakeS3Server::credentials())
                    .unwrap()
            }
            Destination::Filebase(_) => panic!("fixture destination is S3"),
        }
    }

    #[tokio::test]
    async fn changing_the_destination_without_stopping_refuses_and_keeps_every_copy() {
        let (server, database, previous, changed, ids) = destination_change_fixture().await;
        let transport = old_transport(&previous);

        let error = prepare_destination_change(
            &database,
            &changed,
            Some(&previous),
            Some(&transport),
            false,
            change_now(),
        )
        .await
        .unwrap_err();

        assert_eq!(error.to_string(), STORED_SHARED_LINKS_MESSAGE);
        assert_eq!(server.state().objects.len(), 2);
        for id in &ids {
            assert!(database
                .shared_link(&id.to_string())
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none());
        }
        assert_eq!(
            database.note_publishing_destination().unwrap(),
            Some((previous, "old-credential-id".to_string()))
        );
    }

    #[tokio::test]
    async fn changing_the_destination_with_stopping_deletes_copies_then_saves() {
        let (server, database, previous, changed, ids) = destination_change_fixture().await;
        let transport = old_transport(&previous);

        prepare_destination_change(
            &database,
            &changed,
            Some(&previous),
            Some(&transport),
            true,
            change_now(),
        )
        .await
        .unwrap();

        assert!(server.state().objects.is_empty());
        for id in &ids {
            assert_eq!(
                database
                    .shared_link(&id.to_string())
                    .unwrap()
                    .unwrap()
                    .deleted_at
                    .as_deref(),
                Some("2026-01-01T00:00:00Z")
            );
        }
        // The save that follows a successful prepare stores the new
        // destination; no stored copies remain to block it.
        database
            .store_note_publishing_destination(&changed, "new-credential-id")
            .unwrap();
        assert_eq!(
            database.note_publishing_destination().unwrap(),
            Some((changed, "new-credential-id".to_string()))
        );
    }

    #[tokio::test]
    async fn a_failed_delete_leaves_the_old_destination_and_credentials_in_place() {
        let (server, database, previous, changed, ids) = destination_change_fixture().await;
        server.state().faults.deny_delete = true;
        let transport = old_transport(&previous);

        let error = prepare_destination_change(
            &database,
            &changed,
            Some(&previous),
            Some(&transport),
            true,
            change_now(),
        )
        .await
        .unwrap_err();

        let message = error.to_string();
        assert!(
            message.contains("2 stored copies couldn't be deleted"),
            "{message}"
        );
        assert!(
            message.contains("publishing destination wasn't changed"),
            "{message}"
        );
        assert!(
            !message.contains(crate::s3_transport::fake_server::SECRET_KEY),
            "secret leaked: {message}"
        );
        assert_eq!(server.state().objects.len(), 2);
        for id in &ids {
            assert!(database
                .shared_link(&id.to_string())
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none());
        }
        assert_eq!(
            database.note_publishing_destination().unwrap(),
            Some((previous, "old-credential-id".to_string()))
        );
    }

    #[tokio::test]
    async fn a_same_destination_save_is_unaffected_by_stored_copies() {
        let (server, database, previous, _changed, ids) = destination_change_fixture().await;
        let transport = old_transport(&previous);

        for stop_shared_links in [false, true] {
            prepare_destination_change(
                &database,
                &previous,
                Some(&previous),
                Some(&transport),
                stop_shared_links,
                change_now(),
            )
            .await
            .unwrap();
        }

        assert_eq!(server.state().objects.len(), 2);
        for id in &ids {
            assert!(database
                .shared_link(&id.to_string())
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none());
        }
    }

    #[tokio::test]
    async fn managed_pages_still_refuse_before_any_copy_is_stopped() {
        let (server, database, previous, changed, ids) = destination_change_fixture().await;
        let page_id = Uuid::new_v4();
        database
            .reserve_note_publication(&Publication {
                note_id: "test-note".into(),
                page_id: page_id.to_string(),
                url: previous.reserved_url(page_id),
                title: "Notes".into(),
                published_at: None,
                filebase_pins: Vec::new(),
            })
            .unwrap();
        let transport = old_transport(&previous);

        let error = prepare_destination_change(
            &database,
            &changed,
            Some(&previous),
            Some(&transport),
            true,
            change_now(),
        )
        .await
        .unwrap_err();

        assert_eq!(error.to_string(), MANAGED_PAGES_MESSAGE);
        assert_eq!(server.state().objects.len(), 2);
        for id in &ids {
            assert!(database
                .shared_link(&id.to_string())
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none());
        }
        assert_eq!(
            database.note_publishing_destination().unwrap(),
            Some((previous, "old-credential-id".to_string()))
        );
    }
}
