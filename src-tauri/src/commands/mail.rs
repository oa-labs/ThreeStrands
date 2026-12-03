//! Mail listing, threads, search, triage, labels, and unsubscribe.

use std::collections::HashMap;

use crate::db::{AccountInboxCount, Database};
use crate::models::{
    CommitmentReply, CreateLabelRequest, Label, MailboxUnreadCounts, OpenPromise,
    SearchThreadsRequest, SentInRange, Thread, ThreadDetail, ThreadMutation, ThreadPage,
    TodayMailPage, TriageEvent, TriageSenderStats, UpdateLabelRequest,
};
use crate::sync::SyncService;
use tauri::State;

use crate::{correspondence, mail_links, models, sync, unsubscribe_service};
use crate::{resolve_account, run_database_task, sync_services, AppError, AppResult, AppState};

/// Accounts currently checking for mail, for a frontend that mounted after
/// their `mail-sync-activity` start event fired.
#[tauri::command]
pub(crate) async fn mail_sync_activity(
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<String>> {
    Ok(activity.active_accounts())
}

#[tauri::command]
pub(crate) async fn correspondence_request(
    request: correspondence::Request,
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<serde_json::Value> {
    // Sending and drafting come first: background backfill waits meanwhile.
    let _user = activity.user_work();
    state
        .correspondence
        .request(request)
        .await
        .map_err(AppError::from)
}

/// How often quitting re-checks for undo windows that are still open.
const EXIT_UNDO_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(200);
/// The longest quitting waits for a last replicated sync.
const EXIT_SYNC_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

#[tauri::command]
pub(crate) async fn finish_exit(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    // Give pending undo windows time to complete while keeping the UI responsive.
    loop {
        let database = state.database.clone();
        if !run_database_task(move || database.pending_undo()).await? {
            break;
        }
        tokio::time::sleep(EXIT_UNDO_POLL_INTERVAL).await;
    }
    // Give drafts a bounded chance to reach the server; they stay saved here.
    state.correspondence.push_drafts_before_exit().await;
    // Note edits wait for the periodic sync, so give the last ones a bounded
    // chance to leave too; they stay recorded here and go on the next launch.
    if tokio::time::timeout(EXIT_SYNC_LIMIT, state.replicated_sync.sync_once())
        .await
        .is_err()
    {
        log::info!(target: "replicated_sync", "syncing before exit took too long; the rest goes on the next launch");
    }
    crate::log_failure(
        "stopping delegated work before exit",
        state.agent_runner.shutdown().await,
    );
    // Do not terminate while a provider request is awaiting acknowledgement.
    let _send_guard = state.correspondence.gate.write().await;
    state
        .exiting
        .store(true, std::sync::atomic::Ordering::SeqCst);
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_threads(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Thread>> {
    let database = state.database.clone();
    run_database_task(move || database.list_threads(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn snooze_threads(
    ids: Vec<String>,
    until: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::db::snoozes::ConversationSnooze>> {
    let database = state.database.clone();
    run_database_task(move || database.snooze_threads(&ids, &until)).await
}

#[tauri::command]
pub(crate) async fn return_snoozed_threads(
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.return_snoozed_threads(&ids)).await
}

#[tauri::command]
pub(crate) async fn restore_snoozes(
    records: Vec<crate::db::snoozes::ConversationSnooze>,
    archived_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.restore_snoozes(&records, &archived_ids)).await
}

#[tauri::command]
pub(crate) async fn list_snooze_records(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::db::snoozes::ConversationSnooze>> {
    let database = state.database.clone();
    run_database_task(move || database.list_snooze_records(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn list_snoozed_page(
    account_id: Option<String>,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_snoozed_page(account_id.as_deref(), offset, limit))
        .await
}

#[tauri::command]
pub(crate) async fn list_all_mail(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Thread>> {
    let database = state.database.clone();
    run_database_task(move || database.list_all_mail(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn list_trash(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Thread>> {
    let database = state.database.clone();
    run_database_task(move || database.list_trash(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn list_starred_page(
    account_id: Option<String>,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_starred_page(account_id.as_deref(), offset, limit))
        .await
}

#[tauri::command]
pub(crate) async fn list_threads_page(
    account_id: Option<String>,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_threads_page(account_id.as_deref(), offset, limit))
        .await
}

#[tauri::command]
pub(crate) async fn list_account_inbox_counts(
    state: State<'_, AppState>,
) -> AppResult<HashMap<String, AccountInboxCount>> {
    let database = state.database.clone();
    run_database_task(move || database.list_account_inbox_counts()).await
}

/// Unread mail for the Today view; see `Database::list_today_mail`.
#[tauri::command]
pub(crate) async fn list_today_mail(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<TodayMailPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_today_mail(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn list_commitment_replies(
    account_id: Option<String>,
    cached_ai: bool,
    state: State<'_, AppState>,
) -> AppResult<Vec<CommitmentReply>> {
    let database = state.database.clone();
    run_database_task(move || database.list_commitment_replies(account_id.as_deref(), cached_ai))
        .await
}

/// Promises in the user's sent mail still waiting on them, for the Today view;
/// see `Database::list_open_promises`.
#[tauri::command]
pub(crate) async fn list_open_promises(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<OpenPromise>> {
    let database = state.database.clone();
    let since = (chrono::Utc::now() - chrono::Duration::days(crate::db::PROMISE_LOOKBACK_DAYS))
        .to_rfc3339();
    run_database_task(move || database.list_open_promises(account_id.as_deref(), &since)).await
}

/// Conversations the user sent in during `[start, end)`, for the Today view's Done card.
#[tauri::command]
pub(crate) async fn list_sent_between(
    account_id: Option<String>,
    start: String,
    end: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<SentInRange>> {
    let database = state.database.clone();
    run_database_task(move || database.list_sent_between(account_id.as_deref(), &start, &end)).await
}

#[tauri::command]
pub(crate) async fn mailbox_unread_counts(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<MailboxUnreadCounts> {
    let database = state.database.clone();
    run_database_task(move || database.mailbox_unread_counts(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn list_all_mail_page(
    account_id: Option<String>,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_all_mail_page(account_id.as_deref(), offset, limit))
        .await
}

#[tauri::command]
pub(crate) async fn list_trash_page(
    account_id: Option<String>,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_trash_page(account_id.as_deref(), offset, limit)).await
}

#[tauri::command]
pub(crate) async fn list_sent_page(
    account_id: Option<String>,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_sent_page(account_id.as_deref(), offset, limit)).await
}

/// Where a completed task's message is on this device, if it has synced here.
/// Reads only local mail; never contacts the provider.
#[tauri::command]
pub(crate) async fn find_completed_message(
    record: models::CompletedByEmail,
    state: State<'_, AppState>,
) -> AppResult<Option<models::MessageLocation>> {
    let database = state.database.clone();
    run_database_task(move || database.find_completed_message(&record)).await
}

#[tauri::command]
pub(crate) async fn get_thread(
    id: String,
    headers_only: Option<bool>,
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<ThreadDetail> {
    let _user = activity.user_work();
    let read = if headers_only.unwrap_or(false) {
        Database::get_reader_thread
    } else {
        Database::get_thread
    };
    let database = state.database.clone();
    let lookup_id = id.clone();
    match run_database_task(move || read(&database, &lookup_id)).await {
        Err(AppError::Database(crate::db::DatabaseError::NotFound("Thread"))) => {}
        result => return result,
    }
    let database = state.database.clone();
    let lookup_id = id.clone();
    let converted = run_database_task(move || database.converted_gmail_thread(&lookup_id)).await?;
    let Some((email, provider_id)) = converted else {
        return Err(crate::db::DatabaseError::NotFound("Thread").into());
    };
    let service = resolve_account(&state, Some(&email), |account| account.sync.clone()).await?;
    service.recover_converted_gmail_thread(&provider_id).await?;
    let database = state.database.clone();
    run_database_task(move || read(&database, &id)).await
}

#[tauri::command]
pub(crate) async fn get_reader_message_body(
    thread_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> AppResult<models::ReaderMessageBody> {
    let database = state.database.clone();
    run_database_task(move || database.get_reader_message_body(&thread_id, &message_id)).await
}

#[tauri::command]
pub(crate) async fn search_threads(
    request: SearchThreadsRequest,
    account_id: Option<String>,
    state: State<'_, AppState>,
    activity: State<'_, sync::SyncActivity>,
) -> AppResult<Vec<Thread>> {
    let _user = activity.user_work();
    let database = state.database.clone();
    run_database_task(move || database.search_threads(&request, account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn count_search_threads(
    request: SearchThreadsRequest,
    account_id: Option<String>,
    filters: Vec<models::MailMessageFilter>,
    state: State<'_, AppState>,
) -> AppResult<i64> {
    let database = state.database.clone();
    run_database_task(move || {
        database.count_search_threads(&request, account_id.as_deref(), &filters)
    })
    .await
}

#[tauri::command]
pub(crate) async fn backfill_search_threads(
    query: String,
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<crate::provider::SearchReport> {
    if query.trim().is_empty() {
        return Ok(crate::provider::SearchReport::not_searched());
    }

    let services = sync_services(&state, account_id.as_deref()).await;

    // Combining rule for a unified search over several accounts (Phase 5 run
    // 5): fold every account's report together with `SearchReport::combine` —
    // counts SUM, and the status takes the most-severe across accounts
    // (Complete < Partial < NoServerMatches < Skipped), keeping ALL partial /
    // skip reasons. So if any one account only managed a partial or skipped
    // search, the unified result says so rather than being masked by another
    // account's clean `Complete`. A provider ERROR (one account offline) is
    // still collected into `errors` and fails the command exactly as before —
    // the UI's existing "unavailable" state is unchanged.
    let tasks = services
        .into_iter()
        .map(|service| {
            let query = query.clone();
            async move { service.backfill_search(&query).await }
        })
        .collect();
    run_parallel_backfill(tasks).await
}

async fn run_parallel_backfill<F>(tasks: Vec<F>) -> AppResult<crate::provider::SearchReport>
where
    F: std::future::Future<Output = Result<crate::provider::SearchReport, String>> + Send + 'static,
{
    let mut join_set = tokio::task::JoinSet::new();
    let mut results: Vec<Option<Result<crate::provider::SearchReport, String>>> =
        vec![None; tasks.len()];
    for (index, task) in tasks.into_iter().enumerate() {
        join_set.spawn(async move { (index, task.await) });
    }
    let mut errors = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok((index, outcome)) => results[index] = Some(outcome),
            Err(error) => errors.push(format!("Search task failed unexpectedly: {error}")),
        }
    }
    let mut report = crate::provider::SearchReport::not_searched();
    for outcome in results.into_iter().flatten() {
        match outcome {
            Ok(account_report) => report = report.combine(account_report),
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(report)
    } else {
        Err(errors.join("\n").into())
    }
}

#[tauri::command]
pub(crate) async fn mutate_thread(
    mutation: ThreadMutation,
    state: State<'_, AppState>,
) -> AppResult<models::ThreadMutationsResult> {
    apply_user_mutations(vec![mutation], None, None, state).await
}

/// Applies the user's conversation changes. Mark Spam also blocks each
/// conversation's sender and Not spam unblocks it; `undo_blocks` marks the
/// call as Undo of a Mark Spam, which removes only the blocks it created;
/// `restore_blocks` marks it as Undo of a Not spam, which puts them back.
#[tauri::command]
pub(crate) async fn mutate_threads(
    mutations: Vec<ThreadMutation>,
    undo_blocks: Option<Vec<String>>,
    restore_blocks: Option<Vec<models::SenderRule>>,
    state: State<'_, AppState>,
) -> AppResult<models::ThreadMutationsResult> {
    apply_user_mutations(mutations, undo_blocks, restore_blocks, state).await
}

async fn apply_user_mutations(
    mutations: Vec<ThreadMutation>,
    undo_blocks: Option<Vec<String>>,
    restore_blocks: Option<Vec<models::SenderRule>>,
    state: State<'_, AppState>,
) -> AppResult<models::ThreadMutationsResult> {
    let database = state.database.clone();
    let changes = run_database_task(move || {
        let undo = match (&undo_blocks, &restore_blocks) {
            (Some(ids), _) => crate::db::sender_rules::BlockUndo::MarkSpam(ids),
            (None, Some(rules)) => crate::db::sender_rules::BlockUndo::NotSpam(rules),
            (None, None) => crate::db::sender_rules::BlockUndo::None,
        };
        let changes = database.apply_user_mutations_with(&mutations, undo)?;
        database.record_sender_block_changes(&changes)?;
        Ok::<_, crate::db::DatabaseError>(changes)
    })
    .await?;
    if !changes.is_empty() {
        crate::kick_replicated_sync(&state);
    }
    Ok(models::ThreadMutationsResult {
        blocks_changed: !changes.is_empty(),
        created_block_ids: changes.created_ids,
        removed_blocks: changes.unblocked,
    })
}

#[tauri::command]
pub(crate) async fn record_triage_event(
    event: TriageEvent,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.record_triage_event(&event)).await
}

#[tauri::command]
pub(crate) async fn list_triage_sender_stats(
    account_id: String,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> AppResult<Vec<TriageSenderStats>> {
    let database = state.database.clone();
    run_database_task(move || database.list_triage_sender_stats(&account_id, limit.unwrap_or(100)))
        .await
}

#[tauri::command]
pub(crate) async fn unsubscribe(
    message_id: String,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> AppResult<models::UnsubscribeResult> {
    let database = state.database.clone();
    let request_message = message_id.clone();
    let target = run_database_task(move || database.begin_unsubscribe(&request_message)).await?;
    match unsubscribe_service::execute(&target, |url| mail_links::deliver(&app, url)).await {
        Ok(result) => {
            let database = state.database.clone();
            let request_id = target.request_id.clone();
            let outcome = if result.outcome == "opened" {
                "opened"
            } else {
                "succeeded"
            };
            let http_status = result.http_status;
            run_database_task(move || {
                database.finish_unsubscribe(&request_id, outcome, http_status, None)
            })
            .await?;
            Ok(result)
        }
        Err(error) => {
            let database = state.database.clone();
            let request_id = target.request_id.clone();
            let reason = error.clone();
            run_database_task(move || {
                database.finish_unsubscribe(&request_id, "failed", None, Some(&reason))
            })
            .await?;
            Err(error.into())
        }
    }
}

#[tauri::command]
pub(crate) async fn list_split_inbox_page(
    split_inbox_id: String,
    offset: usize,
    limit: usize,
    state: State<'_, AppState>,
) -> AppResult<ThreadPage> {
    let database = state.database.clone();
    run_database_task(move || database.list_split_inbox_page(&split_inbox_id, offset, limit)).await
}

#[tauri::command]
pub(crate) async fn list_labels(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Label>> {
    resolve_sync(&state, account_id.as_deref())
        .await?
        .list_labels()
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn create_label(
    request: CreateLabelRequest,
    state: State<'_, AppState>,
) -> AppResult<Label> {
    resolve_sync(&state, request.account_id.as_deref())
        .await?
        .create_label(&request.name, request.folder)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn update_label(
    request: UpdateLabelRequest,
    state: State<'_, AppState>,
) -> AppResult<Label> {
    let label = resolve_sync(&state, request.account_id.as_deref())
        .await?
        .update_label(&request.id, &request.name)
        .await?;
    crate::kick_replicated_sync(&state);
    Ok(label)
}

#[tauri::command]
pub(crate) async fn delete_label(
    id: String,
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    resolve_sync(&state, account_id.as_deref())
        .await?
        .delete_label(&id)
        .await?;
    crate::kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn imap_label_editor(
    account_id: String,
    state: State<'_, AppState>,
) -> AppResult<crate::db::imap::label_replica::ImapLabelEditorStatus> {
    let database = state.database.clone();
    run_database_task(move || database.imap_label_editor(&account_id)).await
}

#[tauri::command]
pub(crate) async fn handoff_imap_label_editor(
    account_id: String,
    device_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.handoff_imap_label_editor(&account_id, &device_id)).await?;
    crate::kick_replicated_sync(&state);
    Ok(())
}

/// Resolves the sync engine for a given account, falling back to the primary
/// account when `account_id` is `None`. Label mutations must run against the
/// account that actually owns the label, not always the primary account.
async fn resolve_sync(
    state: &State<'_, AppState>,
    account_id: Option<&str>,
) -> AppResult<SyncService> {
    resolve_account(state, account_id, |account| account.sync.clone())
        .await
        .map_err(AppError::from)
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use tokio::sync::{oneshot, Barrier};

    use super::run_parallel_backfill;
    use crate::provider::{PartialSearchReason, SearchReport, SearchReportStatus};

    #[tokio::test]
    async fn parallel_backfill_runs_accounts_concurrently() {
        let barrier = Arc::new(Barrier::new(4));
        let tasks = (0..4)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                async move {
                    barrier.wait().await;
                    Ok(SearchReport::complete())
                }
            })
            .collect();

        let report = tokio::time::timeout(Duration::from_secs(2), run_parallel_backfill(tasks))
            .await
            .expect("all 4 account tasks run concurrently without deadlocking")
            .unwrap();
        assert_eq!(report.server_searched_accounts, 4);
        assert_eq!(report.status, SearchReportStatus::Complete);
    }

    #[tokio::test]
    async fn parallel_backfill_combines_reports_and_errors_in_account_order() {
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let tasks: Vec<
            std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<SearchReport, String>> + Send>,
            >,
        > = vec![
            Box::pin(async move {
                let _ = done_rx.await;
                Ok(SearchReport {
                    status: SearchReportStatus::Partial {
                        reasons: vec![PartialSearchReason::Deadline],
                    },
                    unsynced_mailboxes: 1,
                    skipped_over_cap: 0,
                    server_searched_accounts: 1,
                })
            }),
            Box::pin(async move {
                let _ = done_tx.send(());
                Ok(SearchReport {
                    status: SearchReportStatus::Partial {
                        reasons: vec![PartialSearchReason::Budget],
                    },
                    unsynced_mailboxes: 2,
                    skipped_over_cap: 0,
                    server_searched_accounts: 1,
                })
            }),
        ];

        let report = run_parallel_backfill(tasks).await.unwrap();
        assert_eq!(
            report.status,
            SearchReportStatus::Partial {
                reasons: vec![PartialSearchReason::Deadline, PartialSearchReason::Budget],
            }
        );
        assert_eq!(report.unsynced_mailboxes, 3);
        assert_eq!(report.server_searched_accounts, 2);

        let (err_tx, err_rx) = oneshot::channel::<()>();
        let err_tasks: Vec<
            std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<SearchReport, String>> + Send>,
            >,
        > = vec![
            Box::pin(async move {
                let _ = err_rx.await;
                Err("first".to_string())
            }),
            Box::pin(async move {
                let _ = err_tx.send(());
                Err("second".to_string())
            }),
        ];
        let error = run_parallel_backfill(err_tasks).await.unwrap_err();
        assert_eq!(error.to_string(), "first\nsecond");
    }
}
