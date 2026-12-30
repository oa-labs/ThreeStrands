//! Contacts, contact groups, keep-in-touch, and sender context.

use crate::models::{
    ContactActivity, ContactFiles, ContactGroup, ContactGroupRecipients, ContactProfile,
    ContactRecord, ContactSuggestion, ContactTimelineItem, SaveContactRequest, ThreadTask,
};
use tauri::State;

use crate::{contact_interchange, db, models, sender_trust};
use crate::{
    database_result, kick_replicated_sync, record_local_entity_write_with, run_database_task,
    AppError, AppResult, AppState,
};

#[tauri::command]
pub(crate) async fn list_contact_suggestions(
    account_id: String,
    query: String,
    limit: Option<usize>,
    seeds: Option<Vec<String>>,
    excluded: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactSuggestion>> {
    let database = state.database.clone();
    run_database_task(move || {
        database.contextual_contact_suggestions(
            &account_id,
            &query,
            limit.unwrap_or(8),
            &seeds.unwrap_or_default(),
            &excluded.unwrap_or_default(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn rank_contact_group_candidates(
    group_id: String,
    selected_ids: Vec<String>,
    emails: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::models::ContactGroupSuggestion>> {
    let database = state.database.clone();
    run_database_task(move || {
        database.rank_contact_group_candidates(&group_id, &selected_ids, &emails)
    })
    .await
}

/// Suggestions for an event's Invite People field; see
/// `Database::invitee_suggestions`. `calendar_account` is the account whose
/// calendar holds the event, when one is chosen.
#[tauri::command]
pub(crate) async fn list_invitee_suggestions(
    calendar_account: Option<String>,
    query: String,
    limit: Option<usize>,
    invitees: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactSuggestion>> {
    let database = state.database.clone();
    run_database_task(move || {
        database.invitee_suggestions(
            calendar_account.as_deref(),
            &query,
            limit.unwrap_or(8),
            &invitees,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn list_contact_profiles(
    query: String,
    limit: Option<usize>,
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactProfile>> {
    let database = state.database.clone();
    run_database_task(move || {
        database.list_contact_profiles_for_account(
            &query,
            limit.unwrap_or(500),
            account_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn resolve_contact_ids(
    emails: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<std::collections::HashMap<String, String>> {
    let database = state.database.clone();
    run_database_task(move || database.resolve_contact_ids_with_system(&emails)).await
}

#[tauri::command]
pub(crate) async fn get_contact_profile(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<Option<ContactProfile>> {
    let database = state.database.clone();
    run_database_task(move || database.get_contact_profile(&id)).await
}

#[tauri::command]
pub(crate) async fn get_contact_time_zone(
    email: String,
    state: State<'_, AppState>,
) -> AppResult<Option<String>> {
    let database = state.database.clone();
    run_database_task(move || database.contact_time_zone(&email)).await
}

#[tauri::command]
pub(crate) async fn set_contact_time_zone(
    email: String,
    display_name: Option<String>,
    time_zone: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        if let Some(profile) =
            database.set_contact_time_zone(&email, display_name.as_deref(), time_zone.as_deref())?
        {
            record_synced_contact_with(&database, &replicated, &profile)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_contact_profile(
    request: SaveContactRequest,
    state: State<'_, AppState>,
) -> AppResult<ContactProfile> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactProfile> {
        let profile = database.save_contact_profile(&request)?;
        record_synced_contact_with(&database, &replicated, &profile)?;
        Ok(profile)
    })
    .await
}

#[tauri::command]
pub(crate) async fn preview_contact_import(
) -> AppResult<Option<contact_interchange::ContactImportPreview>> {
    use std::io::Read;
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Import contacts")
        .add_filter("Contact files", &["csv", "vcf", "vcard"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(
        move || -> Result<Option<contact_interchange::ContactImportPreview>, String> {
            let format = match path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "csv" => contact_interchange::ContactFormat::Csv,
                "vcf" | "vcard" => contact_interchange::ContactFormat::Vcard,
                _ => return Err("Choose a CSV or vCard file".into()),
            };
            let mut data = Vec::new();
            std::fs::File::open(path)
                .map_err(|error| error.to_string())?
                .take(contact_interchange::MAX_IMPORT_BYTES + 1)
                .read_to_end(&mut data)
                .map_err(|error| error.to_string())?;
            if data.len() as u64 > contact_interchange::MAX_IMPORT_BYTES {
                return Err("Contact files must be at most 10 MiB".into());
            }
            let text =
                String::from_utf8(data).map_err(|_| "Save the contact file with UTF-8 encoding")?;
            contact_interchange::parse(&text, format).map(Some)
        },
    )
    .await
    .map_err(AppError::message)?
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn import_contacts(
    contacts: Vec<SaveContactRequest>,
    state: State<'_, AppState>,
) -> AppResult<db::contact_management::ContactImportResult> {
    let database = state.database.clone();
    let result = run_database_task(move || database.import_contacts(&contacts)).await?;
    kick_replicated_sync(&state);
    Ok(result)
}

#[tauri::command]
pub(crate) async fn export_contacts(
    format: contact_interchange::ContactFormat,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    let database = state.database.clone();
    let contacts = run_database_task(move || database.list_saved_contact_profiles()).await?;
    if contacts.is_empty() {
        return Err("Save a contact before exporting".into());
    }
    let (extension, label) = match format {
        contact_interchange::ContactFormat::Csv => ("csv", "CSV"),
        contact_interchange::ContactFormat::Vcard => ("vcf", "vCard"),
    };
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Export saved contacts")
        .set_file_name(format!("ThreeStrands Contacts.{extension}"))
        .add_filter(label, &[extension])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    let path = file.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let bytes = contact_interchange::export(&contacts, format)?;
        std::fs::write(path, bytes).map_err(|error| error.to_string())?;
        Ok(true)
    })
    .await
    .map_err(AppError::message)?
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn merge_contacts(
    target_id: String,
    source_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<ContactProfile> {
    let database = state.database.clone();
    let profile =
        run_database_task(move || database.merge_contacts(&target_id, &source_ids)).await?;
    kick_replicated_sync(&state);
    Ok(profile)
}

#[tauri::command]
pub(crate) async fn list_contact_suppressions(
    state: State<'_, AppState>,
) -> AppResult<Vec<String>> {
    let database = state.database.clone();
    run_database_task(move || database.list_contact_suppressions()).await
}

#[tauri::command]
pub(crate) async fn set_contact_suppressed(
    email: String,
    suppressed: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.set_contact_suppressed(&email, suppressed)).await
}

#[tauri::command]
pub(crate) async fn list_keep_in_touch(
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactProfile>> {
    let database = state.database.clone();
    run_database_task(move || database.list_keep_in_touch()).await
}

fn record_synced_contact_with(
    database: &crate::db::Database,
    replicated: &crate::replicated_sync::ReplicatedSync,
    profile: &ContactProfile,
) -> AppResult<()> {
    record_local_entity_write_with(
        database,
        replicated,
        threestrands_sync_protocol::EntityType::Contact,
        &profile.id,
        &ContactRecord::from(profile),
        None,
    )
}

#[tauri::command]
pub(crate) async fn set_keep_in_touch(
    ids: Vec<String>,
    interval_days: Option<i64>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactProfile>> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<Vec<ContactProfile>> {
        let profiles = database.set_keep_in_touch(&ids, interval_days)?;
        for profile in &profiles {
            record_synced_contact_with(&database, &replicated, profile)?;
        }
        Ok(profiles)
    })
    .await
}

#[tauri::command]
pub(crate) async fn snooze_keep_in_touch(
    id: String,
    until: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<ContactProfile> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactProfile> {
        let profile = database.snooze_keep_in_touch(&id, until.as_deref())?;
        record_synced_contact_with(&database, &replicated, &profile)?;
        Ok(profile)
    })
    .await
}

#[tauri::command]
pub(crate) async fn mark_contacted(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<ContactProfile> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactProfile> {
        let profile = database.mark_contacted(&id)?;
        record_synced_contact_with(&database, &replicated, &profile)?;
        Ok(profile)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_contact_profile(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        let groups = database.contact_group_ids_for_contact(&id)?;
        database.delete_contact_profile(&id)?;
        database
            .record_local_entity_deletion(threestrands_sync_protocol::EntityType::Contact, &id)?;
        for group_id in groups {
            let fields = std::collections::BTreeSet::from([db::contact_groups::member_field(&id)]);
            record_contact_group_fields_with(&database, &replicated, &group_id, fields)?;
        }
        Ok(())
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}

/// Replicates the named fields of a group's sync record. A removed member
/// is absent from the record, so naming its field unsets it.
fn record_contact_group_fields_with(
    database: &crate::db::Database,
    replicated: &crate::replicated_sync::ReplicatedSync,
    id: &str,
    fields: std::collections::BTreeSet<String>,
) -> AppResult<()> {
    if fields.is_empty() {
        return Ok(());
    }
    let Some(record) = database.contact_group_record(id)? else {
        return Ok(());
    };
    record_local_entity_write_with(
        database,
        replicated,
        threestrands_sync_protocol::EntityType::ContactGroup,
        id,
        &record,
        Some(fields),
    )
}

fn record_contact_group_write_with(
    database: &crate::db::Database,
    replicated: &crate::replicated_sync::ReplicatedSync,
    write: db::contact_groups::ContactGroupWrite,
) -> AppResult<ContactGroup> {
    for profile in &write.saved_contacts {
        record_synced_contact_with(database, replicated, profile)?;
    }
    record_contact_group_fields_with(database, replicated, &write.group.id, write.fields)?;
    Ok(write.group)
}

#[tauri::command]
pub(crate) async fn list_contact_groups(
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactGroup>> {
    let database = state.database.clone();
    run_database_task(move || database.list_contact_groups()).await
}

#[tauri::command]
pub(crate) async fn list_contact_group_recipients(
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactGroupRecipients>> {
    let database = state.database.clone();
    run_database_task(move || database.list_contact_group_recipients()).await
}

#[tauri::command]
pub(crate) async fn create_contact_group(
    name: String,
    contact_ids: Vec<String>,
    emails: Vec<String>,
    color: Option<String>,
    icon: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<ContactGroup> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactGroup> {
        let write = database.create_contact_group(
            &name,
            &contact_ids,
            &emails,
            color.as_deref(),
            icon.as_deref(),
        )?;
        record_contact_group_write_with(&database, &replicated, write)
    })
    .await
}

#[tauri::command]
pub(crate) async fn rename_contact_group(
    id: String,
    name: String,
    state: State<'_, AppState>,
) -> AppResult<ContactGroup> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactGroup> {
        let write = database.rename_contact_group(&id, &name)?;
        record_contact_group_write_with(&database, &replicated, write)
    })
    .await
}

#[tauri::command]
pub(crate) async fn update_contact_group(
    id: String,
    name: String,
    color: Option<String>,
    icon: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<ContactGroup> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactGroup> {
        let write = database.update_contact_group(&id, &name, color.as_deref(), icon.as_deref())?;
        record_contact_group_write_with(&database, &replicated, write)
    })
    .await
}

#[tauri::command]
pub(crate) async fn add_contact_group_members(
    id: String,
    contact_ids: Vec<String>,
    emails: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<ContactGroup> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactGroup> {
        let write = database.add_contact_group_members(&id, &contact_ids, &emails)?;
        record_contact_group_write_with(&database, &replicated, write)
    })
    .await
}

#[tauri::command]
pub(crate) async fn remove_contact_group_members(
    id: String,
    contact_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<ContactGroup> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ContactGroup> {
        let write = database.remove_contact_group_members(&id, &contact_ids)?;
        record_contact_group_write_with(&database, &replicated, write)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_contact_group(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        database.delete_contact_group(&id)?;
        database.record_local_entity_deletion(
            threestrands_sync_protocol::EntityType::ContactGroup,
            &id,
        )?;
        Ok(())
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn contact_timeline(
    id: String,
    offset: usize,
    limit: usize,
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactTimelineItem>> {
    let database = state.database.clone();
    run_database_task(move || {
        database.contact_timeline_for_account(&id, offset, limit, account_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn contact_group_timeline(
    id: String,
    offset: usize,
    limit: usize,
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ContactTimelineItem>> {
    let database = state.database.clone();
    run_database_task(move || {
        database.contact_group_timeline(&id, offset, limit, account_id.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn contact_activity(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<ContactActivity> {
    let database = state.database.clone();
    run_database_task(move || database.contact_activity(&id)).await
}

#[tauri::command]
pub(crate) async fn sender_history(
    account_id: String,
    email: String,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> AppResult<models::SenderHistory> {
    let database = state.database.clone();
    run_database_task(move || {
        database.sender_history(&account_id, &email, limit.unwrap_or(db::MAX_SENDER_THREADS))
    })
    .await
}

#[tauri::command]
pub(crate) async fn message_trust(
    cached_only: Option<bool>,
    message_id: String,
    state: State<'_, AppState>,
) -> AppResult<Option<sender_trust::MessageTrust>> {
    if cached_only == Some(true) {
        let database = state.database.clone();
        return run_database_task(move || database.message_trust(&message_id)).await;
    }
    // Best effort: a fresh verdict (persisted, or transient this once)
    // feeds the same read; failure just means "not checked". This
    // read is the automatic check, so it obeys the Verify Sender
    // Signatures setting.
    let (verdict, smime_verdict) =
        crate::mail_verification::ensure_for_message(&state, &message_id).await;
    let database = state.database.clone();
    run_database_task(move || {
        database.message_trust_with_verdicts(&message_id, verdict.as_ref(), smime_verdict.as_ref())
    })
    .await
}

/// The Trust section's check button: an explicit request, so the
/// full check runs whatever the Verify Sender Signatures setting
/// says, and the refreshed trust read comes back with the verdict.
#[tauri::command]
pub(crate) async fn check_message_trust(
    message_id: String,
    state: State<'_, AppState>,
) -> AppResult<Option<sender_trust::MessageTrust>> {
    let (verdict, smime_verdict) =
        crate::mail_verification::ensure_for_message_explicit(&state, &message_id).await;
    let database = state.database.clone();
    run_database_task(move || {
        database.message_trust_with_verdicts(&message_id, verdict.as_ref(), smime_verdict.as_ref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn sender_familiarity(
    message_id: String,
    email: String,
    name: String,
    state: State<'_, AppState>,
) -> AppResult<models::SenderFamiliarity> {
    let database = state.database.clone();
    run_database_task(move || database.sender_familiarity(&message_id, &email, &name)).await
}

#[tauri::command]
pub(crate) async fn confirm_sender_delivery(
    message_id: String,
    link_origins: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.confirm_sender_delivery(&message_id, &link_origins)).await
}

#[tauri::command]
pub(crate) async fn forget_sender_delivery(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.forget_sender_delivery(&id)).await
}

#[tauri::command]
pub(crate) async fn context_candidates(
    query: models::ContextQuery,
    state: State<'_, AppState>,
) -> AppResult<Vec<models::WorkspaceConversation>> {
    let database = state.database.clone();
    run_database_task(move || database.context_candidates(&query)).await
}

#[tauri::command]
pub(crate) async fn contact_files(
    id: String,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ContactFiles> {
    let database = state.database.clone();
    run_database_task(move || database.contact_files(&id, limit)).await
}

#[tauri::command]
pub(crate) async fn list_contact_tasks(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<ThreadTask>> {
    let database = state.database.clone();
    run_database_task(move || database.list_contact_tasks(&id)).await
}

#[tauri::command]
pub(crate) async fn pin_contact(
    account_id: String,
    email: String,
    display_name: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database_result(database.pin_contact(&account_id, &email, display_name.as_deref()))?;
        if let Some(profile) = database
            .list_contact_profiles(&email, 100)?
            .into_iter()
            .find(|profile| {
                profile
                    .addresses
                    .iter()
                    .any(|address| address.eq_ignore_ascii_case(&email))
            })
        {
            record_synced_contact_with(&database, &replicated, &profile)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn unpin_contact(
    account_id: String,
    email: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database_result(database.unpin_contact(&account_id, &email))?;
        if let Some(profile) = database
            .list_contact_profiles(&email, 100)?
            .into_iter()
            .find(|profile| {
                profile
                    .addresses
                    .iter()
                    .any(|address| address.eq_ignore_ascii_case(&email))
            })
        {
            if !profile.id.starts_with("derived:") {
                record_synced_contact_with(&database, &replicated, &profile)?;
            }
        }
        Ok(())
    })
    .await
}
