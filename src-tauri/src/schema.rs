//! Database schema and migration ownership.
//!
//! Connection lifecycle and locking belong to `db`; all changes to the shape
//! of persisted data belong here so the current schema and its upgrade path
//! are reviewed together.

use chrono::Utc;
use rusqlite::Connection;

mod v075_v100;
mod v101_v125;
mod v126_v158;

use v075_v100::{
    to_v100, to_v75, to_v76, to_v77, to_v78, to_v79, to_v80, to_v81, to_v82, to_v83, to_v84,
    to_v85, to_v86, to_v87, to_v88, to_v89, to_v90, to_v91, to_v92, to_v93, to_v94, to_v95, to_v96,
    to_v97, to_v98, to_v99,
};
use v101_v125::{
    to_v101, to_v102, to_v103, to_v104, to_v105, to_v106, to_v107, to_v108, to_v109, to_v110,
    to_v111, to_v112, to_v113, to_v114, to_v115, to_v116, to_v117, to_v118, to_v119, to_v120,
    to_v121, to_v122, to_v123, to_v124, to_v125,
};
use v126_v158::{
    to_v126, to_v127, to_v128, to_v129, to_v130, to_v131, to_v132, to_v133, to_v134, to_v135,
    to_v136, to_v137, to_v138, to_v139, to_v140, to_v141, to_v142, to_v143, to_v144, to_v145,
    to_v146, to_v147, to_v148, to_v149, to_v150, to_v151, to_v152, to_v153, to_v154, to_v155,
    to_v156, to_v157, to_v158,
};

/// The version `INITIAL_SCHEMA` builds: the fully-migrated v74 baseline. A
/// database older than this is refused (see [`migrate`]); a fresh one starts
/// here and runs every migration above it.
pub(crate) const BASELINE_VERSION: i64 = 74;

/// A schema change above the baseline: the version it upgrades a database
/// to, and the change, run inside [`migrate`]'s transaction.
type Migration = (i64, fn(&rusqlite::Transaction) -> Result<(), String>);

const IMAP_BODY_CACHE_VERSION: i64 = 139;

/// Every schema change above the baseline, in order. A new schema change adds
/// a step here, numbered one above the last; [`LATEST_VERSION`] follows.
const MIGRATIONS: &[Migration] = &[
    (75, to_v75),
    (76, to_v76),
    (77, to_v77),
    (78, to_v78),
    (79, to_v79),
    (80, to_v80),
    (81, to_v81),
    (82, to_v82),
    (83, to_v83),
    (84, to_v84),
    (85, to_v85),
    (86, to_v86),
    (87, to_v87),
    (88, to_v88),
    (89, to_v89),
    (90, to_v90),
    (91, to_v91),
    (92, to_v92),
    (93, to_v93),
    (94, to_v94),
    (95, to_v95),
    (96, to_v96),
    (97, to_v97),
    (98, to_v98),
    (99, to_v99),
    (100, to_v100),
    (101, to_v101),
    (102, to_v102),
    (103, to_v103),
    (104, to_v104),
    (105, to_v105),
    (106, to_v106),
    (107, to_v107),
    (108, to_v108),
    (109, to_v109),
    (110, to_v110),
    (111, to_v111),
    (112, to_v112),
    (113, to_v113),
    (114, to_v114),
    (115, to_v115),
    (116, to_v116),
    (117, to_v117),
    (118, to_v118),
    (119, to_v119),
    (120, to_v120),
    (121, to_v121),
    (122, to_v122),
    (123, to_v123),
    (124, to_v124),
    (125, to_v125),
    (126, to_v126),
    (127, to_v127),
    (128, to_v128),
    (129, to_v129),
    (130, to_v130),
    (131, to_v131),
    (132, to_v132),
    (133, to_v133),
    (134, to_v134),
    (135, to_v135),
    (136, to_v136),
    (137, to_v137),
    (138, to_v138),
    (IMAP_BODY_CACHE_VERSION, to_v139),
    (140, to_v140),
    (141, to_v141),
    (142, to_v142),
    (143, to_v143),
    (144, to_v144),
    (145, to_v145),
    (146, to_v146),
    (147, to_v147),
    (148, to_v148),
    (149, to_v149),
    (150, to_v150),
    (151, to_v151),
    (152, to_v152),
    (153, to_v153),
    (154, to_v154),
    (155, to_v155),
    (156, to_v156),
    (157, to_v157),
    (158, to_v158),
];

// Steps number consecutively from the baseline, so a gap or a repeat fails to
// compile instead of skipping a change or stamping a version too early.
const _: () = {
    let mut index = 0;
    while index < MIGRATIONS.len() {
        assert!(MIGRATIONS[index].0 == BASELINE_VERSION + 1 + index as i64);
        index += 1;
    }
};

/// The current schema version: the last migration's.
pub(crate) const LATEST_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].0;

