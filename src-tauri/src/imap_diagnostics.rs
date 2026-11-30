//! Correlate background IMAP work with the committed Inbox snapshots it observes.

use std::{
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

use crate::db::{Database, DbResult};

pub(crate) const LOG_TARGET: &str = "threestrands_lib::imap_inbox";
static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

tokio::task_local! {
    static RUN: Arc<Run>;
}

pub(crate) struct Run {
    id: u64,
    account: String,
    scope: &'static str,
    start: Instant,
    phase: Mutex<&'static str>,
}

impl Run {
    pub(crate) fn new(account: String, scope: &'static str) -> Arc<Self> {
        Arc::new(Self {
            id: NEXT_RUN.fetch_add(1, Ordering::Relaxed),
            account,
            scope,
            start: Instant::now(),
            phase: Mutex::new("waiting"),
        })
    }

    pub(crate) async fn scope<T>(self: &Arc<Self>, work: impl Future<Output = T>) -> T {
        RUN.scope(self.clone(), work).await
    }

    pub(crate) fn finish(&self, outcome: &'static str, notify_inbox: bool, level: log::Level) {
        let phase = *self.phase.lock().expect("IMAP diagnostic phase");
        log::log!(target: LOG_TARGET, level,
            "sync run={} account={} scope={} outcome={outcome} phase={phase} notify_inbox={notify_inbox} elapsed_ms={}",
            self.id, self.account, self.scope, self.start.elapsed().as_millis());
    }

    // Read on the reader pool on both sides of the write, so collecting
    // diagnostics does not extend the writer lock. These are observed changes
    // between committed snapshots; concurrent local actions can contribute.
    pub(crate) fn observe_write(
        &self,
        db: &Database,
        operation: &'static str,
        threads: usize,
        write: impl FnOnce() -> DbResult<()>,
    ) -> DbResult<()> {
        if !log::log_enabled!(target: LOG_TARGET, log::Level::Info) {
            return write();
        }
        let before = db.cached_inbox_ids_for_diagnostics(&self.account);
        let start = Instant::now();
        let result = write();
        let write_ms = start.elapsed().as_millis();
        match (before, db.cached_inbox_ids_for_diagnostics(&self.account)) {
            (Ok(before), Ok(after)) => {
                log::info!(target: LOG_TARGET,
                    "cache run={} account={} scope={} operation={operation} threads={threads} write_ok={} inbox_before={} inbox_after={} inbox_gained={} inbox_lost={} write_ms={write_ms}",
                    self.id, self.account, self.scope, result.is_ok(), before.len(), after.len(),
                    after.difference(&before).count(), before.difference(&after).count());
            }
            _ => log::warn!(target: LOG_TARGET,
                "cache run={} account={} scope={} operation={operation} threads={threads} write_ok={} inbox_snapshot=unavailable write_ms={write_ms}",
                self.id, self.account, self.scope, result.is_ok()),
        }
        result
    }

    pub(crate) fn mailbox_commit(
        &self,
        mailbox_role: &str,
        server_messages: i64,
        uidvalidity_changed: bool,
        round: &crate::db::imap::SyncRoundWrite,
        generation: u64,
    ) {
        log::info!(target: LOG_TARGET,
            "mailbox run={} account={} scope={} role={mailbox_role} server_messages={server_messages} uidvalidity_changed={uidvalidity_changed} locations_written={} locations_removed={} label_snapshots={} aliases={} journaled_threads={} generation={generation}",
            self.id, self.account, self.scope, round.locations.len(), round.deletions.len(),
            round.label_snapshots.len(), round.aliases.len(), round.changed_threads.len());
    }
}

pub(crate) fn current_run() -> Option<Arc<Run>> {
    RUN.try_with(Arc::clone).ok()
}

pub(crate) fn phase(phase: &'static str) {
    let _ = RUN.try_with(|run| *run.phase.lock().expect("IMAP diagnostic phase") = phase);
}

pub(crate) fn changed_threads(count: usize) {
    let _ = RUN.try_with(|run| {
        log::info!(target: LOG_TARGET,
            "changes run={} account={} scope={} threads={count}", run.id, run.account, run.scope);
    });
}
