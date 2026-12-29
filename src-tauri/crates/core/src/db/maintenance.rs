//! File snapshots, WAL checkpoints, space reclamation, and storage backfills.
//! Snapshot/checkpoint operations keep their dedicated maintenance connection.

use super::messages::{compress_body, store_message_metadata};
use super::{Database, DbResult};
use chrono::Utc;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

const ORPHAN_PRUNE_BATCH_SIZE: usize = 100;

impl Database {
    /// Checkpoints and truncates the WAL file back down. Called from the
    /// periodic maintenance loop so a long-running session doesn't leave an
    /// ever-growing `-wal` file between the automatic checkpoints SQLite
    /// already performs on its own.
    ///
    /// Runs on a dedicated maintenance connection when the database has a
    /// file, so copying WAL pages back never holds the writer connection
    /// mutex. Under WAL, readers keep working
    /// throughout; writers only wait for the checkpoint's final truncate.
    ///
    /// Fails, rather than returning quietly, when the WAL could not be
    /// truncated (a reader kept an old snapshot past the busy timeout), so
    /// callers such as [`Self::scrub_deleted_data`] can report that earlier
    /// copies of deleted pages may still be in the WAL.
    pub fn checkpoint_wal(&self) -> DbResult<()> {
        let _gate = self.checkpointer.as_ref().map(|thread| thread.exclusive());
        match &self.path {
            Some(path) => truncate_wal(&maintenance_connection(path)?),
            None => self.with_connection(truncate_wal),
        }
    }

