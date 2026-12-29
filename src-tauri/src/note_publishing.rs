//! Tauri command wrappers around [`threestrands_core::note_publishing`].

use chrono::Utc;
use tauri::State;
use threestrands_core::s3_transport::S3PublicationTransport;
use threestrands_sync_transport::TransportError;

pub use threestrands_core::note_publishing::*;

use crate::{run_database_task, AppResult, AppState};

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
                    Some(stored.transport(&read_credentials(credential_id)?)?)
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
