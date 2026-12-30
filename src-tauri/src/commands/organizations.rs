use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use tauri::State;
use threestrands_sync_envelope::{generate_org_id, limits::MAX_ORG_LOGO_PNG_BYTES};
use tokio::io::AsyncReadExt;

use crate::org_channels::{clean_organization_name, hex_encode, validate_org_logo};
use crate::{run_database_task, AppError, AppResult, AppState};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationSummary {
    org_id: String,
    org_name: String,
    logo_data_url: Option<String>,
    manages_updates: bool,
    receives_updates: bool,
    mail_accounts: Vec<String>,
}

#[tauri::command]
pub(crate) async fn list_organizations(
    state: State<'_, AppState>,
) -> AppResult<Vec<OrganizationSummary>> {
    let database = state.database.clone();
    run_database_task(move || {
        Ok::<_, crate::db::DatabaseError>(
            database
                .list_organizations()?
                .into_iter()
                .map(|org| OrganizationSummary {
                    org_id: org.org_id,
                    org_name: org.org_name,
                    logo_data_url: org
                        .logo_png
                        .map(|logo| format!("data:image/png;base64,{}", STANDARD.encode(logo))),
                    manages_updates: org.manages_updates,
                    receives_updates: org.receives_updates,
                    mail_accounts: org.mail_accounts,
                })
                .collect(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn add_organization(name: String, state: State<'_, AppState>) -> AppResult<()> {
    let name = clean_organization_name(&name)
        .map_err(AppError::message)?
        .to_string();
    let database = state.database.clone();
    run_database_task(move || database.insert_organization(&hex_encode(&generate_org_id()), &name))
        .await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn remove_organization(
    org_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.delete_local_organization(&org_id)).await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn choose_organization_logo(
    org_id: String,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    let Some(bytes) = pick_logo_png().await? else {
        return Ok(false);
    };
    let database = state.database.clone();
    run_database_task(move || database.set_organization_logo(&org_id, Some(&bytes))).await?;
    Ok(true)
}

#[tauri::command]
pub(crate) async fn pick_organization_logo() -> AppResult<Option<String>> {
    Ok(pick_logo_png().await?.map(|bytes| STANDARD.encode(bytes)))
}

async fn pick_logo_png() -> AppResult<Option<Vec<u8>>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Choose Organization Logo")
        .add_filter("PNG image", &["png"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let file = tokio::fs::File::open(file.path())
        .await
        .map_err(|error| AppError::message(format!("Could not open the logo: {error}")))?;
    let mut bytes = Vec::new();
    file.take((MAX_ORG_LOGO_PNG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| AppError::message(format!("Could not read the logo: {error}")))?;
    validate_org_logo(&bytes).map_err(AppError::message)?;
    Ok(Some(bytes))
}

#[tauri::command]
pub(crate) async fn remove_organization_logo(
    org_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.set_organization_logo(&org_id, None)).await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_mail_account_organization(
    email: String,
    org_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.set_mail_account_organization(&email, org_id.as_deref()))
        .await?;
    Ok(())
}