    /// Checkpoints and truncates the WAL as the app exits. The process ends
    /// without closing the shared connection, so SQLite never does this on
    /// its own, and a non-empty WAL at the next launch makes `open` pay for a
    /// full `quick_check`. Best effort and briefly bounded: a busy database
    /// only means the next launch runs that check.
    pub fn checkpoint_on_exit(&self) -> DbResult<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let _gate = self.checkpointer.as_ref().map(|thread| thread.exclusive());
        let connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_millis(500))?;
        truncate_wal(&connection)
    }

    /// Snapshots the database to a rotating sibling file via `VACUUM INTO`,
    /// pruning older snapshots beyond the retention window. A no-op for the
    /// in-memory test database, which has no path to snapshot alongside.
    ///
    /// `VACUUM INTO` copies the whole file, so it reads from its own WAL
    /// snapshot on a dedicated connection instead of holding the writer
    /// connection mutex for the full copy.
    pub fn create_periodic_backup(&self) -> DbResult<()> {
        let Some(path) = self.path.as_deref() else {
            return Ok(());
        };
        periodic_backup(&maintenance_connection(path)?, path)
    }

    /// Clears what a removed account leaves behind in the database files
    /// once its rows are deleted. `secure_delete` has already zeroed the
    /// deleted content in the main file's pages; this returns freed pages to
    /// the OS, truncates the WAL that still holds earlier copies of them,
    /// and replaces every full-file copy (periodic and pre-migration
    /// backups, and a quarantined corrupt file) with one fresh backup.
    ///
    /// Each step runs even if an earlier one fails; the first error is
    /// returned so the caller can report it.
    pub fn scrub_deleted_data(&self) -> DbResult<()> {
        let reclaimed = self.reclaim_space();
        let checkpointed = self.checkpoint_wal();
        let backed_up = match self.path.as_deref() {
            Some(path) => {
                remove_database_copies(path);
                self.create_periodic_backup()
            }
            None => Ok(()),
        };
        reclaimed.and(checkpointed).and(backed_up)
    }

    /// Returns freed pages to the OS. Cheap as long as `auto_vacuum` is
    /// already `INCREMENTAL` (see `vacuum_to_incremental`); otherwise a
    /// harmless no-op.
    ///
    /// SQLite frees one page per step of `incremental_vacuum`, so the
    /// statement must be stepped to completion; `execute_batch` steps once.
    pub fn reclaim_space(&self) -> DbResult<()> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare("PRAGMA incremental_vacuum")?;
            let mut rows = statement.query([])?;
            while rows.next()?.is_some() {}
            Ok(())
        })
    }

    /// Whether the database still needs the one-time conversion to
    /// incremental auto-vacuum mode.
    pub fn needs_vacuum_upgrade(&self) -> DbResult<bool> {
        let mode: i64 = self.with_connection(|connection| {
            Ok(connection.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?)
        })?;
        Ok(mode != 2)
    }

    /// One-time conversion to incremental auto-vacuum. Rewrites the entire
    /// file (like `VACUUM`), so it can be slow on a large existing database
    /// — call this off the async runtime's blocking pool, not inline at
    /// startup. Must not run inside a transaction.
    pub fn vacuum_to_incremental(&self) -> DbResult<()> {
        self.with_connection(|connection| {
            Ok(connection.execute_batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM;")?)
        })
    }

    /// Compresses a bounded batch of message bodies still on the legacy
    /// plaintext columns (written before the body-compression migration)
    /// into `body_html_z`/`body_text_z`, clearing the plaintext columns as
    /// it goes so the freed space is reclaimable. Returns the number of rows
    /// converted; call repeatedly (e.g. from a background loop) until it
    /// returns 0.
    pub fn compress_next_body_batch(&self, batch_size: usize) -> DbResult<usize> {
        self.with_transaction(|transaction| {
            let rows: Vec<(String, String, String)> = {
                let mut statement = transaction.prepare(
                    "SELECT id, body_html, body_text FROM messages
                         WHERE body_html_z IS NULL LIMIT ?1",
                )?;
                let collected = statement
                    .query_map(params![batch_size as i64], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                collected
            };
            let count = rows.len();
            for (id, body_html, body_text) in rows {
                transaction.execute(
                    "UPDATE messages SET body_html = '', body_text = '',
                            body_html_z = ?1, body_text_z = ?2
                         WHERE id = ?3",
                    params![compress_body(&body_html), compress_body(&body_text), id],
                )?;
            }
            Ok(count)
        })
    }

    /// Like [`Self::compress_next_body_batch`] for raw provider payloads
    /// stored before `message_metadata.payload_z` existed. Payloads can be
    /// large, so callers use a smaller batch than for bodies.
    pub fn compress_next_metadata_batch(&self, batch_size: usize) -> DbResult<usize> {
        self.with_transaction(|transaction| {
            let rows: Vec<(String, String)> = {
                let mut statement = transaction.prepare(
                    "SELECT id, payload FROM message_metadata WHERE payload_z IS NULL LIMIT ?1",
                )?;
                let collected = statement
                    .query_map(params![batch_size as i64], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                collected
            };
            for (id, payload) in &rows {
                store_message_metadata(transaction, id, payload)?;
            }
            Ok(rows.len())
        })
    }

    /// Deletes raw payloads whose message is gone. Replacing or deleting a
    /// thread cascades to `messages` but not to `message_metadata`, nor to
    /// the log of messages a mute rule acted on, which is pruned alongside.
    ///
    /// Scans for orphan keys on the reader pool first so a pass with nothing to
    /// prune never takes the writer lock, and deletes in bounded transactions so
    /// large backlogs do not stall concurrent writers.
    pub fn prune_orphaned_message_metadata(&self) -> DbResult<usize> {
        let (orphaned_actions, orphaned_metadata): (Vec<(String, String)>, Vec<String>) =
            self.with_read_connection(|connection| {
                let mut actions_stmt = connection.prepare(
                    "SELECT account_id, message_id FROM sender_rule_actions
                     WHERE NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = sender_rule_actions.message_id)",
                )?;
                let actions = actions_stmt
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;

                let mut metadata_stmt = connection.prepare(
                    "SELECT id FROM message_metadata
                     WHERE NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = message_metadata.id)",
                )?;
                let metadata = metadata_stmt
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;

                Ok((actions, metadata))
            })?;

        for chunk in orphaned_actions.chunks(ORPHAN_PRUNE_BATCH_SIZE) {
            self.with_transaction(|transaction| {
                let mut stmt = transaction.prepare(
                    "DELETE FROM sender_rule_actions
                     WHERE account_id = ?1 AND message_id = ?2
                       AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = sender_rule_actions.message_id)",
                )?;
                for (account_id, message_id) in chunk {
                    stmt.execute(params![account_id, message_id])?;
                }
                Ok(())
            })?;
        }

        let mut removed = 0usize;
        for chunk in orphaned_metadata.chunks(ORPHAN_PRUNE_BATCH_SIZE) {
            removed += self.with_transaction(|transaction| {
                let mut stmt = transaction.prepare(
                    "DELETE FROM message_metadata
                     WHERE id = ?1
                       AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.id = message_metadata.id)",
                )?;
                let mut batch_removed = 0usize;
                for id in chunk {
                    batch_removed += stmt.execute([id])?;
                }
                Ok(batch_removed)
            })?;
        }
        Ok(removed)
    }
}

