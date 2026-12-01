//! Attachments, remote images, file previews, and the Files list.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager, State};

use crate::{attachment_security, calendar, file_preview, image_format, image_proxy, mime, models};
use crate::{run_database_task, AppError, AppResult, AppState};

/// Fetches a remote image referenced by message HTML and returns it as a
/// `data:` URI, so the message iframe never contacts the sender's (or a
/// spoofed) host directly. See `image_proxy` for the validation this does.
#[tauri::command]
pub(crate) async fn fetch_remote_image(
    url: String,
    state: State<'_, AppState>,
) -> AppResult<String> {
    image_proxy::fetch(&url, &state.image_cache)
        .await
        .map_err(AppError::from)
}

pub(super) async fn load_attachment(
    message_id: &str,
    attachment_id: &str,
    state: &AppState,
) -> AppResult<(String, String, Vec<u8>)> {
    let database = state.database.clone();
    let stored_message_id = message_id.to_string();
    let stored_attachment_id = attachment_id.to_string();
    let (account_id, attachment, payload_bytes, cached_provider_id) =
        run_database_task(move || {
            let (account_id, message) = database.attachment_message(&stored_message_id)?;
            let reference = mime::attachment_part_reference(&message, &stored_attachment_id)?;
            let attachment = mime::normalize(&message)?
                .attachments
                .into_iter()
                .find(|attachment| attachment.id == reference)
                .ok_or("Attachment not found")?;
            let bytes = mime::attachment_bytes_from_payload(&message, &reference)?;
            let provider_id = mime::provider_attachment_id_from_payload(&message, &reference)?;
            Ok::<_, String>((account_id, attachment, bytes, provider_id))
        })
        .await?;
    let bytes = match payload_bytes {
        Some(bytes) => bytes,
        None => {
            let provider = state.correspondence.provider_for(&account_id).await?;
            // The attachment ID is the stable part reference; the provider ID
            // comes from the cached payload. Builds before MimeBody's Gmail
            // camelCase mapping was fixed cached payloads without one, so
            // refresh such a message on demand.
            let provider_id = match cached_provider_id {
                Some(provider_id) => provider_id,
                None => {
                    let fresh = provider
                        .fetch_message(message_id)
                        .await
                        .map_err(|error| error.to_string())?;
                    mime::provider_attachment_id_from_payload(&fresh, &attachment.id)?
                        .ok_or("Attachment data is unavailable")?
                }
            };
            provider
                .attachment_bytes(message_id, &provider_id)
                .await
                .map_err(|error| error.to_string())?
        }
    };
    let filename = attachment_security::normalize_filename(&attachment.filename);
    Ok((filename, attachment.mime_type, bytes))
}