/// The fully-migrated v74 baseline SQL, kept verbatim in
/// `schema/baseline.sql`.
///
/// The SQL still carries its original note to keep it in lockstep with
/// `LATEST_VERSION` and a `user_version` stamp at the end. That note is
/// stale (the baseline stays at v74 while `LATEST_VERSION` grows, and
/// the runner stamps `user_version`), but it is preserved verbatim so
/// the extracted bytes stay identical to the original literal.
pub(crate) const INITIAL_SCHEMA: &str = include_str!("schema/baseline.sql");

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
pub(crate) fn migrate(connection: &mut Connection) -> Result<(), String> {
    migrate_with_imap_cache(connection, |_| Ok(()))
}

pub(crate) fn migrate_with_imap_cache(
    connection: &mut Connection,
    copy_imap_bodies: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(error)?;
    let stored: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(error)?;
    // INITIAL_SCHEMA builds the fully-migrated v74 baseline but does NOT stamp
    // user_version itself (stamping on every open would clobber an existing
    // database's version). The historical 0->74 migration chain has been
    // retired: this build only creates databases at the baseline and applies
    // migrations ABOVE it. A database older than the baseline must be
    // converted out of band.
    //
    //   version == 0              -> a brand-new baseline database; its tables
    //                                match the baseline, so migrate from there.
    //   0 < version < BASELINE    -> created by a build predating the squash;
    //                                refuse, pointing at the converter.
    //   BASELINE <= version       -> apply each migration above it.
    //   version >  LATEST         -> created by a newer build; refuse rather
    //                                than silently run against unknown schema.
    let version = if stored == 0 {
        BASELINE_VERSION
    } else {
        stored
    };
    if version < BASELINE_VERSION {
        return Err(format!(
            "database schema v{version} predates the v{BASELINE_VERSION} baseline and can \
             no longer be upgraded in-app; convert it with threestrands-cli before opening"
        ));
    }
    if version > LATEST_VERSION {
        return Err(format!(
            "database schema v{version} is newer than this build's v{LATEST_VERSION} \
             schema; update the application"
        ));
    }
    if version < IMAP_BODY_CACHE_VERSION {
        copy_imap_bodies(&tx)?;
    }
    for &(target, step) in MIGRATIONS {
        if version < target {
            step(&tx)?;
        }
    }
    if stored == 0 {
        // Only new installations get the 90-day default. Existing databases
        // without a retention setting still mean Forever. Keep the default
        // separate from a chosen value so joining sync cannot publish it as
        // a concurrent settings change.
        tx.execute(
            "INSERT OR IGNORE INTO compose_settings(key, value) VALUES ('retention_days_default', '90')",
            [],
        ).map_err(error)?;
    }
    if version < LATEST_VERSION || stored == 0 {
        tx.pragma_update(None, "user_version", LATEST_VERSION)
            .map_err(error)?;
    }
    tx.commit().map_err(error)?;

    post_open_outbox_fixups(connection)
}

/// Earlier migrations use the current note reader while rebuilding indexes.
/// Ensure its new column exists before they read pre-star note rows.
fn ensure_note_starred_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='starred')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        tx.execute_batch("ALTER TABLE notes ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;")
            .map_err(|error| error.to_string())?;
    }
    ensure_note_exclude_from_ai_column(tx)?;
    Ok(())
}

fn ensure_note_exclude_from_ai_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='exclude_from_ai')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE notes ADD COLUMN exclude_from_ai INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// `note_tasks.origin` (v150), ensured here too because an upgrade through
/// v106 reindexes notes before v150 runs (see `ensure_note_starred_column`).
fn ensure_note_task_origin_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let table_exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_tasks')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !table_exists {
        return Ok(());
    }
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_tasks') WHERE name='origin')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE note_tasks ADD COLUMN origin TEXT")
            .map_err(error)?;
    }
    Ok(())
}

/// Rebuilds every note's derived task and link rows from its stored text,
/// without editing a note or publishing a change.
fn reindex_notes(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_starred_column(tx)?;
    ensure_note_task_origin_column(tx)?;
    let ids = {
        let mut q = tx.prepare("SELECT id FROM notes").map_err(error)?;
        let rows = q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        rows
    };
    for id in ids {
        let note = crate::db::notes::get(tx, &id).map_err(error)?.unwrap();
        crate::db::note_entities::index(tx, &note).map_err(error)?;
    }
    Ok(())
}

/// Outbox reconciliation that runs on every open, independent of schema
/// version: a send interrupted mid-flight is marked uncertain, an undo window
/// is re-armed briefly, and an overdue scheduled send is surfaced.
fn post_open_outbox_fixups(connection: &Connection) -> Result<(), String> {
    connection.execute("UPDATE outbox_messages SET state='uncertain', error='Application stopped during delivery. Check sent mail before sending again.' WHERE state='sending'", []).map_err(error)?;
    connection
        .execute(
            "UPDATE outbox_messages SET deadline=?1 WHERE state='undo_pending'",
            [Utc::now().timestamp_millis() + 10_000],
        )
        .map_err(error)?;
    connection
        .execute(
            "UPDATE outbox_messages SET state='overdue' WHERE state='scheduled' AND deadline<?1",
            [Utc::now().timestamp_millis()],
        )
        .map_err(error)?;
    Ok(())
}

#[cfg(test)]
mod tests;
