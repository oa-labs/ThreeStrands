//! Shared mail sync and server-search service functions. Tauri commands
//! and MCP tools call the same functions so UI and assistant paths cannot
//! drift, and so an account filter can scope every status and error to
//! the accounts the caller may see.

use std::collections::HashSet;
use std::sync::Arc;

use crate::auth;
use crate::correspondence::Correspondence;
use crate::db::Database;
use crate::models::SyncStatus;
use crate::{database_result, AppResult};

/// Merges per-account statuses into one report. A single account keeps
/// its cursor; several accounts drop it, since a merged cursor would be
/// misleading.
pub(crate) fn merge_sync_statuses(
    statuses: Vec<(String, SyncStatus)>,
    mut additional_errors: Vec<String>,
) -> SyncStatus {
    let single_account = statuses.len() == 1;
    let mut last_successful_sync = None;
    let mut cursor = None;
    let mut pending_mutations = 0;
    let mut failed_mutations = Vec::new();
    let mut quarantined_messages = Vec::new();
    let mut fetch_errors = Vec::new();

    for (email, status) in statuses {
        if status.last_successful_sync > last_successful_sync {
            last_successful_sync = status.last_successful_sync;
        }
        if single_account {
            cursor = status.cursor;
        }
        pending_mutations += status.pending_mutations;
        failed_mutations.extend(status.failed_mutations);
        quarantined_messages.extend(status.quarantined_messages);
        fetch_errors.extend(status.fetch_errors);
        if let Some(error) = status.error {
            additional_errors.push(format!("{email}: {error}"));
        }
    }

    let error = (!additional_errors.is_empty()).then(|| additional_errors.join("\n"));
    SyncStatus {
        state: if error.is_some() { "error" } else { "idle" },
        last_successful_sync,
        cursor,
        pending_mutations,
        failed_mutations,
        quarantined_messages,
        error,
        fetch_errors,
    }
}

/// Diagnostics and refresh state represent every configured account. Once
/// an account catalog exists, never fall back to the pre-connect
/// `default` row: after an in-process settings import that row is not a
/// real mailbox.
pub(crate) fn combined_sync_status(database: &Database) -> AppResult<SyncStatus> {
    combined_sync_status_for_accounts(database, None)
}

/// Combined status over `filter` only: accounts not listed never
/// contribute statuses or errors. `None` means every account set up on
/// this device (with the legacy fallback only while the catalog is
/// empty); `Some(&[])` is an idle, empty report and never falls back.
pub(crate) fn combined_sync_status_for_accounts(
    database: &Database,
    filter: Option<&[String]>,
) -> AppResult<SyncStatus> {
    if let Some(accounts) = filter {
        if accounts.is_empty() {
            return Ok(merge_sync_statuses(Vec::new(), Vec::new()));
        }
    }
    let accounts = database.list_accounts()?;
    if filter.is_none() && accounts.is_empty() {
        return database_result(database.sync_status(auth::LEGACY_KEY));
    }
    // Accounts not set up on this device have nothing to sync here.
    let mut statuses = Vec::new();
    let mut errors = Vec::new();
    for account in accounts
        .into_iter()
        .filter(|account| account.on_this_device)
        .filter(|account| filter.is_none_or(|wanted| wanted.iter().any(|id| id == &account.email)))
    {
        match database.sync_status(&account.email) {
            Ok(status) => statuses.push((account.email, status)),
            Err(error) if account.status == "connected" => {
                errors.push(format!("{}: {error}", account.email));
            }
            Err(_) => {}
        }
    }
    Ok(merge_sync_statuses(statuses, errors))
}