pub(super) fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

pub(super) fn path_string(path: &Path) -> String {
    path.display().to_string()
}

/// Opens a short-lived connection for maintenance that must not hold the
/// shared connection mutex (backups, WAL checkpoints). WAL mode is a
/// persistent property of the file, so this connection shares it without
/// re-running the schema; the busy timeout matches the primary connection.
/// Runs `PRAGMA wal_checkpoint(TRUNCATE)` and checks its result. SQLite
/// reports a checkpoint it could not finish (busy) in the result row, not as
/// an error, so the row has to be read.
pub(super) fn truncate_wal(connection: &Connection) -> DbResult<()> {
    let busy: i64 =
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy != 0 {
        return Err(super::DatabaseError::invalid(
            "The database was busy, so its write-ahead log could not be truncated.",
        ));
    }
    Ok(())
}

fn maintenance_connection(path: &Path) -> DbResult<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(connection)
}

fn vacuum_into(connection: &Connection, dest: &Path) -> DbResult<()> {
    connection.execute("VACUUM INTO ?1", params![path_string(dest)])?;
    Ok(())
}

/// Deletes every file under `dir` whose name starts with `prefix` beyond the
/// `keep` most recent (names are chosen so lexicographic order is
/// chronological order — see [`pre_migration_backup`]/[`periodic_backup`]).
fn prune_backups(dir: &Path, prefix: &str, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.sort();
    if names.len() > keep {
        for name in &names[..names.len() - keep] {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
}

/// Snapshots the database via `VACUUM INTO` before a migration actually runs,
/// so a bad migration (or the hardware issue that caused it) leaves a
/// pre-migration copy behind rather than only the mid-upgrade result. Best
/// effort: the caller does not treat a failure here as fatal, since the
/// migration transaction's own atomicity is the real safety net.
pub(super) fn pre_migration_backup(
    connection: &Connection,
    db_path: &Path,
    old_version: i64,
) -> DbResult<()> {
    let dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = db_path.file_name().unwrap_or_default().to_string_lossy();
    let prefix = format!("{stem}.pre-migration-v");
    // Zero-padded so lexicographic sort (used by `prune_backups`) matches
    // numeric/chronological order across single- and multi-digit versions.
    let dest = dir.join(format!("{prefix}{old_version:04}.bak"));
    vacuum_into(connection, &dest)?;
    prune_backups(dir, &prefix, PRE_MIGRATION_BACKUPS_KEPT);
    Ok(())
}

/// Deletes every full-file copy of the database kept beside it: periodic
/// and pre-migration backups, and a corrupt file recovery set aside, with
/// their WAL and shared-memory sidecars. The live database and its own
/// sidecars do not share these prefixes.
fn remove_database_copies(db_path: &Path) {
    let dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = db_path.file_name().unwrap_or_default().to_string_lossy();
    let prefixes = [
        backup_prefix(db_path),
        format!("{stem}.pre-migration-v"),
        format!("{stem}.corrupt-"),
    ];
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(|entry| entry.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if prefixes
            .iter()
            .any(|prefix| name.starts_with(prefix.as_str()))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn backup_prefix(db_path: &Path) -> String {
    format!(
        "{}.backup-",
        db_path.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// Snapshots the database via `VACUUM INTO` to a timestamped sibling file,
/// then prunes older snapshots. The timestamp format is fixed-width, so
/// lexicographic filename order is chronological order.
fn periodic_backup(connection: &Connection, db_path: &Path) -> DbResult<()> {
    let dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    let prefix = backup_prefix(db_path);
    let dest = dir.join(format!(
        "{prefix}{}",
        Utc::now().format("%Y%m%dT%H%M%S%.3fZ")
    ));
    vacuum_into(connection, &dest)?;
    prune_backups(dir, &prefix, PERIODIC_BACKUPS_KEPT);
    Ok(())
}

pub(super) fn latest_periodic_backup(db_path: &Path) -> Option<PathBuf> {
    let dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    let prefix = backup_prefix(db_path);
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(&prefix))
        .collect();
    names.sort();
    names.pop().map(|name| dir.join(name))
}

#[cfg(test)]
#[path = "tests/maintenance.rs"]
mod tests;

// Full-file snapshots retain only a few recent copies.
const PRE_MIGRATION_BACKUPS_KEPT: usize = 1;
const PERIODIC_BACKUPS_KEPT: usize = 3;
