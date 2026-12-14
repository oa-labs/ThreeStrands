//! Explicitly publish a rendered snapshot to a user-owned publishing destination.
//! Publishing and its credentials are device-local, independent of note sync.

use std::collections::HashSet;
use std::fmt::Write as _;

use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::State;
use threestrands_sync_transport::TransportError;
use url::Url;
use uuid::Uuid;

use crate::db::Database;
use crate::models::{Note, NoteAttachment};
use crate::s3_transport::{S3Config, S3Credentials, S3PublicationTransport};
use crate::transport_limits::MAX_OBJECT_BYTES;
use crate::{run_database_task, AppError, AppResult, AppState};

const KEYCHAIN_SERVICE: &str = "app.threestrands.note-publishing";
const MAX_ATTACHMENT_BYTES: u64 = 5 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 100;

/// The wire shape stored for S3 destinations before this was the only
/// destination kind, kept byte-compatible so existing records still parse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Destination {
    storage: S3Config,
    public_base_url: String,
}

/// S3 credentials serialize directly as the stored credential record, as
/// they did inside the former untagged enum.
pub(crate) type PublishingCredentials = S3Credentials;

impl Destination {
    fn validate(&mut self) -> AppResult<()> {
        S3PublicationTransport::validate_destination(&mut self.storage)?;
        let public = Url::parse(self.public_base_url.trim())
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
        self.public_base_url = public.as_str().trim_end_matches('/').to_owned();
        Ok(())
    }

    fn reserved_url(&self, page_id: Uuid) -> String {
        format!("{}/{page_id}.html", self.public_base_url)
    }

    pub(crate) fn public_base_url(&self) -> &str {
        &self.public_base_url
    }

    pub(crate) fn transport(
        &self,
        credentials: &PublishingCredentials,
    ) -> AppResult<S3PublicationTransport> {
        Ok(S3PublicationTransport::new(&self.storage, credentials)?)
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
}

impl Publication {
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

#[tauri::command]
pub(crate) async fn save_note_publishing_destination(
    mut destination: Destination,
    credentials: PublishingCredentials,
    state: State<'_, AppState>,
) -> AppResult<PublishingSettings> {
    let _guard = state.note_publishing_lock.lock().await;
    destination.validate()?;
    destination.transport(&credentials)?;
    let database = state.database.clone();
    run_database_task(move || {
        let previous = database.note_publishing_destination()?;
        let same_destination = previous
            .as_ref()
            .is_some_and(|(stored, _)| stored == &destination);
        if !same_destination && !database.note_publications()?.is_empty() {
            return Err(
                "Unpublish all managed pages before changing the publishing destination.".into(),
            );
        }
        if !same_destination && database.has_stored_shared_links()? {
            return Err(
                "Stop sharing every shared file in Shared Links before changing the publishing destination."
                    .into(),
            );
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
        let secret = serde_json::to_string(&credentials).map_err(AppError::message)?;
        entry.set_password(&secret).map_err(|_| {
            "Could not save the publishing access key in the system credential store."
        })?;
        if !same_destination {
            if let Err(error) =
                database.store_note_publishing_destination(&destination, &credential_id)
            {
                let _ = entry.delete_credential();
                return Err(error.into());
            }
            if let Some((_, old_id)) = previous {
                if let Err(error) = keychain(&old_id)
                    .and_then(|old| old.delete_credential().map_err(AppError::message))
                {
                    log::warn!("Could not remove replaced note publishing credentials: {error}");
                }
            }
        }
        if privacy_check_invalidated(same_destination, previous_secret.as_deref(), &secret) {
            database.clear_shared_link_privacy_check()?;
        }
        settings(&database)
    })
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
) -> AppResult<(
    Destination,
    S3PublicationTransport,
    Publication,
    String,
    bool,
)> {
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
    let (_destination, transport, mut publication, html, newly_reserved) =
        run_database_task(move || prepare_upload(&database, &request)).await?;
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
            run_database_task(move || database.remove_note_publication(&publication.note_id))
                .await?;
        }
        return Err(error.into());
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
    if let Some((_destination, transport, publication)) = prepared {
        transport.unpublish(publication.page_id()?).await?;
        let database = state.database.clone();
        run_database_task(move || database.remove_note_publication(&publication.note_id)).await?;
    }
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
        // Building the transport proves the decoded pair belongs together.
        destination.transport(&decoded_credentials).unwrap();
        assert_eq!(serde_json::to_value(destination).unwrap(), settings);
        assert_eq!(
            serde_json::to_value(decoded_credentials).unwrap(),
            credentials
        );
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
        Destination {
            storage: S3Config {
                endpoint: "https://objects.example.com".into(),
                region: "auto".into(),
                bucket: "public-pages".into(),
                prefix: "notes/".into(),
                path_style: true,
                label: None,
            },
            public_base_url: "https://notes.example.org/shared/".into(),
        }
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
        assert_eq!(settings.storage.prefix, "notes");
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
            settings.public_base_url = url.into();
            assert!(settings.validate().is_err(), "{url}");
        }
        for prefix in [
            "",
            "../other",
            "notes/threestrands-sync",
            "threestrands-sync/nested",
        ] {
            let mut settings = destination();
            settings.storage.prefix = prefix.into();
            assert!(settings.validate().is_err(), "{prefix}");
        }
        let mut settings = destination();
        settings.storage.endpoint = "http://localhost:12345".into();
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
        request.destination.public_base_url = "https://other.example.org".into();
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
}