/// Per-account status for the listed accounts that are set up on this
/// device, in the order listed (duplicates collapsed). Accounts outside
/// the list, and listed accounts with no readable status row, are
/// omitted rather than reported.
pub(crate) fn account_sync_statuses(
    database: &Database,
    accounts: &[String],
) -> AppResult<Vec<(String, SyncStatus)>> {
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let catalog = database.list_accounts()?;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut statuses = Vec::new();
    for wanted in accounts {
        if !seen.insert(wanted.as_str()) {
            continue;
        }
        let Some(account) = catalog
            .iter()
            .find(|account| &account.email == wanted && account.on_this_device)
        else {
            continue;
        };
        if let Ok(status) = database.sync_status(&account.email) {
            statuses.push((account.email.clone(), status));
        }
    }
    Ok(statuses)
}

/// Syncs every connected account matching `account_filter` (`None` for
/// all) concurrently and returns the combined status for `status_filter`
/// (`None` for all accounts on this device, matching the desktop UI's
/// global sync indicator; `Some(ids)` for scoped MCP callers), with
/// per-task failures folded into its error. The accounts lock is held
/// only long enough to clone the services; connection checks, which can
/// read the keychain, run after it is released.
pub(crate) async fn sync_accounts(
    database: Arc<Database>,
    correspondence: &Correspondence,
    account_filter: Option<&[String]>,
    status_filter: Option<&[String]>,
    catch_up: bool,
) -> AppResult<SyncStatus> {
    crate::log_failure(
        "refreshing account identity",
        correspondence.refresh_identity_if_unknown().await,
    );
    let candidates = {
        let accounts = correspondence.accounts.lock().await;
        accounts
            .values()
            .map(|connected| connected.sync.clone())
            .collect::<Vec<_>>()
    };
    let mut services = Vec::new();
    for service in candidates {
        if !service.is_connected().await {
            continue;
        }
        // Report against the account's live key rather than the map key,
        // which is still the placeholder until the first identity refresh
        // rekeys it.
        let email = service.account_id();
        if account_filter.is_none_or(|wanted| wanted.iter().any(|id| id == &email)) {
            services.push((email, service));
        }
    }
    if services.is_empty() {
        return Err(match account_filter {
            Some([]) => {
                let owned: Vec<String> = Vec::new();
                let mut status = crate::run_database_task(move || {
                    combined_sync_status_for_accounts(database.as_ref(), Some(&owned))
                })
                .await?;
                // An empty scope has nothing to sync and nothing to
                // report; keep the idle report rather than an error.
                status.state = "idle";
                return Ok(status);
            }
            Some([single]) => {
                format!("{single} is not connected. Reconnect it before refreshing.").into()
            }
            _ => "No connected mail accounts are available to sync"
                .to_string()
                .into(),
        });
    }

    // Each account publishes its changes as its Inbox check finishes.
    // Start all requested accounts concurrently.
    let mut tasks = tokio::task::JoinSet::new();
    for (email, service) in services {
        tasks.spawn(async move {
            let result = if catch_up {
                service.sync_if_stale().await
            } else {
                service.sync().await
            };
            (email, result)
        });
    }
    let mut task_errors = Vec::new();
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok((email, Err(error))) => task_errors.push(format!("{email}: {error}")),
            Err(error) => {
                task_errors.push(format!("A mail sync task stopped unexpectedly: {error}"))
            }
            Ok((_, Ok(_))) => {}
        }
    }

    let filter_owned: Option<Vec<String>> = status_filter.map(|wanted| wanted.to_vec());
    let mut status = crate::run_database_task(move || {
        combined_sync_status_for_accounts(database.as_ref(), filter_owned.as_deref())
    })
    .await?;
    if !task_errors.is_empty() {
        let mut errors = status.error.take().into_iter().collect::<Vec<_>>();
        errors.extend(task_errors);
        let mut seen = HashSet::new();
        errors.retain(|error| seen.insert(error.clone()));
        status.error = Some(errors.join("\n"));
        status.state = "error";
    }
    Ok(status)
}

