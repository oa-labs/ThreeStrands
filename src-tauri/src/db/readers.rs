//! Bounded pool of read-only connections to the writer's WAL database.

use super::{
    lock_diagnostics::{Kind, LockRegistry},
    DatabaseError, DbResult,
};
use rusqlite::{Connection, OpenFlags};
use std::{
    panic::Location,
    path::Path,
    sync::{Condvar, Mutex},
    time::Duration,
};

const READER_COUNT: usize = 4;

pub(super) struct ReaderPool {
    idle: Mutex<Vec<Connection>>,
    available: Condvar,
    locks: LockRegistry,
}

impl ReaderPool {
    pub(super) fn open(path: &Path, locks: LockRegistry) -> rusqlite::Result<Self> {
        let mut idle = Vec::with_capacity(READER_COUNT);
        for _ in 0..READER_COUNT {
            let connection = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY
                    | OpenFlags::SQLITE_OPEN_NO_MUTEX
                    | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE,
            )?;
            connection.busy_timeout(Duration::from_secs(5))?;
            super::recovery::register_connection_functions(&connection)?;
            idle.push(connection);
        }
        Ok(Self {
            idle: Mutex::new(idle),
            available: Condvar::new(),
            locks,
        })
    }

    #[track_caller]
    pub(super) fn with_connection<R>(
        &self,
        work: impl FnOnce(&Connection) -> DbResult<R>,
    ) -> DbResult<R> {
        let wait = self.locks.begin_wait(Kind::Reader, Location::caller());
        // The pool lock protects checkout and return only.
        let idle = self
            .idle
            .lock()
            .map_err(|_| DatabaseError::ConnectionPoisoned)?;
        let mut idle = self
            .available
            .wait_while(idle, |connections| connections.is_empty())
            .map_err(|_| DatabaseError::ConnectionPoisoned)?;
        let reader = ReaderLease {
            connection: idle.pop(),
            pool: self,
            _hold: wait.acquired(),
        };
        drop(idle);
        work(
            reader
                .connection
                .as_ref()
                .expect("an idle reader was available"),
        )
    }
}

struct ReaderLease<'a> {
    connection: Option<Connection>,
    pool: &'a ReaderPool,
    _hold: super::lock_diagnostics::Hold,
}

impl Drop for ReaderLease<'_> {
    fn drop(&mut self) {
        let mut idle = self
            .pool
            .idle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        idle.push(self.connection.take().expect("the lease holds a reader"));
        self.pool.available.notify_one();
    }
}