#[tauri::command]
pub(crate) async fn fetch_attachment_image(
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<String> {
    use base64::Engine;

    let (_, mime_type, bytes) = load_attachment(&message_id, &attachment_id, &state).await?;
    let mime_type = mime_type.to_ascii_lowercase();
    if !image_format::is_supported_raster_mime(&mime_type) {
        return Err("Embedded attachment is not a supported image".into());
    }
    image_format::validate_raster(&bytes)?;
    Ok(format!(
        "data:{mime_type};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// A tiny PNG for an attachment chip. On platforms without an OS thumbnail
/// service, the already validated raster is returned for browser downsampling.
#[tauri::command]
pub(crate) async fn fetch_attachment_thumbnail(
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<models::AttachmentThumbnail> {
    use base64::Engine;
    // Limits both full-image buffers and the OS thumbnail jobs, across messages.
    static SLOTS: tokio::sync::Semaphore =
        tokio::sync::Semaphore::const_new(image_format::MAX_CONCURRENT_ATTACHMENT_THUMBNAILS);
    let _slot = SLOTS
        .acquire()
        .await
        .map_err(|_| "Thumbnail service unavailable")?;
    let (filename, mime_type, bytes) = load_attachment(&message_id, &attachment_id, &state).await?;
    let mime_type = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !image_format::is_supported_raster_mime(&mime_type) {
        return Err("Attachment is not a supported image".into());
    }
    image_format::validate_raster(&bytes)?;
    if file_preview::HAS_BACKEND {
        // An unavailable OS provider leaves the file-kind icon in place; never
        // send an oversized original to a supported thumbnail backend's reader.
        let data_uri =
            file_preview::thumbnail_data_uri(&state.file_previews, &filename, &bytes).await?;
        return Ok(models::AttachmentThumbnail {
            data_uri,
            needs_resize: false,
        });
    }
    Ok(models::AttachmentThumbnail {
        data_uri: Some(format!(
            "data:{mime_type};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )),
        needs_resize: true,
    })
}

/// A picture of the attachment for Files, or `None` when it has none. A
/// preview is optional, so a file the platform cannot draw is not an error.
#[tauri::command]
pub(crate) async fn file_preview(
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<Option<String>> {
    if !file_preview::HAS_BACKEND {
        return Ok(None);
    }
    let (filename, _, bytes) = load_attachment(&message_id, &attachment_id, &state).await?;
    file_preview::preview_data_uri(&state.file_previews, &filename, &bytes)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn preview_calendar_attachment(
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<calendar::CalendarPreview> {
    let (filename, mime_type, bytes) = load_attachment(&message_id, &attachment_id, &state).await?;
    let is_calendar = mime_type
        .split(';')
        .next()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/calendar"))
        || filename.to_ascii_lowercase().ends_with(".ics");
    if !is_calendar {
        return Err("Attachment is not a calendar invitation".into());
    }
    calendar::parse(&bytes).map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn open_attachment(
    message_id: String,
    attachment_id: String,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let (filename, _, bytes) = load_attachment(&message_id, &attachment_id, &state).await?;
    if let Some(description) = attachment_security::opening_confirmation(&filename, &bytes) {
        let confirmed = rfd::AsyncMessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Open potentially unsafe attachment?")
            .set_description(description)
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                "Cancel".into(),
                "Open anyway".into(),
            ))
            .set_parent(&window)
            .show()
            .await;
        if !attachment_security::confirmation_allows_open(&confirmed) {
            return Ok(());
        }
    }
    let path = state
        .attachment_reader
        .write(&filename, &bytes)
        .map_err(|error| format!("Unable to prepare attachment: {error}"))?;
    open::that(path)
        .map_err(|error| AppError::message(format!("Unable to open attachment: {error}")))
}

fn quarantine_or_remove(path: &Path) -> AppResult<()> {
    if let Err(error) = attachment_security::quarantine(path) {
        return match std::fs::remove_file(path) {
            Ok(()) => Err(AppError::message(format!(
                "Unable to save attachment safely because quarantine metadata could not be applied: {error}"
            ))),
            Err(remove_error) => Err(AppError::message(format!(
                "Quarantine metadata could not be applied to the saved attachment ({error}), and the unsafe copy could not be removed ({remove_error})"
            ))),
        };
    }
    Ok(())
}

fn write_and_quarantine_file(path: &Path, bytes: &[u8]) -> AppResult<()> {
    std::fs::write(path, bytes).map_err(|error| format!("Unable to save attachment: {error}"))?;
    quarantine_or_remove(path)
}

fn unique_candidate_name(filename: &str, attempt: usize) -> String {
    if attempt == 0 {
        return filename.to_string();
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("attachment");
    match path.extension().and_then(|value| value.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stem} ({attempt}).{ext}"),
        _ => format!("{stem} ({attempt})"),
    }
}

fn write_unique_file_in_directory(dir: &Path, filename: &str, bytes: &[u8]) -> AppResult<PathBuf> {
    for attempt in 0..10_000 {
        let candidate = dir.join(unique_candidate_name(filename, attempt));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&candidate);
                    return Err(AppError::message(format!(
                        "Unable to save attachment: {error}"
                    )));
                }
                drop(file);
                quarantine_or_remove(&candidate)?;
                return Ok(candidate);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(AppError::message(format!(
                    "Unable to save attachment: {error}"
                )));
            }
        }
    }
    Err(AppError::message(
        "Unable to save attachment: too many files with the same name in the downloads folder",
    ))
}

pub(crate) fn resolve_download_target(
    custom_dir: Option<&str>,
    os_download_dir: Option<PathBuf>,
    prompt_each_time: bool,
) -> AppResult<Option<PathBuf>> {
    if let Some(raw) = custom_dir.map(str::trim).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(raw);
        if path.is_dir() {
            return Ok(Some(path));
        }
        if !prompt_each_time {
            return Err(AppError::message(
                "The configured downloads folder does not exist. Choose another folder in Settings → Downloads.",
            ));
        }
    }

    let fallback = os_download_dir.filter(|path| path.is_dir());
    if !prompt_each_time && fallback.is_none() {
        return Err(AppError::message(
            "Could not locate your Downloads folder. Choose a folder in Settings → Downloads.",
        ));
    }
    Ok(fallback)
}

pub(crate) async fn save_bytes_with_download_settings(
    app: &AppHandle,
    state: &AppState,
    filename: &str,
    bytes: Vec<u8>,
) -> AppResult<()> {
    let database = state.database.clone();
    let (custom_dir, prompt_each_time) = run_database_task(move || {
        Ok::<_, crate::db::DatabaseError>((
            database.download_directory()?,
            database.download_prompt_each_time()?,
        ))
    })
    .await?;
    let os_download_dir = app.path().download_dir().ok();
    let target_dir =
        resolve_download_target(custom_dir.as_deref(), os_download_dir, prompt_each_time)?;
    let safe_name = attachment_security::normalize_filename(filename);

    if prompt_each_time {
        let mut dialog = rfd::AsyncFileDialog::new().set_file_name(&safe_name);
        if let Some(dir) = target_dir {
            dialog = dialog.set_directory(dir);
        }
        let Some(destination) = dialog.save_file().await else {
            return Ok(());
        };
        write_and_quarantine_file(destination.path(), &bytes)
    } else {
        let dir = target_dir.ok_or_else(|| {
            AppError::message(
                "Could not locate your Downloads folder. Choose a folder in Settings → Downloads.",
            )
        })?;
        tokio::task::spawn_blocking(move || {
            write_unique_file_in_directory(&dir, &safe_name, &bytes)
        })
        .await
        .map_err(|error| error.to_string())??;
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn save_attachment(
    message_id: String,
    attachment_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let (filename, _, bytes) = load_attachment(&message_id, &attachment_id, &state).await?;
    save_bytes_with_download_settings(&app, &state, &filename, bytes).await
}

#[tauri::command]
pub(crate) async fn list_files(
    query: models::FileQuery,
    state: State<'_, AppState>,
) -> AppResult<models::FilePage> {
    let database = state.database.clone();
    run_database_task(move || database.list_files(&query)).await
}

#[tauri::command]
pub(crate) async fn file_stars(
    message_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<(String, String)>> {
    let database = state.database.clone();
    run_database_task(move || database.file_stars(&message_ids)).await
}

#[tauri::command]
pub(crate) async fn set_file_star(
    account_id: Option<String>,
    message_id: String,
    attachment_id: String,
    starred: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || {
        // Surfaces that show one message's attachments name no account; the message's own thread decides.
        let account_id = match account_id {
            Some(account_id) => account_id,
            None => database.message_account(&message_id)?,
        };
        database.set_file_star(&account_id, &message_id, &attachment_id, starred)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{resolve_download_target, write_unique_file_in_directory};
    use crate::db::Database;
    use crate::test_util::TempDir;

    #[test]
    fn resolve_download_target_prefers_existing_custom_directory() {
        let custom = TempDir::new();
        let os_dir = TempDir::new();

        let resolved = resolve_download_target(
            Some(custom.path().to_str().unwrap()),
            Some(os_dir.path().to_path_buf()),
            true,
        )
        .unwrap();
        assert_eq!(resolved.as_deref(), Some(custom.path()));
    }

    #[test]
    fn resolve_download_target_handles_missing_custom_directory() {
        let os_dir = TempDir::new();
        let missing = os_dir.path().join("does-not-exist");

        // When prompting, fall back to the OS Downloads folder.
        let prompt_fallback = resolve_download_target(
            Some(missing.to_str().unwrap()),
            Some(os_dir.path().to_path_buf()),
            true,
        )
        .unwrap();
        assert_eq!(prompt_fallback.as_deref(), Some(os_dir.path()));

        // When saving directly without prompting, surface a clear error instead of saving elsewhere.
        let direct_err = resolve_download_target(
            Some(missing.to_str().unwrap()),
            Some(os_dir.path().to_path_buf()),
            false,
        )
        .unwrap_err();
        assert!(direct_err.to_string().contains("Settings → Downloads"));
    }

    #[test]
    fn resolve_download_target_requires_directory_when_direct_saving() {
        let err = resolve_download_target(None, None, false).unwrap_err();
        assert!(err.to_string().contains("Downloads folder"));

        assert_eq!(resolve_download_target(None, None, true).unwrap(), None);
    }

    #[test]
    fn write_unique_file_in_directory_avoids_overwriting_existing_files() {
        let dir = TempDir::new();
        let first = write_unique_file_in_directory(dir.path(), "report.pdf", b"one").unwrap();
        let second = write_unique_file_in_directory(dir.path(), "report.pdf", b"two").unwrap();
        let third = write_unique_file_in_directory(dir.path(), "report.pdf", b"three").unwrap();

        assert_eq!(first.file_name().unwrap(), "report.pdf");
        assert_eq!(second.file_name().unwrap(), "report (1).pdf");
        assert_eq!(third.file_name().unwrap(), "report (2).pdf");
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        assert_eq!(std::fs::read(&third).unwrap(), b"three");

        let no_ext_first = write_unique_file_in_directory(dir.path(), "notes", b"a").unwrap();
        let no_ext_second = write_unique_file_in_directory(dir.path(), "notes", b"b").unwrap();
        assert_eq!(no_ext_first.file_name().unwrap(), "notes");
        assert_eq!(no_ext_second.file_name().unwrap(), "notes (1)");
    }

    #[test]
    fn database_persists_download_directory_and_prompt_setting() {
        let dir = TempDir::new();
        let db = Database::open(&dir.path().join("mail.db")).unwrap();

        assert_eq!(db.download_directory().unwrap(), None);
        assert!(db.download_prompt_each_time().unwrap());

        db.set_download_directory(Some(" /Users/alice/Documents/Attachments "))
            .unwrap();
        assert_eq!(
            db.download_directory().unwrap().as_deref(),
            Some("/Users/alice/Documents/Attachments")
        );

        db.set_download_prompt_each_time(false).unwrap();
        assert!(!db.download_prompt_each_time().unwrap());

        db.set_download_directory(None).unwrap();
        assert_eq!(db.download_directory().unwrap(), None);

        db.set_download_prompt_each_time(true).unwrap();
        assert!(db.download_prompt_each_time().unwrap());
    }
}