/// Flushes pending mutations for every connected account in
/// `account_ids` and returns their scoped combined status. When no
/// listed account is connected there is nothing to flush, so the
/// scoped status is returned unchanged instead of an error.
pub(crate) async fn flush_pending_for_accounts(
    database: Arc<Database>,
    accounts_reg: &crate::AccountRegistry,
    account_ids: &[String],
) -> AppResult<SyncStatus> {
    let candidates = {
        let accounts = accounts_reg.lock().await;
        accounts
            .iter()
            .map(|(key, connected)| (key.clone(), connected.sync.clone()))
            .collect::<Vec<_>>()
    };
    let mut errors = Vec::new();
    for (key, service) in candidates {
        // The map key can still be the pre-connect placeholder; the
        // service's live key names the real account.
        let email = service.account_id();
        if !account_ids.iter().any(|id| id == &email || id == &key) {
            continue;
        }
        if !service.is_connected().await {
            continue;
        }
        if let Err(error) = service.flush_pending().await {
            errors.push(format!("{email}: {error}"));
        }
    }
    let owned: Vec<String> = account_ids.to_vec();
    let mut status = crate::run_database_task(move || {
        combined_sync_status_for_accounts(database.as_ref(), Some(&owned))
    })
    .await?;
    if !errors.is_empty() {
        let mut all = status.error.take().into_iter().collect::<Vec<_>>();
        all.extend(errors);
        let mut seen = HashSet::new();
        all.retain(|error| seen.insert(error.clone()));
        status.error = Some(all.join("\n"));
        status.state = "error";
    }
    Ok(status)
}

/// Backfills server search hits for every connected account matching
/// `account_filter` (`None` for all), returning both the combined report
/// from accounts that succeeded and any per-account errors so callers can
/// preserve `server_searched_accounts` on partial failures.
pub(crate) async fn backfill_search_with_partial(
    accounts_reg: &crate::AccountRegistry,
    query: &str,
    account_filter: Option<&[String]>,
) -> (crate::provider::SearchReport, Vec<String>) {
    if query.trim().is_empty() {
        return (crate::provider::SearchReport::not_searched(), Vec::new());
    }
    let candidates = {
        let accounts = accounts_reg.lock().await;
        accounts
            .iter()
            .map(|(key, connected)| (key.clone(), connected.sync.clone()))
            .collect::<Vec<_>>()
    };
    let services: Vec<crate::sync::SyncService> = candidates
        .into_iter()
        .filter(|(key, service)| {
            account_filter.is_none_or(|wanted| {
                let email = service.account_id();
                wanted.iter().any(|id| id == &email || id == key)
            })
        })
        .map(|(_, service)| service)
        .collect();

    let query = query.to_string();
    let tasks = services
        .into_iter()
        .map(|service| {
            let query = query.clone();
            async move { service.backfill_search(&query).await }
        })
        .collect();
    run_parallel_backfill_partial(tasks).await
}

pub(crate) async fn backfill_search_for_accounts(
    accounts_reg: &crate::AccountRegistry,
    query: &str,
    account_filter: Option<&[String]>,
) -> AppResult<crate::provider::SearchReport> {
    let (report, errors) = backfill_search_with_partial(accounts_reg, query, account_filter).await;
    if errors.is_empty() {
        Ok(report)
    } else {
        Err(errors.join("\n").into())
    }
}

pub(crate) async fn run_parallel_backfill_partial<F>(
    tasks: Vec<F>,
) -> (crate::provider::SearchReport, Vec<String>)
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
    (report, errors)
}

#[cfg(test)]
pub(crate) async fn run_parallel_backfill<F>(
    tasks: Vec<F>,
) -> AppResult<crate::provider::SearchReport>
where
    F: std::future::Future<Output = Result<crate::provider::SearchReport, String>> + Send + 'static,
{
    let (report, errors) = run_parallel_backfill_partial(tasks).await;
    if errors.is_empty() {
        Ok(report)
    } else {
        Err(errors.join("\n").into())
    }
}

