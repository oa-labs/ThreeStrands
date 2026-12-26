use std::sync::Arc;

use crate::{
    db::{self, Database},
    log_failure,
    sync::SyncActivity,
};

const FIRST_STORAGE_MAINTENANCE_DELAY: std::time::Duration = std::time::Duration::from_secs(3 * 60);
const STORAGE_MAINTENANCE_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(6 * 60 * 60);
/// Pause between storage backfill batches so they don't starve the database
/// mutex that normal sync and read operations also need.
const BACKFILL_BATCH_PAUSE: std::time::Duration = std::time::Duration::from_millis(200);
/// How long after launch the storage conversions wait before their first
/// batch: longer than the account startup stagger of a typical account list.
const STORAGE_BACKFILL_START_DELAY: std::time::Duration = std::time::Duration::from_secs(10);

/// One-time, potentially slow (full file rewrite) conversion to incremental
/// auto-vacuum, then a recurring prune of mail past the user's retention
/// window with cheap incremental reclamation after. All off the blocking
/// pool so a large existing mailbox doesn't stall startup or the UI thread.
pub(crate) fn spawn(
    database: Arc<Database>,
    activity: SyncActivity,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // The inbox loads and every account runs its first sync in the launch
        // window; one-time conversions are never urgent, so they wait it out
        // and then pause for anything the user is doing.
        tokio::time::sleep(STORAGE_BACKFILL_START_DELAY).await;
        let upgrade_db = database.clone();
        let needs_upgrade = tokio::task::spawn_blocking(move || upgrade_db.needs_vacuum_upgrade())
            .await
            .ok()
            .and_then(|result| log_failure("checking auto-vacuum mode", result))
            .unwrap_or(false);
        if needs_upgrade {
            let upgrade_db = database.clone();
            if let Ok(result) =
                tokio::task::spawn_blocking(move || upgrade_db.vacuum_to_incremental()).await
            {
                log_failure("converting to incremental auto-vacuum", result);
            }
        }
        drain_idle_batches(
            &database,
            &activity,
            "indexing co-recipients",
            200,
            Database::backfill_co_recipients,
        )
        .await;
        // Convert message bodies and provider payloads stored before compression.
        drain_idle_batches(
            &database,
            &activity,
            "compressing message bodies",
            500,
            Database::compress_next_body_batch,
        )
        .await;
        drain_idle_batches(
            &database,
            &activity,
            "compressing message metadata",
            100,
            Database::compress_next_metadata_batch,
        )
        .await;
        // Repair queued search text and inbox previews.
        drain_idle_batches(
            &database,
            &activity,
            "reindexing search rows",
            200,
            Database::reindex_next_search_batch,
        )
        .await;
        // Stay clear of the launch window, when the inbox loads and every
        // account runs its first sync; maintenance is never urgent.
        tokio::time::sleep(FIRST_STORAGE_MAINTENANCE_DELAY).await;
        loop {
            let prune_db = database.clone();
            let _ = tokio::task::spawn_blocking(move || run_storage_maintenance(&prune_db)).await;
            tokio::time::sleep(STORAGE_MAINTENANCE_INTERVAL).await;
        }
    })
}

/// Runs one backfill to completion, yielding to foreground work before each batch.
async fn drain_idle_batches(
    database: &Arc<Database>,
    activity: &SyncActivity,
    operation: &str,
    batch_size: usize,
    batch: fn(&Database, usize) -> db::DbResult<usize>,
) {
    loop {
        activity.wait_for_user_idle().await;
        let database = database.clone();
        let processed = tokio::task::spawn_blocking(move || batch(&database, batch_size))
            .await
            .ok()
            .and_then(|result| log_failure(operation, result))
            .unwrap_or(0);
        if processed == 0 {
            break;
        }
        tokio::time::sleep(BACKFILL_BATCH_PAUSE).await;
    }
}

/// One pass of the periodic maintenance loop. Every step runs even if an
/// earlier one fails; each failure is logged and its step name returned.
pub(super) fn run_storage_maintenance(database: &Database) -> Vec<&'static str> {
    let mut failed = Vec::new();
    let mut step = |name: &'static str, result: db::DbResult<()>| {
        if log_failure(name, result).is_none() {
            failed.push(name);
        }
    };
    step(
        "pruning expired threads",
        database.prune_expired_threads().map(|_| ()),
    );
    step(
        "pruning orphaned message metadata",
        database.prune_orphaned_message_metadata().map(|_| ()),
    );
    step(
        "pruning idle blocked senders",
        database.prune_idle_blocked_senders().map(|_| ()),
    );
    step(
        "pruning expired S/MIME certificates",
        database.prune_expired_smime_certificates().map(|_| ()),
    );
    step("reclaiming free pages", database.reclaim_space());
    // Bound WAL growth, then snapshot: checkpointing first means the backup
    // reflects the latest writes without carrying an ever-growing WAL of its
    // own.
    step("checkpointing the WAL", database.checkpoint_wal());
    step(
        "creating the periodic backup",
        database.create_periodic_backup(),
    );
    failed
}
