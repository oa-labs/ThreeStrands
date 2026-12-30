//! Settings transfer, split inboxes, sender rules, signatures, snippets, and retention.

use crate::models::{
    CreateSnippetRequest, CreateSplitInboxRequest, Snippet, SplitInbox, UpdateSnippetRequest,
    UpdateSplitInboxRequest,
};
use tauri::{AppHandle, Manager, State};

use crate::{
    kick_replicated_sync, record_local_entity_write_with, run_database_task, AppError, AppResult,
    AppState,
};
use crate::{models, signatures, transfer};

#[tauri::command]
pub(crate) async fn export_settings(
    preferences: transfer::TransferPreferences,
    password: String,
    state: State<'_, AppState>,
) -> AppResult<Option<String>> {
    let database = state.database.clone();
    let encoded =
        run_database_task(move || transfer::build_export(&database, preferences, &password))
            .await?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Export ThreeStrands settings")
        .add_filter("ThreeStrands settings", &[transfer::EXTENSION])
        .set_file_name("settings.threestrands-settings")
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    let written = tokio::task::spawn_blocking(move || transfer::write_export_file(&path, &encoded))
        .await
        .map_err(|error| AppError::message(format!("Could not write the export: {error}")))?;
    written.map(Some).map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn preview_settings_import(
    password: String,
    state: State<'_, AppState>,
) -> AppResult<Option<transfer::ImportPreview>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Import ThreeStrands settings")
        .add_filter("ThreeStrands settings", &[transfer::EXTENSION])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let database = state.database.clone();
    let staged = state.staged_import.clone();
    let path = file.path().to_path_buf();
    run_database_task(move || transfer::preview_import_path(&database, &staged, &path, &password))
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn apply_settings_import(
    not_here: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<transfer::ImportResult> {
    let database = state.database.clone();
    let staged = state.staged_import.clone();
    run_database_task(move || transfer::apply_staged_import(&database, &staged, &not_here))
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn cancel_settings_import(state: State<'_, AppState>) -> AppResult<()> {
    let staged = state.staged_import.clone();
    run_database_task(move || transfer::cancel_staged_import(&staged))
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn list_split_inboxes(state: State<'_, AppState>) -> AppResult<Vec<SplitInbox>> {
    let database = state.database.clone();
    run_database_task(move || database.list_local_split_inboxes()).await
}

#[tauri::command]
pub(crate) async fn create_split_inbox(
    request: CreateSplitInboxRequest,
    state: State<'_, AppState>,
) -> AppResult<SplitInbox> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<SplitInbox> {
        let item = database.create_split_inbox(
            &request.name,
            &request.match_kind,
            &request.match_value,
            &request.account_id,
        )?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::SplitInbox,
            &item.id,
            &item,
            None,
        )?;
        Ok(item)
    })
    .await
}

#[tauri::command]
pub(crate) async fn update_split_inbox(
    request: UpdateSplitInboxRequest,
    state: State<'_, AppState>,
) -> AppResult<SplitInbox> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<SplitInbox> {
        let item = database.update_split_inbox(&request.id, &request.name)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::SplitInbox,
            &item.id,
            &item,
            Some(std::collections::BTreeSet::from(["name".to_string()])),
        )?;
        Ok(database.local_split_inbox(&item.id)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn relink_split_inbox_label(
    id: String,
    label_id: String,
    state: State<'_, AppState>,
) -> AppResult<SplitInbox> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<SplitInbox> {
        let (item, changed_shared_rule) = database.relink_split_inbox_label(&id, &label_id)?;
        if changed_shared_rule {
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::SplitInbox,
                &item.id,
                &item,
                Some(std::collections::BTreeSet::from(["matchValue".to_string()])),
            )?;
        }
        Ok(item)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_split_inbox(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        database.delete_split_inbox(&id)?;
        database.record_local_entity_deletion(
            threestrands_sync_protocol::EntityType::SplitInbox,
            &id,
        )?;
        Ok(())
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn reorder_split_inboxes(
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.reorder_split_inboxes(&ids)?;
        for item in database.list_split_inboxes()? {
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::SplitInbox,
                &item.id,
                &item,
                Some(std::collections::BTreeSet::from(["sortOrder".to_string()])),
            )?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_sender_rules(
    state: State<'_, AppState>,
) -> AppResult<Vec<models::SenderRule>> {
    let database = state.database.clone();
    run_database_task(move || database.list_sender_rules()).await
}

/// Mutes a sender in one account and archives the listed Inbox
/// conversations from them; sync delivers both to the provider.
#[tauri::command]
pub(crate) async fn mute_sender(
    account_id: String,
    match_kind: String,
    match_value: String,
    archive_thread_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<models::MuteResult> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<models::MuteResult> {
        let result =
            database.mute_sender(&account_id, &match_kind, &match_value, &archive_thread_ids)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::SenderRule,
            &result.rule.id,
            &result.rule.sync_payload(),
            None,
        )?;
        Ok(result)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_sender_rule(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        database.delete_sender_rule(&id)?;
        database.record_local_entity_deletion(
            threestrands_sync_protocol::EntityType::SenderRule,
            &id,
        )?;
        Ok(())
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn signature_library(
    state: State<'_, AppState>,
) -> AppResult<signatures::SignatureLibrary> {
    let database = state.database.clone();
    run_database_task(move || database.signature_library()).await
}

#[tauri::command]
pub(crate) async fn save_signature(
    signature: signatures::Signature,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.store_signature(&signature)).await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn delete_signature(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.delete_signature(&id)).await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn save_signature_defaults(
    mut defaults: signatures::SignatureDefaults,
    state: State<'_, AppState>,
) -> AppResult<()> {
    defaults.id = signatures::SignatureDefaults::key(&defaults.account, &defaults.address);
    let database = state.database.clone();
    run_database_task(move || database.store_signature_defaults(&defaults)).await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn delete_signature_defaults(
    account: String,
    address: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let key = signatures::SignatureDefaults::key(&account, &address);
    run_database_task(move || database.delete_signature_defaults(&key)).await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_snippets(state: State<'_, AppState>) -> AppResult<Vec<Snippet>> {
    let database = state.database.clone();
    run_database_task(move || database.list_snippets()).await
}

#[tauri::command]
pub(crate) async fn create_snippet(
    request: CreateSnippetRequest,
    state: State<'_, AppState>,
) -> AppResult<Snippet> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<Snippet> {
        let item = database.create_snippet(&request.name, &request.body)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::Snippet,
            &item.id,
            &item,
            None,
        )?;
        Ok(item)
    })
    .await
}

#[tauri::command]
pub(crate) async fn update_snippet(
    request: UpdateSnippetRequest,
    state: State<'_, AppState>,
) -> AppResult<Snippet> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<Snippet> {
        let item = database.update_snippet(&request.id, &request.name, &request.body)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::Snippet,
            &item.id,
            &item,
            Some(std::collections::BTreeSet::from([
                "name".to_string(),
                "body".to_string(),
            ])),
        )?;
        Ok(item)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_snippet(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        database.delete_snippet(&id)?;
        database
            .record_local_entity_deletion(threestrands_sync_protocol::EntityType::Snippet, &id)?;
        Ok(())
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn get_retention_days(state: State<'_, AppState>) -> AppResult<Option<i64>> {
    let database = state.database.clone();
    run_database_task(move || database.retention_days()).await
}

/// Mirrors the webview's Reading & Triage choice for snooze returns, which the
/// native snooze loop applies even when no window is open.
#[tauri::command]
pub(crate) async fn set_snooze_returns_unread(
    value: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.set_snooze_returns_unread(value)).await?;
    Ok(())
}

/// The Verify Sender Signatures choice (`known`, `all`, or `manual`).
/// Kept on this device only: unlike retention, the setter records
/// nothing for replicated sync, and settings transfer never carries it.
#[tauri::command]
pub(crate) async fn get_signature_verification(state: State<'_, AppState>) -> AppResult<String> {
    let database = state.database.clone();
    let setting = run_database_task(move || database.signature_verification()).await?;
    Ok(setting.as_str().to_string())
}

#[tauri::command]
pub(crate) async fn set_signature_verification(
    value: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let setting = crate::db::SignatureVerification::parse(&value)?;
    let database = state.database.clone();
    run_database_task(move || database.set_signature_verification(setting)).await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_retention_days(
    days: Option<i64>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.set_retention_days(days)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::Retention,
            "mail",
            &serde_json::json!({"days":days}),
            None,
        )
    })
    .await
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DownloadSettings {
    pub custom_directory: Option<String>,
    pub effective_directory: Option<String>,
    pub prompt_each_time: bool,
}

fn assemble_download_settings(
    custom_directory: Option<String>,
    prompt_each_time: bool,
    os_download_dir: Option<String>,
) -> DownloadSettings {
    let effective_directory = custom_directory.clone().or(os_download_dir);
    DownloadSettings {
        custom_directory,
        effective_directory,
        prompt_each_time,
    }
}

fn os_download_dir(app: &AppHandle) -> Option<String> {
    app.path()
        .download_dir()
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

async fn read_download_settings(
    database: std::sync::Arc<crate::db::Database>,
    os_download_dir: Option<String>,
) -> AppResult<DownloadSettings> {
    run_database_task(move || {
        Ok::<_, crate::db::DatabaseError>(assemble_download_settings(
            database.download_directory()?,
            database.download_prompt_each_time()?,
            os_download_dir,
        ))
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_download_settings(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<DownloadSettings> {
    read_download_settings(state.database.clone(), os_download_dir(&app)).await
}

#[tauri::command]
pub(crate) async fn choose_download_directory(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<DownloadSettings> {
    let os_dir = os_download_dir(&app);
    let current = read_download_settings(state.database.clone(), os_dir.clone()).await?;
    let mut dialog = rfd::AsyncFileDialog::new().set_title("Choose Downloads Folder");
    if let Some(dir) = current
        .effective_directory
        .as_deref()
        .map(std::path::Path::new)
        .filter(|path| path.is_dir())
    {
        dialog = dialog.set_directory(dir);
    }
    if let Some(folder) = dialog.pick_folder().await {
        let chosen = folder.path().to_string_lossy().into_owned();
        let database = state.database.clone();
        let os_dir = os_dir.clone();
        return run_database_task(move || -> AppResult<DownloadSettings> {
            database.set_download_directory(Some(&chosen))?;
            Ok(assemble_download_settings(
                database.download_directory()?,
                database.download_prompt_each_time()?,
                os_dir,
            ))
        })
        .await;
    }
    read_download_settings(state.database.clone(), os_dir).await
}

#[tauri::command]
pub(crate) async fn reset_download_directory(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<DownloadSettings> {
    let database = state.database.clone();
    let os_dir = os_download_dir(&app);
    run_database_task(move || -> AppResult<DownloadSettings> {
        database.set_download_directory(None)?;
        Ok(assemble_download_settings(
            database.download_directory()?,
            database.download_prompt_each_time()?,
            os_dir,
        ))
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_download_prompt_each_time(
    prompt: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<DownloadSettings> {
    let database = state.database.clone();
    let os_dir = os_download_dir(&app);
    run_database_task(move || -> AppResult<DownloadSettings> {
        database.set_download_prompt_each_time(prompt)?;
        Ok(assemble_download_settings(
            database.download_directory()?,
            database.download_prompt_each_time()?,
            os_dir,
        ))
    })
    .await
}