#[cfg(test)]
mod tests {
    use super::{account_sync_statuses, combined_sync_status_for_accounts};
    use crate::db::Database;
    use std::sync::Arc;

    const VISIBLE: &str = "you@example.com";
    const HIDDEN: &str = "hidden@example.com";

    fn seeded() -> Arc<Database> {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(VISIBLE).unwrap();
        database.adopt_account(HIDDEN).unwrap();
        database
            .fail_sync(VISIBLE, "visible sync exploded")
            .unwrap();
        database.fail_sync(HIDDEN, "hidden sync exploded").unwrap();
        database
    }

    #[test]
    fn combined_for_accounts_reports_only_the_filter() {
        let database = seeded();
        let scoped =
            combined_sync_status_for_accounts(&database, Some(&[VISIBLE.to_string()])).unwrap();
        let error = scoped.error.clone().unwrap_or_default();
        assert!(error.contains("visible sync exploded"), "{error}");
        assert!(!error.contains("hidden sync exploded"), "{error}");
        assert!(!error.contains(HIDDEN), "{error}");
        assert_eq!(scoped.state, "error");
    }

    #[test]
    fn combined_for_accounts_empty_filter_is_idle_without_legacy_fallback() {
        let database = seeded();
        let empty_filter: &[String] = &[];
        let scoped = combined_sync_status_for_accounts(&database, Some(empty_filter)).unwrap();
        assert_eq!(scoped.state, "idle");
        assert_eq!(scoped.error, None);
        assert_eq!(scoped.pending_mutations, 0);
        assert!(scoped.fetch_errors.is_empty());
        assert!(scoped.failed_mutations.is_empty());
    }

    #[test]
    fn combined_without_filter_includes_every_account() {
        let database = seeded();
        let all = combined_sync_status_for_accounts(&database, None).unwrap();
        let error = all.error.clone().unwrap_or_default();
        assert!(error.contains("visible sync exploded"), "{error}");
        assert!(error.contains("hidden sync exploded"), "{error}");
    }

    #[test]
    fn account_statuses_return_only_listed_accounts() {
        let database = seeded();
        let only = account_sync_statuses(&database, &[VISIBLE.to_string()]).unwrap();
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].0, VISIBLE);
        assert_eq!(only[0].1.error.as_deref(), Some("visible sync exploded"));

        let missing =
            account_sync_statuses(&database, &["missing@example.com".to_string()]).unwrap();
        assert!(missing.is_empty());

        let none = account_sync_statuses(&database, &[]).unwrap();
        assert!(none.is_empty());
    }

    #[tokio::test]
    async fn flush_without_connected_accounts_returns_scoped_status() {
        let database = seeded();
        let registry: crate::AccountRegistry =
            Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let status =
            super::flush_pending_for_accounts(database.clone(), &registry, &[VISIBLE.to_string()])
                .await
                .unwrap();
        let error = status.error.clone().unwrap_or_default();
        assert!(error.contains("visible sync exploded"), "{error}");
        assert!(!error.contains("hidden sync exploded"), "{error}");

        let idle = super::flush_pending_for_accounts(database, &registry, &[])
            .await
            .unwrap();
        assert_eq!(idle.state, "idle");
        assert_eq!(idle.error, None);
    }

    #[tokio::test]
    async fn backfill_without_services_reports_not_searched() {
        let registry: crate::AccountRegistry =
            Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let report =
            super::backfill_search_for_accounts(&registry, "roadmap", Some(&[VISIBLE.to_string()]))
                .await
                .unwrap();
        assert_eq!(report.server_searched_accounts, 0);
        assert_eq!(report.status, crate::provider::SearchReportStatus::Complete);

        let empty_query = super::backfill_search_for_accounts(&registry, "  ", None)
            .await
            .unwrap();
        assert_eq!(empty_query.server_searched_accounts, 0);
    }
}
