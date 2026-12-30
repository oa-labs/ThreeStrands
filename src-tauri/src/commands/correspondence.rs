//! Typed correspondence commands: compose identity, drafts, the outbox,
//! and scheduled sends. Each holds user work first, exactly as the former
//! `correspondence_request` tunnel did, then delegates to the matching
//! typed `Correspondence` method, which owns its lock scope.

use tauri::State;

use crate::sync;
use crate::{
    correspondence::{Draft, DraftSummary, HandoffSeed, OutboxItem, OutboxSummary, SchedulingInfo},
    db::DraftHandoff,
    provider::SendingIdentity,
    scheduled_send::{ScheduledSendSummary, Selection, TimeChoice},
    AppResult, AppState,
};

#[tauri::command]
pub(crate) async fn sender_identity(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<String> {
    let _user = activity.user_work();
    state.correspondence.sender_identity().await
}

#[tauri::command]
pub(crate) async fn scheduling_info(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<SchedulingInfo> {
    let _user = activity.user_work();
    state.correspondence.scheduling_info().await
}

#[tauri::command]
pub(crate) async fn schedule_choices(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    local_time: String,
    time_zone: String,
) -> AppResult<Vec<TimeChoice>> {
    let _user = activity.user_work();
    state
        .correspondence
        .schedule_choices(&local_time, &time_zone)
        .await
}

#[tauri::command]
pub(crate) async fn schedule_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    revision: i64,
    selection: Selection,
) -> AppResult<OutboxItem> {
    let _user = activity.user_work();
    state
        .correspondence
        .schedule(&id, revision, &selection)
        .await
}

#[tauri::command]
pub(crate) async fn reschedule_send(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    revision: i64,
    selection: Selection,
) -> AppResult<()> {
    let _user = activity.user_work();
    state
        .correspondence
        .reschedule_send(&id, revision, &selection)
        .await
}

#[tauri::command]
pub(crate) async fn send_scheduled_now(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    revision: i64,
) -> AppResult<()> {
    let _user = activity.user_work();
    state.correspondence.send_scheduled_now(&id, revision).await
}

#[tauri::command]
pub(crate) async fn list_scheduled_summaries(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<ScheduledSendSummary>> {
    let _user = activity.user_work();
    state.correspondence.list_scheduled_summaries().await
}

#[tauri::command]
pub(crate) async fn create_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    mode: String,
    source_id: Option<String>,
    account: Option<String>,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .create_draft(mode, source_id, account)
        .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DraftHandoffArgs {
    pub handoff_id: String,
    pub account: String,
    pub mode: String,
    pub source_id: Option<String>,
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub body: String,
}

#[tauri::command]
pub(crate) async fn draft_handoff(
    handoff: DraftHandoffArgs,
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<DraftHandoff> {
    let _user = activity.user_work();
    let seed = HandoffSeed {
        to: handoff.to,
        cc: handoff.cc,
        subject: handoff.subject,
        body: handoff.body,
    };
    state
        .correspondence
        .draft_handoff(
            &handoff.handoff_id,
            &handoff.account,
            &handoff.mode,
            handoff.source_id,
            seed,
        )
        .await
}

#[tauri::command]
pub(crate) async fn draft_handoff_status(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    handoff_id: String,
) -> AppResult<Option<DraftHandoff>> {
    let _user = activity.user_work();
    state.correspondence.draft_handoff_status(&handoff_id).await
}

#[tauri::command]
pub(crate) async fn create_draft_from_sent(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    source_id: String,
    account: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .create_draft_from_sent(&source_id, &account)
        .await
}

#[tauri::command]
pub(crate) async fn set_draft_account(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    account: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.set_draft_account(&id, &account).await
}

#[tauri::command]
pub(crate) async fn list_identities(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    account: String,
) -> AppResult<Vec<SendingIdentity>> {
    let _user = activity.user_work();
    state.correspondence.list_identities(&account).await
}

#[tauri::command]
pub(crate) async fn set_draft_from(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    from: Option<String>,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .set_draft_from(&id, from.as_deref())
        .await
}

#[tauri::command]
pub(crate) async fn save_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    draft: Draft,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.save_draft(draft).await
}

#[tauri::command]
pub(crate) async fn list_drafts(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<Draft>> {
    let _user = activity.user_work();
    state.correspondence.list_drafts().await
}

#[tauri::command]
pub(crate) async fn list_draft_summaries(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<DraftSummary>> {
    let _user = activity.user_work();
    state.correspondence.list_draft_summaries().await
}

#[tauri::command]
pub(crate) async fn get_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.get_draft(&id).await
}

#[tauri::command]
pub(crate) async fn discard_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<()> {
    let _user = activity.user_work();
    state.correspondence.discard_draft(&id).await
}

#[tauri::command]
pub(crate) async fn restore_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.restore_draft(&id).await
}

#[tauri::command]
pub(crate) async fn push_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<()> {
    let _user = activity.user_work();
    state.correspondence.push_draft(&id).await
}

#[tauri::command]
pub(crate) async fn resolve_draft_conflict(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    keep_server: bool,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .resolve_draft_conflict(&id, keep_server)
        .await
}

#[tauri::command]
pub(crate) async fn queue_draft(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    revision: i64,
    archive_on_send: bool,
) -> AppResult<OutboxItem> {
    let _user = activity.user_work();
    state
        .correspondence
        .queue(&id, revision, archive_on_send)
        .await
}

#[tauri::command]
pub(crate) async fn list_outbox(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<OutboxItem>> {
    let _user = activity.user_work();
    state.correspondence.list_outbox().await
}

#[tauri::command]
pub(crate) async fn list_outbox_summaries(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<OutboxSummary>> {
    let _user = activity.user_work();
    state.correspondence.list_outbox_summaries().await
}

#[tauri::command]
pub(crate) async fn get_outbox_item(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<OutboxItem> {
    let _user = activity.user_work();
    state.correspondence.get_outbox_item(&id).await
}

#[tauri::command]
pub(crate) async fn cancel_send(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.cancel_send(&id).await
}

#[tauri::command]
pub(crate) async fn recover_send(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.recover_send(&id).await
}

#[tauri::command]
pub(crate) async fn reconcile_send(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<()> {
    let _user = activity.user_work();
    state.correspondence.reconcile(&id).await
}

#[tauri::command]
pub(crate) async fn attach_files(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state.correspondence.attach_files(&id).await
}

#[tauri::command]
pub(crate) async fn attach_inline_image(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    name: String,
    mime: String,
    data: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .attach_inline_image(&id, &name, &mime, &data)
        .await
}

#[tauri::command]
pub(crate) async fn read_inline_image(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    attachment_id: String,
) -> AppResult<String> {
    let _user = activity.user_work();
    state
        .correspondence
        .read_inline_image(&id, &attachment_id)
        .await
}

#[tauri::command]
pub(crate) async fn remove_attachment(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    attachment_id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .remove_attachment(&id, &attachment_id)
        .await
}

#[tauri::command]
pub(crate) async fn fetch_attachment(
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
    id: String,
    attachment_id: String,
) -> AppResult<Draft> {
    let _user = activity.user_work();
    state
        .correspondence
        .fetch_attachment(&id, &attachment_id)
        .await
}
